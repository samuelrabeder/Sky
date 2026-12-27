//! The files Sky can download.

use crate::{Asset, AssetFile, Credit};

/// Speech recognition for dictation: NVIDIA Parakeet TDT 0.6b v3 (int8, 25
/// languages) and the Silero voice activity detector.
///
/// The recognizer is fetched file by file from a fixed revision instead of as
/// the upstream archive. That is about 180 MB more to download, but needs no
/// unpacking code and no room for an archive next to the files.
pub const SPEECH_MODEL: Asset = Asset {
    id: "speech-parakeet-tdt-0.6b-v3-int8",
    files: &[
        AssetFile {
            path: "silero_vad.onnx",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
            sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
            size: 643_854,
        },
        AssetFile {
            path: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/tokens.txt",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/47ae16ffe8296c615b38407145d645adf5f9e8c0/tokens.txt",
            sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
            size: 93_939,
        },
        AssetFile {
            path: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/joiner.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/47ae16ffe8296c615b38407145d645adf5f9e8c0/joiner.int8.onnx",
            sha256: "cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98",
            size: 6_355_277,
        },
        AssetFile {
            path: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/decoder.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/47ae16ffe8296c615b38407145d645adf5f9e8c0/decoder.int8.onnx",
            sha256: "0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5",
            size: 11_845_274,
        },
        AssetFile {
            path: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/encoder.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/47ae16ffe8296c615b38407145d645adf5f9e8c0/encoder.int8.onnx",
            sha256: "269c3819b33395c9a85b68afa6378d76cb52ccb2f38cb9e657285c23e0a1ebe8",
            size: 653_312_901,
        },
    ],
    credits: &[
        Credit {
            name: "Parakeet TDT 0.6b v3",
            author: "NVIDIA; converted to ONNX (int8) by the sherpa-onnx project",
            licence: "CC BY 4.0",
            licence_url: "https://creativecommons.org/licenses/by/4.0/",
            source_url: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
        },
        Credit {
            name: "Silero VAD",
            author: "Silero Team",
            licence: "MIT",
            licence_url: "https://github.com/snakers4/silero-vad/blob/master/LICENSE",
            source_url: "https://github.com/snakers4/silero-vad",
        },
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::{Component, Path};

    #[test]
    fn every_file_is_pinned_and_stays_in_its_folder() {
        for asset in [SPEECH_MODEL] {
            assert!(!asset.credits.is_empty());
            let mut paths = HashSet::new();
            for f in asset.files {
                assert!(f.url.starts_with("https://"), "{}", f.url);
                assert!(f.size > 0);
                assert_eq!(f.sha256.len(), 64);
                assert!(f
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
                assert!(Path::new(f.path)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))));
                assert!(!f.path.contains('\\'));
                assert!(paths.insert(f.path), "{} twice", f.path);
                if f.url.contains("huggingface.co") {
                    let revision = f.url.split("/resolve/").nth(1).unwrap();
                    assert_eq!(revision.split('/').next().unwrap().len(), 40);
                }
            }
        }
    }
}
