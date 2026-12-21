//! Conversation logic: a deterministic state machine that decides what the voice engine does.
//!
//! The session owns no threads, devices or models. It consumes [`Input`]s (audio activity
//! flags, recognizer results, assistant tokens, playback notifications, button presses) with a
//! timestamp and returns [`Action`]s for the runtime to carry out. Because time is passed in,
//! every behaviour, including barge-in and pause handling, is unit-testable.
//!
//! Rules implemented here:
//! * Push-to-talk mode records only while the key is held. The microphone is not analysed
//!   for speech at any other time, so voice barge-in is disabled; pressing the key interrupts.
//! * Hands-free mode (explicit opt-in) starts an utterance when speech is detected, ends it
//!   after an adaptive pause and lets the user interrupt Sky by speaking.
//! * Interrupting stops audio output, aborts the running answer and starts listening at once.
//! * Offline voice commands ([`crate::commands`]) are handled locally and never reach the model.

use crate::chunker::{ChunkerConfig, SentenceChunker};
use crate::commands::{self, VoiceCommand};
use crate::endpoint::{required_silence_ms, EndpointConfig, EndpointEvent, Endpointer};
use crate::types::Language;
use serde::{Deserialize, Serialize};

/// How an utterance is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Record only while the push-to-talk key is held.
    PushToTalk,
    /// Voice-activated conversation (opt-in).
    HandsFree,
}

/// Session tuning.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Utterance start mode.
    pub mode: Mode,
    /// Expected language.
    pub language: Language,
    /// Continuous user speech needed to interrupt Sky (hands-free only).
    pub barge_in_ms: u64,
    /// Longest wait for a final transcript before giving up.
    pub final_timeout_ms: u64,
    /// Utterance segmentation parameters (hands-free).
    pub endpoint: EndpointConfig,
    /// Speech preparation parameters.
    pub chunker: ChunkerConfig,
    /// Recognise spoken commands ("stop", "louder", ...) in the transcript. Off for dictation,
    /// where every word belongs in the text.
    pub voice_commands: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            mode: Mode::PushToTalk,
            language: Language::Auto,
            barge_in_ms: 250,
            final_timeout_ms: 8_000,
            endpoint: EndpointConfig::default(),
            chunker: ChunkerConfig::default(),
            voice_commands: true,
        }
    }
}

/// Coarse state shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Nothing is happening.
    Idle,
    /// The user is talking.
    Listening,
    /// The utterance ended, the recognizer is finishing.
    Transcribing,
    /// The assistant is composing an answer.
    Thinking,
    /// Sky is speaking.
    Speaking,
}

/// Something that happened outside the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// One audio frame was analysed; `speech` is the VAD decision (after echo cancellation).
    Frame {
        /// Voice activity.
        speech: bool,
        /// Frame length in milliseconds.
        ms: u64,
    },
    /// Push-to-talk key pressed.
    PttDown,
    /// Push-to-talk key released.
    PttUp,
    /// Hypothesis of the running utterance.
    SttPartial(String),
    /// Final transcript of the utterance.
    SttFinal {
        /// Recognized text.
        text: String,
    },
    /// Next piece of the assistant answer.
    AssistantDelta(String),
    /// The assistant answer is complete.
    AssistantDone,
    /// The first sample of speech reached the speaker.
    PlaybackStarted,
    /// All queued speech has been played.
    PlaybackDrained,
    /// Stop button or global stop shortcut.
    Stop,
    /// Time has passed without other input.
    Tick,
}

/// Something the runtime must do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Start feeding audio to the recognizer; prepend `preroll_ms` of recent audio.
    BeginUtterance {
        /// Audio before the trigger to include.
        preroll_ms: u64,
    },
    /// No more audio for this utterance; produce the final transcript.
    FinalizeUtterance,
    /// Throw the running utterance away.
    AbortUtterance,
    /// Send this text to the assistant as the user message.
    Submit(String),
    /// Abort the streaming assistant answer.
    AbortAssistant,
    /// Synthesize and play this sentence (queued after earlier sentences).
    Speak(String),
    /// Flush synthesis and playback immediately.
    StopSpeaking,
    /// Change speech volume by this many dB.
    AdjustVolumeDb(f32),
    /// Multiply speech speed by this factor.
    AdjustSpeed(f32),
    /// Stop analysing the microphone until push-to-talk is used again.
    MicrophoneOff,
    /// Information for the UI.
    Notify(Event),
}

/// UI-facing events.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// State changed.
    StateChanged(State),
    /// Live hypothesis.
    Partial(String),
    /// Final transcript that was submitted.
    Transcript(String),
    /// A local voice command was executed.
    Command(VoiceCommand),
    /// Speech was cut off by the user.
    Interrupted,
    /// An utterance contained no usable speech.
    NoSpeech,
    /// Recognizer did not answer in time.
    Timeout,
    /// Latency of the last turn (all values in milliseconds, relative to end of user speech).
    Latency(Latency),
}

/// Measured latencies of one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Latency {
    /// End of user speech until the final transcript arrived.
    pub transcript_ms: u64,
    /// End of user speech until the message was submitted.
    pub submit_ms: u64,
    /// End of user speech until the first assistant token.
    pub first_token_ms: Option<u64>,
    /// End of user speech until the first sentence was handed to synthesis.
    pub first_sentence_ms: Option<u64>,
    /// End of user speech until audio reached the speaker.
    pub audio_start_ms: Option<u64>,
}

#[derive(Debug, Default)]
struct Trace {
    speech_end: u64,
    transcript: u64,
    submit: u64,
    first_token: Option<u64>,
    first_sentence: Option<u64>,
}

/// The conversation state machine.
pub struct Session {
    cfg: SessionConfig,
    state: State,
    endpointer: Endpointer,
    chunker: SentenceChunker,
    utterance_ptt: bool,
    partial: String,
    finalize_deadline: Option<u64>,
    speech_run_ms: u64,
    assistant_done: bool,
    spoken_any: bool,
    answer: String,
    last_answer: String,
    trace: Trace,
    awaiting_audio: bool,
    mic_off: bool,
}

impl Session {
    /// Creates an idle session.
    pub fn new(cfg: SessionConfig) -> Self {
        Self {
            endpointer: Endpointer::new(cfg.endpoint.clone()),
            chunker: SentenceChunker::new(cfg.chunker.clone()),
            cfg,
            state: State::Idle,
            utterance_ptt: false,
            partial: String::new(),
            finalize_deadline: None,
            speech_run_ms: 0,
            assistant_done: false,
            spoken_any: false,
            answer: String::new(),
            last_answer: String::new(),
            trace: Trace::default(),
            awaiting_audio: false,
            mic_off: false,
        }
    }

    /// Current state.
    pub fn state(&self) -> State {
        self.state
    }

    /// Replaces the language (takes effect for the next utterance).
    pub fn set_language(&mut self, language: Language) {
        self.cfg.language = language;
    }

    /// Switches between push-to-talk and hands-free. Ignored while a turn is running.
    pub fn set_mode(&mut self, mode: Mode) -> bool {
        if self.state == State::Idle {
            self.cfg.mode = mode;
            self.mic_off = false;
            true
        } else {
            false
        }
    }

    /// Whether the runtime should analyse microphone audio for speech right now.
    /// In push-to-talk mode this is true only while a key-held utterance is recorded.
    pub fn wants_audio(&self) -> bool {
        match self.cfg.mode {
            Mode::PushToTalk => self.state == State::Listening && self.utterance_ptt,
            Mode::HandsFree => !self.mic_off,
        }
    }

    /// Advances the machine.
    pub fn handle(&mut self, input: Input, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::PttDown => self.on_ptt_down(now_ms, &mut out),
            Input::PttUp => self.on_ptt_up(now_ms, &mut out),
            Input::Frame { speech, ms } => self.on_frame(speech, ms, now_ms, &mut out),
            Input::SttPartial(t) => self.on_partial(t, &mut out),
            Input::SttFinal { text } => self.on_final(text, now_ms, &mut out),
            Input::AssistantDelta(d) => self.on_delta(&d, now_ms, &mut out),
            Input::AssistantDone => self.on_done(&mut out),
            Input::PlaybackStarted => self.on_playback_started(now_ms, &mut out),
            Input::PlaybackDrained => self.on_drained(&mut out),
            Input::Stop => self.on_stop(&mut out),
            Input::Tick => self.on_tick(now_ms, &mut out),
        }
        out
    }

    fn set_state(&mut self, s: State, out: &mut Vec<Action>) {
        if self.state != s {
            self.state = s;
            out.push(Action::Notify(Event::StateChanged(s)));
        }
    }

    fn start_utterance(&mut self, ptt: bool, preroll_ms: u64, out: &mut Vec<Action>) {
        self.utterance_ptt = ptt;
        self.partial.clear();
        self.finalize_deadline = None;
        self.speech_run_ms = 0;
        self.mic_off = false;
        out.push(Action::BeginUtterance { preroll_ms });
        self.set_state(State::Listening, out);
    }

    fn interrupt_output(&mut self, out: &mut Vec<Action>) {
        out.push(Action::StopSpeaking);
        out.push(Action::AbortAssistant);
        self.chunker.reset();
        self.answer.clear();
        self.assistant_done = true;
        self.awaiting_audio = false;
        out.push(Action::Notify(Event::Interrupted));
    }

    fn on_ptt_down(&mut self, _now: u64, out: &mut Vec<Action>) {
        match self.state {
            State::Idle => self.start_utterance(true, 0, out),
            State::Thinking | State::Speaking => {
                self.interrupt_output(out);
                self.start_utterance(true, 0, out);
            }
            State::Transcribing => {
                out.push(Action::AbortUtterance);
                self.start_utterance(true, 0, out);
            }
            State::Listening => {}
        }
    }

    fn on_ptt_up(&mut self, now: u64, out: &mut Vec<Action>) {
        if self.state == State::Listening && self.utterance_ptt {
            self.begin_finalize(now, out);
        }
    }

    fn begin_finalize(&mut self, now: u64, out: &mut Vec<Action>) {
        self.trace = Trace {
            speech_end: now,
            ..Trace::default()
        };
        self.finalize_deadline = Some(now + self.cfg.final_timeout_ms);
        self.endpointer.reset();
        out.push(Action::FinalizeUtterance);
        self.set_state(State::Transcribing, out);
    }

    fn on_frame(&mut self, speech: bool, ms: u64, now: u64, out: &mut Vec<Action>) {
        if self.cfg.mode != Mode::HandsFree || self.mic_off {
            return;
        }
        match self.state {
            State::Idle => {
                if let Some(EndpointEvent::Started { lookback_ms }) =
                    self.endpointer.feed(speech, ms)
                {
                    self.start_utterance(false, lookback_ms + 300, out);
                }
            }
            State::Listening if !self.utterance_ptt => {
                // The pause is adapted at the start of the silence and, if configured, again
                // whenever a newer partial transcript arrives (see `on_partial`).
                if self.endpointer.trailing_silence_ms() == 0 && !speech {
                    self.adapt_pause();
                }
                if let Some(EndpointEvent::Ended { .. }) = self.endpointer.feed(speech, ms) {
                    self.begin_finalize(now, out);
                }
            }
            State::Thinking | State::Speaking => {
                if speech {
                    self.speech_run_ms += ms;
                    if self.speech_run_ms >= self.cfg.barge_in_ms {
                        let preroll = self.speech_run_ms + 300;
                        self.interrupt_output(out);
                        self.endpointer.reset();
                        self.start_utterance(false, preroll, out);
                        // The run that triggered the interruption already counts as speech.
                        let _ = self.endpointer.feed(true, self.cfg.endpoint.min_speech_ms);
                    }
                } else {
                    self.speech_run_ms = 0;
                }
            }
            State::Transcribing | State::Listening => {}
        }
    }

    fn adapt_pause(&mut self) {
        let want = required_silence_ms(&self.partial, &self.cfg.language, &self.cfg.endpoint);
        self.endpointer.set_end_silence_ms(want);
    }

    fn on_partial(&mut self, text: String, out: &mut Vec<Action>) {
        if self.state == State::Listening || self.state == State::Transcribing {
            self.partial = text.clone();
            if self.state == State::Listening
                && self.cfg.endpoint.reevaluate_during_pause
                && self.endpointer.trailing_silence_ms() > 0
            {
                self.adapt_pause();
            }
            out.push(Action::Notify(Event::Partial(text)));
        }
    }

    fn on_final(&mut self, text: String, now: u64, out: &mut Vec<Action>) {
        if self.state != State::Transcribing {
            return;
        }
        self.finalize_deadline = None;
        let text = text.trim().to_string();
        if !text.chars().any(char::is_alphanumeric) {
            out.push(Action::Notify(Event::NoSpeech));
            self.set_state(State::Idle, out);
            return;
        }
        if self.cfg.voice_commands {
            if let Some(cmd) = commands::parse(&text, &self.cfg.language) {
                self.run_command(cmd, out);
                return;
            }
        }
        self.trace.transcript = now.saturating_sub(self.trace.speech_end);
        self.trace.submit = self.trace.transcript;
        out.push(Action::Notify(Event::Transcript(text.clone())));
        out.push(Action::Submit(text));
        self.assistant_done = false;
        self.spoken_any = false;
        self.answer.clear();
        self.chunker.reset();
        self.speech_run_ms = 0;
        self.set_state(State::Thinking, out);
    }

    fn run_command(&mut self, cmd: VoiceCommand, out: &mut Vec<Action>) {
        out.push(Action::Notify(Event::Command(cmd)));
        match cmd {
            VoiceCommand::Stop | VoiceCommand::Cancel => {
                out.push(Action::StopSpeaking);
                out.push(Action::AbortAssistant);
            }
            VoiceCommand::Repeat => {
                if self.last_answer.is_empty() {
                    self.set_state(State::Idle, out);
                } else {
                    let text = self.last_answer.clone();
                    self.chunker.reset();
                    self.assistant_done = true;
                    self.spoken_any = false;
                    let mut sentences = self.chunker.push(&text);
                    sentences.extend(self.chunker.finish());
                    for s in sentences {
                        self.spoken_any = true;
                        out.push(Action::Speak(s));
                    }
                    if self.spoken_any {
                        self.awaiting_audio = false;
                        self.set_state(State::Speaking, out);
                        return;
                    }
                    self.set_state(State::Idle, out);
                }
                return;
            }
            VoiceCommand::VolumeUp => out.push(Action::AdjustVolumeDb(3.0)),
            VoiceCommand::VolumeDown => out.push(Action::AdjustVolumeDb(-3.0)),
            VoiceCommand::SpeedUp => out.push(Action::AdjustSpeed(1.15)),
            VoiceCommand::SpeedDown => out.push(Action::AdjustSpeed(1.0 / 1.15)),
            VoiceCommand::MicOff => {
                self.mic_off = true;
                out.push(Action::MicrophoneOff);
            }
        }
        self.set_state(State::Idle, out);
    }

    fn on_delta(&mut self, delta: &str, now: u64, out: &mut Vec<Action>) {
        if self.state != State::Thinking && self.state != State::Speaking {
            return;
        }
        if self.trace.first_token.is_none() {
            self.trace.first_token = Some(now.saturating_sub(self.trace.speech_end));
        }
        self.answer.push_str(delta);
        for s in self.chunker.push(delta) {
            self.emit_sentence(s, now, out);
        }
    }

    fn emit_sentence(&mut self, s: String, now: u64, out: &mut Vec<Action>) {
        if !self.spoken_any {
            self.spoken_any = true;
            self.awaiting_audio = true;
            self.trace.first_sentence = Some(now.saturating_sub(self.trace.speech_end));
        }
        out.push(Action::Speak(s));
        self.set_state(State::Speaking, out);
    }

    fn on_done(&mut self, out: &mut Vec<Action>) {
        if self.state != State::Thinking && self.state != State::Speaking {
            return;
        }
        self.assistant_done = true;
        self.last_answer = std::mem::take(&mut self.answer);
        // Time is irrelevant for the flush; sentences flushed here belong to the same turn.
        for s in self.chunker.finish() {
            if !self.spoken_any {
                self.spoken_any = true;
                self.awaiting_audio = true;
            }
            out.push(Action::Speak(s));
            self.set_state(State::Speaking, out);
        }
        if !self.spoken_any {
            self.set_state(State::Idle, out);
        }
    }

    fn on_playback_started(&mut self, now: u64, out: &mut Vec<Action>) {
        if self.awaiting_audio {
            self.awaiting_audio = false;
            let t = &self.trace;
            out.push(Action::Notify(Event::Latency(Latency {
                transcript_ms: t.transcript,
                submit_ms: t.submit,
                first_token_ms: t.first_token,
                first_sentence_ms: t.first_sentence,
                audio_start_ms: Some(now.saturating_sub(t.speech_end)),
            })));
        }
    }

    fn on_drained(&mut self, out: &mut Vec<Action>) {
        if self.state == State::Speaking && self.assistant_done {
            self.speech_run_ms = 0;
            self.endpointer.reset();
            self.set_state(State::Idle, out);
        }
    }

    fn on_stop(&mut self, out: &mut Vec<Action>) {
        match self.state {
            State::Idle => {}
            State::Listening | State::Transcribing => {
                out.push(Action::AbortUtterance);
                self.finalize_deadline = None;
                self.endpointer.reset();
                self.set_state(State::Idle, out);
            }
            State::Thinking | State::Speaking => {
                self.interrupt_output(out);
                self.set_state(State::Idle, out);
            }
        }
    }

    fn on_tick(&mut self, now: u64, out: &mut Vec<Action>) {
        if let Some(deadline) = self.finalize_deadline {
            if self.state == State::Transcribing && now >= deadline {
                self.finalize_deadline = None;
                out.push(Action::AbortUtterance);
                out.push(Action::Notify(Event::Timeout));
                self.set_state(State::Idle, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ptt() -> Session {
        Session::new(SessionConfig::default())
    }

    fn hands_free() -> Session {
        Session::new(SessionConfig {
            mode: Mode::HandsFree,
            language: Language::German,
            ..SessionConfig::default()
        })
    }

    fn has(actions: &[Action], a: &Action) -> bool {
        actions.contains(a)
    }

    fn speaks(actions: &[Action]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Speak(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    fn frames(s: &mut Session, speech: bool, ms: u64, now: &mut u64) -> Vec<Action> {
        let mut all = Vec::new();
        for _ in 0..ms / 10 {
            *now += 10;
            all.extend(s.handle(Input::Frame { speech, ms: 10 }, *now));
        }
        all
    }

    #[test]
    fn ptt_full_turn_with_latency_report() {
        let mut s = ptt();
        let a = s.handle(Input::PttDown, 0);
        assert!(has(&a, &Action::BeginUtterance { preroll_ms: 0 }));
        assert_eq!(s.state(), State::Listening);
        assert!(s.wants_audio());
        let a = s.handle(Input::SttPartial("wie spät".into()), 500);
        assert!(has(&a, &Action::Notify(Event::Partial("wie spät".into()))));
        let a = s.handle(Input::PttUp, 1000);
        assert!(has(&a, &Action::FinalizeUtterance));
        assert_eq!(s.state(), State::Transcribing);
        assert!(
            !s.wants_audio(),
            "microphone must be idle after key release"
        );
        let a = s.handle(
            Input::SttFinal {
                text: "Wie spät ist es?".into(),
            },
            1200,
        );
        assert!(has(&a, &Action::Submit("Wie spät ist es?".into())));
        assert_eq!(s.state(), State::Thinking);
        let a = s.handle(Input::AssistantDelta("Es ist ".into()), 1500);
        assert!(speaks(&a).is_empty());
        let a = s.handle(
            Input::AssistantDelta("halb drei am Nachmittag. Sonst noch etwas?".into()),
            1600,
        );
        assert_eq!(speaks(&a), vec!["Es ist halb drei am Nachmittag."]);
        assert_eq!(s.state(), State::Speaking);
        let a = s.handle(Input::PlaybackStarted, 1750);
        let lat = a
            .iter()
            .find_map(|x| match x {
                Action::Notify(Event::Latency(l)) => Some(*l),
                _ => None,
            })
            .expect("latency event");
        assert_eq!(lat.transcript_ms, 200);
        assert_eq!(lat.first_token_ms, Some(500));
        assert_eq!(lat.first_sentence_ms, Some(600));
        assert_eq!(lat.audio_start_ms, Some(750));
        let a = s.handle(Input::AssistantDone, 1800);
        assert_eq!(speaks(&a), vec!["Sonst noch etwas?"]);
        s.handle(Input::PlaybackDrained, 3000);
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn drained_before_answer_done_keeps_speaking_state() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 100);
        s.handle(
            Input::SttFinal {
                text: "Erzähl mir etwas".into(),
            },
            200,
        );
        s.handle(
            Input::AssistantDelta("Das ist ein langer Satz hier. ".into()),
            300,
        );
        s.handle(Input::PlaybackDrained, 900);
        assert_eq!(s.state(), State::Speaking);
        s.handle(Input::AssistantDone, 1000);
        s.handle(Input::PlaybackDrained, 1100);
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn ptt_press_interrupts_speech_and_answer() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 100);
        s.handle(
            Input::SttFinal {
                text: "Erzähl etwas".into(),
            },
            200,
        );
        s.handle(
            Input::AssistantDelta("Es war einmal ein König im Land. ".into()),
            300,
        );
        assert_eq!(s.state(), State::Speaking);
        let a = s.handle(Input::PttDown, 400);
        assert!(has(&a, &Action::StopSpeaking));
        assert!(has(&a, &Action::AbortAssistant));
        assert!(has(&a, &Action::BeginUtterance { preroll_ms: 0 }));
        assert_eq!(s.state(), State::Listening);
        // Late tokens of the aborted answer are ignored.
        assert!(s
            .handle(Input::AssistantDelta("Noch ein Satz. ".into()), 450)
            .is_empty());
    }

    #[test]
    fn ptt_mode_never_barges_in_by_voice() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 100);
        s.handle(
            Input::SttFinal {
                text: "Hallo Sky".into(),
            },
            200,
        );
        s.handle(
            Input::AssistantDelta("Guten Tag, schön dich zu hören. ".into()),
            300,
        );
        let mut now = 300;
        let a = frames(&mut s, true, 2000, &mut now);
        assert!(a.is_empty());
        assert_eq!(s.state(), State::Speaking);
        assert!(!s.wants_audio());
    }

    #[test]
    fn hands_free_utterance_ends_after_pause_and_submits() {
        let mut s = hands_free();
        let mut now = 0;
        assert!(frames(&mut s, false, 300, &mut now).is_empty());
        let a = frames(&mut s, true, 1000, &mut now);
        assert!(a.iter().any(|x| matches!(x, Action::BeginUtterance { .. })));
        assert_eq!(s.state(), State::Listening);
        let a = frames(&mut s, false, 700, &mut now);
        assert!(has(&a, &Action::FinalizeUtterance), "{a:?}");
        assert_eq!(s.state(), State::Transcribing);
    }

    #[test]
    fn hands_free_waits_longer_after_unfinished_phrase() {
        let mut s = hands_free();
        let mut now = 0;
        frames(&mut s, true, 800, &mut now);
        s.handle(Input::SttPartial("Ich möchte gern und".into()), now);
        let a = frames(&mut s, false, 700, &mut now);
        assert!(
            !has(&a, &Action::FinalizeUtterance),
            "ended too early after 'und'"
        );
        let a = frames(&mut s, false, 400, &mut now);
        assert!(has(&a, &Action::FinalizeUtterance));
    }

    fn hands_free_with(endpoint: EndpointConfig) -> Session {
        Session::new(SessionConfig {
            mode: Mode::HandsFree,
            language: Language::German,
            endpoint,
            ..SessionConfig::default()
        })
    }

    #[test]
    fn a_full_stop_in_a_partial_does_not_shorten_the_pause_by_default() {
        // Recognizers put full stops at natural pauses inside a sentence; cutting on them
        // ended read-aloud sentences halfway in the benchmark.
        let mut s = hands_free();
        let mut now = 0;
        frames(&mut s, true, 800, &mut now);
        s.handle(Input::SttPartial("Wie ist das Wetter heute?".into()), now);
        let a = frames(&mut s, false, 450, &mut now);
        assert!(!has(&a, &Action::FinalizeUtterance), "ended after 450 ms");
        let a = frames(&mut s, false, 200, &mut now);
        assert!(has(&a, &Action::FinalizeUtterance), "600 ms must end it");
    }

    #[test]
    fn a_shorter_pause_after_a_finished_sentence_can_be_configured() {
        let mut s = hands_free_with(EndpointConfig {
            terminal_pause_pct: 70,
            ..EndpointConfig::default()
        });
        let mut now = 0;
        frames(&mut s, true, 800, &mut now);
        s.handle(Input::SttPartial("Wie ist das Wetter heute?".into()), now);
        let a = frames(&mut s, false, 450, &mut now);
        assert!(has(&a, &Action::FinalizeUtterance), "420 ms should end it");
    }

    #[test]
    fn a_partial_arriving_during_the_pause_extends_it() {
        // The partial that was current when the silence began described earlier audio. The
        // decode that includes the pause says the speaker stopped after a comma.
        let mut s = hands_free();
        let mut now = 0;
        frames(&mut s, true, 800, &mut now);
        s.handle(Input::SttPartial("Ich möchte".into()), now);
        let a = frames(&mut s, false, 300, &mut now);
        assert!(!has(&a, &Action::FinalizeUtterance));
        s.handle(Input::SttPartial("Ich möchte gern,".into()), now);
        let a = frames(&mut s, false, 500, &mut now);
        assert!(
            !has(&a, &Action::FinalizeUtterance),
            "800 ms of silence after a comma must not end the turn"
        );
        let a = frames(&mut s, false, 200, &mut now);
        assert!(has(&a, &Action::FinalizeUtterance), "960 ms ends it");
    }

    #[test]
    fn without_reevaluation_the_pause_is_fixed_when_the_silence_starts() {
        let mut s = hands_free_with(EndpointConfig {
            reevaluate_during_pause: false,
            ..EndpointConfig::default()
        });
        let mut now = 0;
        frames(&mut s, true, 800, &mut now);
        s.handle(Input::SttPartial("Ich möchte".into()), now);
        frames(&mut s, false, 300, &mut now);
        s.handle(Input::SttPartial("Ich möchte gern,".into()), now);
        let a = frames(&mut s, false, 400, &mut now);
        assert!(has(&a, &Action::FinalizeUtterance), "600 ms ends it");
    }

    #[test]
    fn hands_free_voice_barge_in_stops_speech_and_listens() {
        let mut s = hands_free();
        let mut now = 0;
        frames(&mut s, true, 500, &mut now);
        frames(&mut s, false, 700, &mut now);
        s.handle(
            Input::SttFinal {
                text: "Erzähl mir eine Geschichte".into(),
            },
            now + 100,
        );
        s.handle(
            Input::AssistantDelta("Es war einmal ein tapferer Ritter im Wald. ".into()),
            now + 200,
        );
        assert_eq!(s.state(), State::Speaking);
        // A cough of 120 ms must not interrupt.
        let a = frames(&mut s, true, 120, &mut now);
        assert!(a.is_empty());
        frames(&mut s, false, 100, &mut now);
        // Sustained speech does.
        let a = frames(&mut s, true, 300, &mut now);
        assert!(has(&a, &Action::StopSpeaking), "{a:?}");
        assert!(has(&a, &Action::AbortAssistant));
        assert!(a
            .iter()
            .any(|x| matches!(x, Action::BeginUtterance { preroll_ms } if *preroll_ms >= 250)));
        assert_eq!(s.state(), State::Listening);
    }

    #[test]
    fn stop_button_works_in_every_state() {
        let mut s = ptt();
        assert!(s.handle(Input::Stop, 0).is_empty());
        s.handle(Input::PttDown, 0);
        let a = s.handle(Input::Stop, 10);
        assert!(has(&a, &Action::AbortUtterance));
        assert_eq!(s.state(), State::Idle);
        s.handle(Input::PttDown, 20);
        s.handle(Input::PttUp, 30);
        s.handle(
            Input::SttFinal {
                text: "Hallo Sky".into(),
            },
            40,
        );
        let a = s.handle(Input::Stop, 50);
        assert!(has(&a, &Action::AbortAssistant) && has(&a, &Action::StopSpeaking));
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn stop_command_is_local_and_not_submitted() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 10);
        let a = s.handle(
            Input::SttFinal {
                text: "Stopp!".into(),
            },
            20,
        );
        assert!(!a.iter().any(|x| matches!(x, Action::Submit(_))));
        assert!(has(&a, &Action::StopSpeaking));
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn volume_speed_and_mic_commands() {
        let mut s = Session::new(SessionConfig {
            language: Language::German,
            ..SessionConfig::default()
        });
        let mut run = |text: &str| {
            s.handle(Input::PttDown, 0);
            s.handle(Input::PttUp, 1);
            s.handle(Input::SttFinal { text: text.into() }, 2)
        };
        assert!(has(&run("Lauter"), &Action::AdjustVolumeDb(3.0)));
        assert!(has(&run("Leiser"), &Action::AdjustVolumeDb(-3.0)));
        assert!(has(&run("Schneller"), &Action::AdjustSpeed(1.15)));
        assert!(has(&run("Mikrofon aus"), &Action::MicrophoneOff));
    }

    #[test]
    fn repeat_command_speaks_last_answer_again() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 1);
        s.handle(
            Input::SttFinal {
                text: "Wie viel ist zwei plus zwei".into(),
            },
            2,
        );
        s.handle(Input::AssistantDelta("Zwei plus zwei ist vier.".into()), 3);
        s.handle(Input::AssistantDone, 4);
        s.handle(Input::PlaybackDrained, 5);
        assert_eq!(s.state(), State::Idle);
        s.handle(Input::PttDown, 10);
        s.handle(Input::PttUp, 11);
        let a = s.handle(
            Input::SttFinal {
                text: "Nochmal".into(),
            },
            12,
        );
        assert_eq!(speaks(&a), vec!["Zwei plus zwei ist vier."]);
        assert_eq!(s.state(), State::Speaking);
    }

    #[test]
    fn repeat_without_previous_answer_is_silent() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 1);
        let a = s.handle(
            Input::SttFinal {
                text: "Nochmal".into(),
            },
            2,
        );
        assert!(speaks(&a).is_empty());
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn empty_transcript_returns_to_idle() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 1);
        let a = s.handle(
            Input::SttFinal {
                text: "  ... ".into(),
            },
            2,
        );
        assert!(has(&a, &Action::Notify(Event::NoSpeech)));
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn transcript_timeout_recovers() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 100);
        assert!(s.handle(Input::Tick, 5000).is_empty());
        let a = s.handle(Input::Tick, 8200);
        assert!(has(&a, &Action::Notify(Event::Timeout)));
        assert_eq!(s.state(), State::Idle);
        // A late final from the abandoned utterance is ignored.
        assert!(s
            .handle(
                Input::SttFinal {
                    text: "zu spät".into()
                },
                9000
            )
            .is_empty());
    }

    #[test]
    fn answer_without_speakable_text_ends_idle() {
        let mut s = ptt();
        s.handle(Input::PttDown, 0);
        s.handle(Input::PttUp, 1);
        s.handle(
            Input::SttFinal {
                text: "Zeig mir Code".into(),
            },
            2,
        );
        let mut a = s.handle(Input::AssistantDelta("```\nlet x = 1;\n```".into()), 3);
        a.extend(s.handle(Input::AssistantDone, 4));
        // Only the placeholder is spoken, never the code.
        assert_eq!(speaks(&a), vec!["Code block omitted."]);
    }

    #[test]
    fn mode_switch_only_when_idle() {
        let mut s = ptt();
        assert!(s.set_mode(Mode::HandsFree));
        s.handle(
            Input::Frame {
                speech: true,
                ms: 200,
            },
            0,
        );
        assert!(!s.set_mode(Mode::PushToTalk));
    }

    #[test]
    fn mic_off_command_stops_hands_free_listening() {
        let mut s = hands_free();
        let mut now = 0;
        frames(&mut s, true, 500, &mut now);
        frames(&mut s, false, 700, &mut now);
        s.handle(
            Input::SttFinal {
                text: "Mikrofon aus".into(),
            },
            now,
        );
        assert!(!s.wants_audio());
        assert!(frames(&mut s, true, 1000, &mut now).is_empty());
        assert_eq!(s.state(), State::Idle);
    }
}
