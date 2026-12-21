#!/usr/bin/env python3
"""Renders benchmark JSON files from `sky-voice-bench` as Markdown tables.

Usage: summarize_results.py RESULT_DIR > RESULTS.md
Only numbers present in the JSON files are printed; nothing is estimated.
"""
import glob
import json
import sys
from pathlib import Path


def load(pattern):
    return [json.load(open(f, encoding="utf-8")) for f in sorted(glob.glob(pattern))]


def main() -> int:
    d = Path(sys.argv[1])
    out = []
    stt = load(str(d / "stt-*.json"))
    if stt:
        env = stt[0]["env"]
        out.append(f"Machine: {env['cpu']}, {env['logical_cores']} logical cores, {env['ram_total_mb']} MB RAM, {env['os']}; "
                   f"{env['build']} build; {env['threads_used']} threads; commit `{env['git_commit'][:10]}`; GPU: {env['gpu']}.\n")
        out.append("### Speech recognition (FLEURS test subset, real speech)\n")
        out.append("| Engine | Language | Utterances | Audio (min) | WER | RTF (total) | RTF p50 | RTF p95 | Load (ms) | RSS after load (MB) | Peak RSS while decoding (MB) | Avg. cores busy |")
        out.append("|---|---|---|---|---|---|---|---|---|---|---|---|")
        for r in stt:
            for lang, v in sorted(r["per_language"].items()):
                dr = r["decode_run"]
                out.append(f"| {r['engine']} | {lang} | {v['utterances']} | {v['audio_minutes']} | {v['wer_pooled']*100:.1f} % | {v['rtf_total']} | {v['rtf_p50']} | {v['rtf_p95']} | {r['load_ms']} | {r['rss_after_load_mb']} | {dr['peak_rss_mb']} | {dr['avg_cores_busy']} |")
        out.append("\nRTF = decode time / audio duration (lower is faster). The decode run covers both languages, so the memory and core columns are the same for both rows of an engine.\n")
    for v in load(str(d / "vad.json")):
        out.append("### Voice activity detection\n")
        out.append(v["note"] + "\n")
        out.append("| Noise | SNR (dB) | Detector | False positives in padding | Clip coverage | Cost (µs per 10 ms frame) |")
        out.append("|---|---|---|---|---|---|")
        for r in v["results"]:
            out.append(f"| {r['noise']} | {r['snr_db'] if r['snr_db'] is not None else '-'} | {r['detector']} | {r['false_positive_rate_in_padding']*100:.1f} % | {r['clip_coverage']*100:.1f} % | {r['cost_us_per_10ms_frame']} |")
        out.append("")
    for t in load(str(d / "tts.json")):
        out.append("### Speech synthesis\n")
        out.append(t["note"] + "\n")
        out.append("| Voice | Sentences | RTF | First audio p50 (ms) | Load (ms) | RSS after load (MB) | Peak RSS (MB) | Intelligibility WER | Checked with |")
        out.append("|---|---|---|---|---|---|---|---|---|")
        for r in t["results"]:
            if "error" in r:
                out.append(f"| {r['voice']} | error: {r['error']} | | | | | | | |")
                continue
            out.append(f"| {r['voice']} | {r['sentences']} | {r['rtf_mean']} | {r['time_to_first_audio_ms_p50']} | {r['load_ms']} | {r['rss_after_load_mb']} | {r['run']['peak_rss_mb']} | {r['intelligibility_wer']*100:.1f} % | {r['intelligibility_wer_via']} |")
        out.append("")
    for e in load(str(d / "e2e-*.json")):
        out.append(f"### End to end ({e['stt']} + {e['tts']})\n")
        out.append(e["description"] + "\n")
        s, a = e["end_of_speech_to_submit_ms"], e["end_of_speech_to_first_audio_ms"]
        out.append(f"Language-model stand-in: first token after {e['llm_standin']['first_token_ms']} ms, then {e['llm_standin']['tokens_per_second_words']} words/s. Runs: {e['runs']}; turns in which the engine waited for the whole clip: {e['complete_turns']}; turns cut off early by a pause inside the sentence (excluded from the percentiles): {e['turns_cut_off_by_pause_inside_sentence']}.\n")
        out.append("| Interval (from the last sample of speech) | p50 (ms) | p95 (ms) |")
        out.append("|---|---|---|")
        out.append(f"| to submitted transcript | {s['p50']} | {s['p95']} |")
        out.append(f"| to first audio at the speaker | {a['p50']} | {a['p95']} |")
        out.append(f"\nPeak RSS during the runs: {e['resources']['peak_rss_mb']} MB; average cores busy: {e['resources']['avg_cores_busy']}.\n")
    out.append("""### How to read these numbers

* FLEURS is read speech of single sentences, standard German and US English. It says little about conversational speech, dialects (Austrian German included) or a real room. Subsets are 30 utterances per language here (`LIMIT`); the manifests hold 100.
* The VAD "babble" rows overlay other speech clips, so a flagged frame in the padding is partly correct behaviour, not a pure false positive. Noise is scaled relative to the clip's RMS, which makes the pink and white rows hard for the energy detector.
* In the end-to-end test most turns were **cut off by a pause inside the sentence**: the 600 ms base pause ended the utterance mid-sentence, the partial transcript was submitted and the rest of the clip was then treated as new speech. This is a finding about the endpoint settings for read speech, not a measurement of the full pipeline; only the turns marked complete are in the percentiles. The endpoint pause needs tuning (or better turn detection) before hands-free mode is usable.
* The language model in the end-to-end test is a stand-in; real first-token latency comes on top.""")
    print("\n".join(out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
