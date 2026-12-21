Machine: Intel(R) Xeon(R) Processor @ 2.10GHz, 4 logical cores, 16087 MB RAM, Linux (Ubuntu 24.04); release build; 4 threads; commit `6fb691ca66`; GPU: none detected (nvidia-smi not available); GPU numbers not measured.

### Speech recognition (FLEURS test subset, real speech)

| Engine | Language | Utterances | Audio (min) | WER | RTF (total) | RTF p50 | RTF p95 | Load (ms) | RSS after load (MB) | Peak RSS while decoding (MB) | Avg. cores busy |
|---|---|---|---|---|---|---|---|---|---|---|---|
| sherpa-parakeet | de | 30 | 7.1 | 4.8 % | 0.065 | 0.064 | 0.086 | 10214 | 876 | 1384 | 3.96 |
| sherpa-parakeet | en | 30 | 5.5 | 6.0 % | 0.062 | 0.062 | 0.074 | 10214 | 876 | 1384 | 3.96 |
| sherpa-whisper:base | de | 30 | 7.1 | 15.8 % | 0.098 | 0.109 | 0.143 | 3007 | 266 | 770 | 3.73 |
| sherpa-whisper:base | en | 30 | 5.5 | 9.4 % | 0.096 | 0.096 | 0.126 | 3007 | 266 | 770 | 3.73 |
| sherpa-whisper:small | de | 30 | 7.1 | 8.4 % | 0.315 | 0.324 | 0.483 | 5982 | 516 | 1430 | 3.9 |
| sherpa-whisper:small | en | 30 | 5.5 | 7.0 % | 0.293 | 0.297 | 0.418 | 5982 | 516 | 1430 | 3.9 |
| sherpa-whisper:tiny | de | 30 | 7.1 | 40.4 % | 0.063 | 0.068 | 0.09 | 2749 | 199 | 526 | 3.59 |
| sherpa-whisper:tiny | en | 30 | 5.5 | 17.3 % | 0.054 | 0.054 | 0.07 | 2749 | 199 | 526 | 3.59 |

RTF = decode time / audio duration (lower is faster). The decode run covers both languages, so the memory and core columns are the same for both rows of an engine.

### Voice activity detection

Padding (2 s before and after each clip) is noise only, so any flagged frame there is a false positive. Coverage is the flagged share of the clip frames; natural pauses make 100 % unreachable.

| Noise | SNR (dB) | Detector | False positives in padding | Clip coverage | Cost (µs per 10 ms frame) |
|---|---|---|---|---|---|
| babble | 0.0 | energy | 88.3 % | 95.6 % | 0.2 |
| babble | 0.0 | silero | 78.4 % | 96.9 % | 55.5 |
| babble | 10.0 | energy | 71.9 % | 86.2 % | 0.2 |
| babble | 10.0 | silero | 54.2 % | 88.7 % | 46.2 |
| babble | 20.0 | energy | 32.2 % | 61.7 % | 0.2 |
| babble | 20.0 | silero | 27.8 % | 69.8 % | 42.8 |
| babble | 5.0 | energy | 83.3 % | 93.7 % | 0.2 |
| babble | 5.0 | silero | 63.0 % | 94.1 % | 54.1 |
| pink | 0.0 | energy | 0.5 % | 10.5 % | 0.2 |
| pink | 0.0 | silero | 0.0 % | 45.5 % | 39.4 |
| pink | 10.0 | energy | 0.5 % | 38.6 % | 0.2 |
| pink | 10.0 | silero | 0.0 % | 67.2 % | 42.1 |
| pink | 20.0 | energy | 0.3 % | 50.8 % | 0.2 |
| pink | 20.0 | silero | 0.1 % | 71.8 % | 44.1 |
| pink | 5.0 | energy | 0.5 % | 28.5 % | 0.2 |
| pink | 5.0 | silero | 0.0 % | 63.7 % | 41.0 |
| quiet | - | energy | 0.0 % | 56.0 % | 0.2 |
| quiet | - | silero | 0.0 % | 67.6 % | 40.4 |
| white | 0.0 | energy | 0.0 % | 2.1 % | 0.2 |
| white | 0.0 | silero | 0.0 % | 29.9 % | 37.9 |
| white | 10.0 | energy | 0.0 % | 31.7 % | 0.2 |
| white | 10.0 | silero | 0.0 % | 67.7 % | 40.6 |
| white | 20.0 | energy | 0.0 % | 45.9 % | 0.2 |
| white | 20.0 | silero | 0.1 % | 70.5 % | 42.6 |
| white | 5.0 | energy | 0.0 % | 14.1 % | 0.2 |
| white | 5.0 | silero | 0.0 % | 59.2 % | 38.7 |

### Speech synthesis

RTF = synthesis time / audio duration (lower is faster). WER is a round trip through a recognizer: a proxy for intelligibility, not for naturalness. Mean opinion scores were not measured.

| Voice | Sentences | RTF | First audio p50 (ms) | Load (ms) | RSS after load (MB) | Peak RSS (MB) | Intelligibility WER | Checked with |
|---|---|---|---|---|---|---|---|---|
| piper-de | 5 | 0.058 | 160.0 | 1871 | 808 | 956 | 4.3 % | sherpa-parakeet |
| piper-en | 5 | 0.043 | 153.0 | 2313 | 856 | 947 | 9.4 % | sherpa-parakeet |
| kokoro | 5 | 0.34 | 892.0 | 6618 | 1221 | 1310 | 0.0 % | sherpa-parakeet |

### End to end (sherpa-parakeet + piper-de)

Microphone frames are paced in real time into the engine (hands-free mode, Silero VAD, endpoint pause 600 ms base); the language model is a stand-in with the stated first-token delay and speed; speaker is a virtual device. Latency is measured on the wall clock from the last sample of the user's speech to the first audio sample reaching the speaker queue consumer.

Language-model stand-in: first token after 0 ms, then 30.0 words/s. Runs: 10; turns in which the engine waited for the whole clip: 2; turns cut off early by a pause inside the sentence (excluded from the percentiles): 8.

| Interval (from the last sample of speech) | p50 (ms) | p95 (ms) |
|---|---|---|
| to submitted transcript | 776.0 | 846.2 |
| to first audio at the speaker | 1059.5 | 1140.95 |

Peak RSS during the runs: 1183 MB; average cores busy: 1.65.

### How to read these numbers

* FLEURS is read speech of single sentences, standard German and US English. It says little about conversational speech, dialects (Austrian German included) or a real room. Subsets are 30 utterances per language here (`LIMIT`); the manifests hold 100.
* The VAD "babble" rows overlay other speech clips, so a flagged frame in the padding is partly correct behaviour, not a pure false positive. Noise is scaled relative to the clip's RMS, which makes the pink and white rows hard for the energy detector.
* In the end-to-end test most turns were **cut off by a pause inside the sentence**: the 600 ms base pause ended the utterance mid-sentence, the partial transcript was submitted and the rest of the clip was then treated as new speech. This is a finding about the endpoint settings for read speech, not a measurement of the full pipeline; only the turns marked complete are in the percentiles. The endpoint pause needs tuning (or better turn detection) before hands-free mode is usable.
* The language model in the end-to-end test is a stand-in; real first-token latency comes on top.
