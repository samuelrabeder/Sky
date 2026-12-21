# ADR 0022: Voice engine (`sky-voice`)

Status: proposed (renumbered from 0021, which is dynamic resource management, at integration on 2026-12-20)

## Context

Chapter 09 asks for push-to-talk, local speech-to-text, optional text-to-speech, voice activity detection and a natural, interruptible conversation, fully offline, with no stored audio. The user's voice brief adds wake word, echo cancellation, noise suppression, device selection, volume and speed control, voice management, German (including Austrian), English and reproducible benchmarks.

## Decisions

1. **One crate, backend-neutral traits.** `sky-voice` defines `Recognizer`, `Synthesizer`, `Vad` and `CaptureSource`/`PlaybackSink`. Backends sit behind Cargo features (`sherpa`, `whispercpp`, `audio-io`) so a plain `cargo build` of the workspace needs no native audio or ONNX libraries.
2. **sherpa-onnx (Apache-2.0) is the first backend.** One runtime covers Whisper, Parakeet, Silero VAD, Piper and Kokoro. whisper.cpp is available as a second STT backend (feature `whispercpp`).
3. **The conversation logic is a pure state machine** (`session.rs`): inputs and a millisecond timestamp in, actions out. Barge-in, pause handling, commands and latency tracing are therefore unit-tested without devices or models.
4. **Push-to-talk records only while the key is held.** The microphone stream is opened on press and closed after release (plus a 120 ms tail). Voice barge-in exists only in the opt-in hands-free mode; in push-to-talk mode the key is the interrupt.
5. **Barge-in is a generation counter.** Stopping increments an atomic that the synthesis thread checks per chunk, and the playback queue is cleared in the same step, so output stops within one device buffer.
6. **eSpeak NG (GPL-3.0) is never linked.** sherpa-onnx 2.x no longer contains it (checked: the shipped static libraries have no eSpeak symbols, and the library prints that eSpeak is "no longer used"). Piper voices need phonemes, so they are produced by running the user-installed `espeak-ng` program as a separate process (text on stdin, IPA on stdout, no shell). Without it Piper is unavailable and everything else works. Kokoro (English) does not need it.
7. **No audio on disk.** Utterance and pre-roll buffers are bounded in-memory queues; the pre-roll is zeroed on drop. Nothing in the crate opens a file for writing.
8. **Offline voice commands only control Sky itself** (stop, cancel, repeat, louder/quieter, faster/slower, microphone off). They never reach the desktop, files or the model, and only exact short phrases match (at most five words).

## Consequences

- German TTS depends on an external GPL program until a permissively licensed German voice with a lexicon front end exists (Kokoro has no German voice). Operating-system voices are the planned fallback and are not implemented yet.
- Quality figures for Austrian German are unknown: no recognizer here is trained specifically for it and no open test set was found.
- Model assets must be fetched with checksum verification; the shared downloader (`sky-assets`) is not written yet.
