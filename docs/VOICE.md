# Voice engine

Status: **work in progress** on branch `feature/voice-engine` (chapter 09). What exists, what was measured and what is open is listed in [progress/voice.md](progress/voice.md). Nothing here is wired into the desktop app yet.

## What exists

| Module | Purpose | Verified how |
|---|---|---|
| `audio` | f32/i16 conversion, mono downmix, streaming resampler, gain, pre-roll buffer that is zeroed on drop | unit tests |
| `denoise` | RNNoise noise suppression (`nnnoiseless`, BSD-3-Clause) on 10 ms frames | unit test: stationary noise attenuated by more than 10 dB |
| `aec` | Echo cancellation (SpeexDSP via `aec-rs`) with a bounded reference queue | unit test with a simulated two-path echo: more than 15 dB reduction after convergence |
| `vad` | `Vad` trait, adaptive `EnergyVad`; Silero through the `sherpa` feature | unit tests; Silero on real speech (`tests/sherpa_models.rs`) |
| `endpoint` | utterance start/end, adaptive pause from the partial transcript ("und" or a trailing comma wait longer); a full stop does **not** shorten the pause by default (see "Endpoint tuning") | unit tests |
| `stt` | `Recognizer` trait, `StreamingTranscriber` (partials every 500 ms, final on the whole utterance), hallucination filter for silence | unit tests |
| `tts` | `Synthesizer` trait, voices, speed clamp, external eSpeak NG phonemizer | unit tests; real `espeak-ng` when installed |
| `chunker` | streamed answer to speakable sentences: Markdown stripped, code blocks and URLs not read aloud, abbreviations kept | unit tests |
| `commands` | offline voice commands, German and English | unit tests (every phrase) |
| `session` | conversation state machine: push-to-talk, hands-free, barge-in, stop, repeat, timeouts, latency trace | 18 unit tests |
| `engine` | threads for capture, recognition, synthesis and control around the session | `tests/engine_fake.rs`: 5 tests with scripted models and virtual devices, repeated runs stable |
| `io`, `devices` | virtual devices; real devices through `cpal` (`audio-io` feature) | virtual: tests. Real: only error paths, **no audio hardware was available** |
| `sherpa` | Whisper, Parakeet, Silero VAD, Piper, Kokoro through sherpa-onnx | `tests/sherpa_models.rs` with real models (opt-in) |
| `whispercpp` | whisper.cpp through `whisper-rs` | builds; see "Known problems" |

Features: `sherpa`, `whispercpp`, `audio-io`, `bench`. The default build has none of them.

## Behaviour

* **Push-to-talk:** the microphone stream is opened on key press and closed about 120 ms after release. Audio outside the key press is not analysed and not kept.
* **Hands-free (opt-in):** the VAD starts an utterance (120 ms of speech), the pause that ends it adapts to the text so far (finished sentence: 70 % of the base pause but at least 350 ms; trailing "und", "äh", comma: 160 % up to 1.5 s). Echo cancellation and RNNoise run only in this mode.
* **Interrupting Sky:** in hands-free mode 250 ms of continuous speech stops playback, aborts the answer and starts listening, with the speech so far as pre-roll. In push-to-talk mode the key does the same. The stop button works in every state.
* **Streaming output:** the answer is cut into sentences as tokens arrive and each sentence goes to synthesis immediately; a long first sentence is split at a comma after about 110 characters.
* **Local commands:** "Stopp", "Abbrechen", "Nochmal", "Lauter/Leiser", "Schneller/Langsamer", "Mikrofon aus" and English equivalents are executed locally and not sent to the model.
* **No audio storage:** buffers are bounded in memory. The crate never opens a file for writing.

## Models, licences and hardware

"Checked" means the licence text or model card was fetched in this session; "not checked" means it is stated from general knowledge and must be verified before shipping.

| Component | Role | Licence | Status | Size / hardware (measured here unless marked) |
|---|---|---|---|---|
| sherpa-onnx 2.0.4 | runtime | Apache-2.0 | checked | static CPU build; no eSpeak NG symbols in the libraries |
| ONNX Runtime | inference | MIT | not checked | inside sherpa-onnx |
| Whisper tiny / base / small (int8, ONNX) | STT, 99 languages | MIT (repository LICENSE) | checked | files 103 / 160 / 375 MB; see results |
| whisper.cpp | STT runtime | MIT | checked | `ggml-tiny/base/small` 78 / 148 / 488 MB; builds with CMake |
| faster-whisper | STT runtime | MIT | checked | **not integrated and not measured**: needs CTranslate2 and Python or a C++ build |
| Parakeet TDT 0.6b v3 (int8) | STT, 25 European languages incl. German, English | CC-BY-4.0 (model card in the package): attribution required | checked | 672 MB on disk; measured on the benchmark host: 876 MB RSS after load, 1384 MB peak (see benchmarks/voice/RESULTS.md) |
| Silero VAD | VAD | MIT | checked | 0.6 MB |
| Piper voices (sherpa-onnx packages) | TTS | **per voice**. `de_DE-thorsten-medium`: dataset CC0, but fine-tuned from the US English "lessac" voice; `en_US-amy-low`: dataset licence "see URL" | thorsten card checked; lessac and amy datasets **not checked** | 63 MB (thorsten) |
| Piper engine | TTS runtime | original repository archived (licence page not reachable); successor is GPL-3.0 | successor checked | not used: sherpa-onnx runs the model files |
| eSpeak NG | phonemes for Piper | GPL-3.0-or-later | checked | **not linked**; user-installed program, separate process |
| Kokoro 82M multi-lang v1.0 | TTS, English voices used | Apache-2.0 | checked (package LICENSE) | 330 MB; German is **not** available |
| RNNoise / `nnnoiseless` | denoise | BSD-3-Clause | checked | negligible |
| SpeexDSP / `aec-rs` | echo cancellation | BSD-3-Clause (library), MIT (wrapper) | wrapper checked | negligible |
| `cpal`, `rubato`, `sha2`, `sysinfo`, `whisper-rs` | I/O, resampling, hashing, measurement, binding | Apache-2.0, MIT, MIT/Apache-2.0, MIT, Unlicense | checked in crate metadata | |
| Moonshine | STT, English and streaming models | MIT; legacy non-English models non-commercial | checked | **evaluated by licence only, not integrated** |
| Canary, SenseVoice, Vosk, XTTS, F5-TTS and others | | | **not evaluated** | |

Wake word: **not implemented.** A neural keyword spotter needs a model for the chosen phrase; the plan is a VAD-gated tiny recognizer (any language, any phrase, local) as an opt-in. Neither is built.

Voice management: voices are described by `tts::Voice` (id, name, language, model, speaker index) and the engine switches speaker per sentence. Kokoro exposes 28 English voices (American and British). There is no settings UI and no voice installer yet.

Austrian German: the German acoustic models are used unchanged (`Language::GermanAustria` only affects phrase lists). **Recognition quality on Austrian speech is unknown**; the FLEURS German test set is standard German and no open Austrian speech set was found.

## Fetching models

**In the app** the model for dictation is downloaded from Settings, Voice; see "Dictation in the app". The rest of this section is for benchmarks and tests.

The sherpa-onnx packages are release assets of the upstream project (`asr-models`, `tts-models`). Their tags are mutable, so every file is pinned by SHA-256 below and must be verified after download (`curl` and `sha256sum`).

| File | SHA-256 |
|---|---|
| `sherpa-onnx-whisper-tiny.tar.bz2` | `c46116994e539aa165266d96b325252728429c12535eb9d8b6a2b10f129e66b1` |
| `sherpa-onnx-whisper-base.tar.bz2` | `911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de` |
| `sherpa-onnx-whisper-small.tar.bz2` | `486a46afbb7ba798507190ffe02fea2dd726049af212e774537efac6afb210a6` |
| `sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2` | `a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1` |
| `vits-piper-de_DE-thorsten-medium.tar.bz2` | `50487d9c95fdf2191f31d2588569381063ba1591dcd4c7d4bdd30f12b2191714` |
| `vits-piper-en_US-amy-low.tar.bz2` | `c70f5284a09a7fd4ed203b39b2ff51cac1432b422b852eb647b481dade3cf639` |
| `kokoro-multi-lang-v1_0.tar.bz2` | `60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4` |
| `silero_vad.onnx` | `9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6` |
| `ggml-tiny.bin` / `ggml-base.bin` / `ggml-small.bin` (whisper.cpp) | `be07e048…1b21` / `60ed5bc3…2efe` / `1be3a9b2…987b` (full values in `docs/benchmarks/voice/SHA256SUMS`) |
| `sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2` | `26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed` |

The sherpa-onnx build script downloads its native library itself. Behind a TLS-intercepting proxy this fails; download the archive manually and set `SHERPA_ONNX_ARCHIVE_DIR` to its folder (this is how it was built here).

## Reproducing the benchmarks

1. Download and extract the model packages into one folder `MODELS` (plus `silero_vad.onnx` in it).
2. Fetch the FLEURS German and English test sets (`google/fleurs`, CC-BY-4.0, files `data/<lang>/test.tsv` and `data/<lang>/audio/test.tar.gz`) and build the subsets: `python3 -I scripts/voice/build_fleurs_subset.py --lang de_de --tsv test.tsv --tar test.tar.gz --n 100 --out CORPUS/de` (same for `en_us` into `CORPUS/en`). The subset is the first 100 utterances ordered by SHA-256 of the file name: no randomness.
3. `MODELS=… CORPUS=… OUT=… scripts/voice/run_benchmarks.sh` (optional `LIMIT`, `THREADS`).
4. Every result file records the commit, CPU, core count, build profile, thread count, the SHA-256 of the model files and manifests, and the command line. Word error rate is pooled (total errors over total reference words) after lower-casing, removing punctuation and folding umlauts.

GPU: no GPU was available. `nvidia-smi` is queried and recorded when present; **no GPU measurement exists**.

## Endpoint tuning (hands-free)

`EndpointConfig` (in `SessionConfig.endpoint`): `end_silence_ms` (600), `terminal_pause_pct` (100), `continuation_pause_pct` (160), `max_end_silence_ms` (1500), `reevaluate_during_pause` (true).

**Why a full stop no longer shortens the pause.** The recognizer re-decodes the growing utterance and Parakeet puts a full stop into partial results at natural pauses inside a sentence ("Sechs Geiseln, darunter die Kinder." while the sentence goes on). The old rule treated that as a finished sentence and shortened the pause to 420 ms. `terminal_pause_pct < 100` is still available for recognizers whose partials are reliable.

**Re-evaluation.** The partial that is current when a pause begins describes audio from before the pause. With `reevaluate_during_pause` the pause is recomputed whenever a newer partial arrives while the silence runs.

**Measurement** (`sky-voice-bench e2e`, Parakeet TDT 0.6B v3 int8 + Piper, 20 FLEURS German clips, 4 CPU cores, no GPU, real-time feed, 1 run per clip; raw files `docs/benchmarks/voice/e2e-endpoint-*.json`). Speech end is the last frame the VAD flags in the clip. FLEURS clips contain several sentences, so a turn that ends at a sentence end of the reference counts as correct ("split"); a turn boundary anywhere else counts as a mid-sentence cut (boundary within 2 words of a sentence end of the reference is tolerated).

| Setting | mid-sentence cuts (of 20) | split at sentence end | speech end → submit, same 10 clips, p50 / p95 | mean WER |
|---|---|---|---|---|
| old: 600 ms, full stop 70 %, no re-evaluation | 5 | 3 | 945 / 1093 ms | 0.062 |
| new default: 600 ms, full stop 100 %, re-evaluation | 2 | 3 | 1115 / 2119 ms | 0.057 |
| 800 ms | 2 | 1 | 1503 / 2881 ms | 0.050 |
| 500 ms | 3 | 3 | not compared (other clip set) | 0.056 |

Reading: the change roughly halves the mid-sentence cuts here (5 → 2) and costs about 170 ms at p50 and more at p95 on the clips that all runs handled alone. 800 ms is slower without fewer cuts; some FLEURS clips have pauses of more than a second inside a sentence, which no pause setting below turn-taking latency would survive. **Limits:** 20 clips, one run each, read speech (not conversational), one recognizer, one machine, no real microphone; differences of one turn are within noise. Latency includes recognizer decode time, which grows with utterance length. The 600 ms default is kept; revisit with real microphone recordings.

**Correction to the earlier report.** The first end-to-end run reported "8 of 10 turns cut mid-sentence". That count measured against the end of the audio file (which has trailing silence) and used only the last submit; it overstated the problem. The numbers above replace it.

## Dictation in the app (V6-4)

Dictation turns speech into text in the message box. It is off until the user turns on **Settings, Voice**. It uses the push-to-talk mode of the engine with spoken commands switched off, so every word becomes text ("Stopp" is dictated, not executed), and no synthesizer.

* **Two ways to record.** Click the microphone in the message box, speak, click again; or hold the push-to-talk key (default `Ctrl+Space`, changeable). Every recording ends by itself after two minutes. The emergency stop, *Always deny* for the microphone in Settings › Permissions and switching voice input off end it at once and refuse new ones. The key and the click never end each other's recording. `Esc` throws a running recording away.
* **Draft first.** The text is appended after the draft, separated by one space (a draft that ends in a line break stays that way). It never replaces anything, also not text typed while speaking.
* **Auto-send** is off by default. Even when on, the text is only sent without a click if the draft was empty when the recording started and still is, nothing is attached, the selected model runs on this computer and a message can be sent right now. In every other case the text goes into the draft. The rule is `canAutoSend` in `apps/desktop/src/lib/voice.ts`, unit-tested one condition at a time.
* **Key conflicts.** The key is a global shortcut and is only registered while voice input is on. When the system refuses it (another application holds it, or the session forbids global keys, as Wayland does), `voice_status` says why and suggests a free key from a short list; `voice_check_hotkey` does the same before a key is saved. On Linux with IBus or Fcitx a warning appears for `Ctrl+Space`, because input methods commonly use it. Measured on X11 (Xvfb): a second process registering a key that another process holds gets `AlreadyRegistered` from the shortcut library, which is what the check relies on.
* **Key repeat.** X11 can report a held key as release and press pairs. A release only takes effect after 60 ms; a press inside that time cancels it (`PttKey`, tested with simulated pairs).
* **Models.** The recognizer (Parakeet int8, CC BY 4.0) and the voice activity detector (Silero, MIT) are not part of the app. Settings, Voice shows size (672 MB), sources and licences and downloads them when the user clicks: file by file from a fixed Hugging Face revision and from the sherpa-onnx release, each checked against a size and SHA-256 in the program (`crates/sky-assets/src/catalog.rs`) before it gets its final name. The download goes on when the settings are closed, can be stopped, and continues where it stopped, also after a crash. "Check files" reads everything again and replaces damaged files. Without the internet: put `silero_vad.onnx` and the folder `sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8` with its four files into `voice-models` inside Sky's data folder. With `SKY_VOICE_MODEL_DIR` the folder is the user's: Sky reads it, lists missing files by name, and neither downloads into it nor deletes from it.
* **Long recordings.** An utterance that reaches 30 s is cut at the quietest place of its second half; the part before is worked out at once and its audio released (`StreamingTranscriber`). So memory stays bounded and nothing is lost. Before, audio older than 60 s was dropped silently: a long dictation, or a short one followed by a long pause, lost its beginning. Measured on 40 FLEURS German clips joined to 522 s (one run, 4 CPU cores): word error rate 4.5 % in segments, 5.3 % clip by clip, 1.1 s from the end of the recording to the text.
* **Loading.** The first recording loads the recognizer (about 3 s when the files are cached, longer from a slow disk). The microphone opens at once and the model loads in the background (`stt::Deferred`); what is said meanwhile is kept and recognised afterwards. If loading fails, the recording ends with the error and the next one tries again. The models are released after five minutes without a recording, or earlier if the resource profile says so (Eco: two minutes) or memory runs short; never during a recording. Settings › Resources shows their memory: they live inside Sky's process, so the figure is how much that process has grown since they were loaded.
* **Build.** The recognizer and microphone access are behind the Cargo feature `voice` of `sky-desktop` (`audio-io` and `sherpa` of this crate; ALSA headers on Linux). The Linux packages are built with it; `scripts/release/native.py` fetches the prebuilt recognizer library, checks it against a SHA-256 in `native.json` and stops when it does not match. Windows and macOS are pinned but not enabled until somebody has tried them there. Without the feature the app has the settings, key handling and events but cannot record; the voice tab is then hidden unless voice input is already on.
* **Privacy.** The microphone is open only while a recording runs (it closes about 120 ms after release); nothing is stored; recognition is local. The events carry text and levels, never file paths.

## Known problems and open work

See [progress/voice.md](progress/voice.md).

## The Sky Dot shows the microphone (R-28)

The Dot is the privacy indicator for the microphone. While a dictation records, the capture code
sets the Dot to `listening` itself (`features/dot::set_microphone`, called from the voice event sink
in `voice.rs`), and `dot_set_state` from the chat window cannot replace that state until the
microphone is closed again; then the Dot shows what the chat window last reported. The wake word
(V6-5) will add an `armed` microphone state the same way. Tests: `features::dot::tests::an_open_microphone_cannot_be_hidden_by_the_chat_window`
and `voice::tests::the_dot_follows_the_microphone`. The real Dot window was not run here
(headless build, no Tauri window), so the end-to-end path through the window is untested.
