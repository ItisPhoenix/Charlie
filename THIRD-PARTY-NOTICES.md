# Third-party notices

Charlie itself is MIT licensed (see `LICENSE`). It bundles no models or heavy assets. The following optional models can be downloaded from Settings → Voice (speech and voice models) or Settings → Downloads (listening and clicking models) after showing their license; every file is SHA-256 pinned and verified by the app, and each downloaded folder includes the upstream license/readme files.

| Download | License | Upstream | Approx. size |
|---|---|---|---|
| Speech-to-text: Fluid Speech Pro ONNX int8 (+ Clean graphs) | CC-BY-4.0 | https://huggingface.co/FluidVoice-Labs/fluid-speech-pro-onnx | ~765 MB |
| Speech-to-text: Parakeet TDT 0.6B v2 ONNX int8 (English) | CC-BY-4.0 | https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx (release `onnx-asr-v0.13`) | ~631 MB |
| Speech-to-text: Whisper Large v3 Turbo ONNX int8 (99 languages, via sherpa-onnx) | MIT | https://huggingface.co/csukuangfj/sherpa-onnx-whisper-turbo | ~989 MB |
| Text-to-speech: Supertonic 3 (10 voices) | OpenRAIL-M | https://huggingface.co/Supertone/supertonic-3 | ~383 MB |
| Text-to-speech: Supertonic 2 (10 voices) | OpenRAIL-M | https://huggingface.co/Supertone/supertonic-2 | ~255 MB |
| Text-to-speech: Kokoro 82M v1.0 quantized (11 voices) | Apache-2.0 | https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX | ~104 MB |
| English pronunciation dictionary used by Kokoro and Piper | BSD-3-Clause-Clear | https://huggingface.co/lookbe/open-phonemizer-onnx (OpenPhonemizer) | ~10.6 MB (shared, included in each entry) |
| Text-to-speech: Piper English Amy (medium) | See voice model card (mimic3-voices dataset license linked from the card) | https://huggingface.co/rhasspy/piper-voices/tree/main/en/en_US/amy/medium | ~70 MB |
| Voice activity detection: Silero VAD | MIT | https://huggingface.co/onnx-community/silero-vad | ~2 MB |
| Wake word "Hey Charlie" (Charlie V3, openWakeWord-style ONNX pipeline) | Custom local model, installed from your own source folder | Not downloaded from a public host (`CHARLIE_WAKE_SOURCE`) | ~3 MB |
| Quick-decision reranker (Laya ONNX) | Apache-2.0 | https://huggingface.co/onnx-community/laya-ONNX | ~811 MB |
| Icon detector (OmniParser-style) | AGPL-3.0 (fine-tuned from YOLOv8 per Microsoft's OmniParser v2 model card) | https://huggingface.co/onnx-community/OmniParser-icon_detect | ~12 MB |

The icon detector download is optional: everything keeps working without it using UI Automation + OCR only.

Runtime dependency for local ONNX models: **ONNX Runtime** (MIT), supplied by the user as `onnxruntime.dll`.

Bundled open-source components include Tauri 2, React, Three.js, Rust crates listed in `app/src-tauri/Cargo.lock`, and npm packages listed in `app/pnpm-lock.yaml`. Their licenses are available from their respective projects.
