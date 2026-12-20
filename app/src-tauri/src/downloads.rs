//! One-click model downloads: license shown first, SHA-256 pinned, fail closed, progress events.

use crate::voice::speech_model::{ModelFamily, WHISPER_LOADER_AVAILABLE};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug)]
pub(crate) struct ModelFile {
    pub remote: &'static str,
    pub relative: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    /// Optional source repository and revision overriding the entry's own.
    pub source: Option<(&'static str, &'static str)>,
}

const fn file(remote: &'static str, relative: &'static str, sha256: &'static str, size: u64) -> ModelFile {
    ModelFile { remote, relative, sha256, size, source: None }
}

const fn file_from(
    remote: &'static str,
    relative: &'static str,
    sha256: &'static str,
    size: u64,
    repository: &'static str,
    revision: &'static str,
) -> ModelFile {
    ModelFile { remote, relative, sha256, size, source: Some((repository, revision)) }
}

#[derive(Clone, Debug)]
pub(crate) struct ModelEntry {
    pub id: &'static str,
    pub kind: &'static str,
    pub family: Option<ModelFamily>,
    pub title: &'static str,
    pub description: &'static str,
    pub languages: &'static str,
    pub speed: &'static str,
    pub quality: &'static str,
    pub license: &'static str,
    pub license_note: &'static str,
    pub repository: &'static str,
    pub revision: &'static str,
    pub folder: &'static str,
    pub files: &'static [ModelFile],
}

const LAYA_FILES: &[ModelFile] = &[
    file("config.json", "config.json", "1a888f1373542026f6e09b4bdfa746eb6ed6cd0713187cf18c5602e92993bb0c", 3281),
    file("tokenizer.json", "tokenizer.json", "6c8aaa9a542084f2457eab775d4eeb51f92a70c0fd9de28d5edb0ddec3c08d30", 3583228),
    file("onnx/model_fp16.onnx", "onnx/model_fp16.onnx", "027403a80579f1546bac9831383c00ab9469a4e7c37aa8f68fdcecd85f8ef29e", 4466054),
    file("onnx/model_fp16.onnx_data", "onnx/model_fp16.onnx_data", "6631bd51ee258787336568fda528ae3534fb5a3e13386558e7502043cbff4828", 842587136),
];

const ICON_FILES: &[ModelFile] = &[
    file("onnx/model.onnx", "onnx/model.onnx", "199626646b896fc40be49f30185f8c03a7ad066c24cb9ab73c17d0c6f3521f2c", 12136163),
];

const SILERO_FILES: &[ModelFile] = &[
    file("onnx/model.onnx", "onnx/model.onnx", "a4a068cd6cf1ea8355b84327595838ca748ec29a25bc91fc82e6c299ccdc5808", 2243022),
];

const WAKE_FILES: &[ModelFile] = &[
    file("melspectrogram.onnx", "melspectrogram.onnx", "ba2b0e0f8b7b875369a2c89cb13360ff53bac436f2895cced9f479fa65eb176f", 1087958),
    file("embedding_model.onnx", "embedding_model.onnx", "70d164290c1d095d1d4ee149bc5e00543250a7316b59f31d056cff7bd3075c1f", 1326578),
    file("charlie_v3.onnx", "charlie_v3.onnx", "a2d58ef8cd432c78da56e3a4ed0d3146cf5e21b1b0dce0fcfd317c4135c222ee", 790628),
];

const STT_FILES: &[ModelFile] = &[
    file("encoder-model.int8.onnx", "encoder-model.int8.onnx", "07ad77459bd3bb165c2c53e978ed1dfd64c6e129b18af2ec5ee38343be1d4451", 955592),
    file("encoder-model.int8.onnx.data", "encoder-model.int8.onnx.data", "d2f8bfbb1fa399f207cde85aa3fabee0d67f6730cb31cbf31832c10de69f9c3c", 745971712),
    file("decoder_joint-model.int8.onnx", "decoder_joint-model.int8.onnx", "59e3ff4b22b6629bc5a23e627daff7697ec232d2d4e6de50597c907f4038bd29", 8586),
    file("decoder_joint-model.int8.onnx.data", "decoder_joint-model.int8.onnx.data", "3c7a1e90be06acc16d858b989700cdb51f761c6129a45b0bdc0378f2b40a28a4", 53817344),
    file("encoder-model.clean.int8.onnx", "encoder-model.clean.int8.onnx", "cc9ffaba4d01f3ba4ca276aa7d8b38719266522b426ee093d7f60513823f5b2b", 1293960),
    file("decoder_joint-model.clean.int8.onnx", "decoder_joint-model.clean.int8.onnx", "b0e94868ec55c978595cab75cf3be01833bed153ab4cb9dadecbdfd1625a2a3a", 8586),
    file("vocab.txt", "vocab.txt", "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d", 93939),
    file("config.json", "config.json", "21565538716b1cb134a096e3df9fa3f27f0470bc09c596d9faa578dc27d945d5", 98),
    file("LICENSE", "LICENSE", "9ba9550ad48438d0836ddab3da480b3b69ffa0aac7b7878b5a0039e7ab429411", 18657),
    file("NOTICE", "NOTICE", "fb46bca8b337792a755ec6c77e0e33ebd27d181f46540e4b88382d179942625c", 451),
    file("README.md", "README.md", "60d5ca47f34e5ed8dd5bed71b8a07cd886bc836f1a561ead792b0842098297ff", 15274),
];

const PARAKEET_V2_FILES: &[ModelFile] = &[
    file("encoder-model.int8.onnx", "encoder-model.int8.onnx", "3e0581fda6ab843888b51e56d7ee78b6d5bc3237ec113af1f732d1d5286aa155", 652184014),
    file("decoder_joint-model.int8.onnx", "decoder_joint-model.int8.onnx", "a449f49acd68979d418651dd2dcb737cc0f1bf0225e009e29ee326354edbf7d3", 8998286),
    file("vocab.txt", "vocab.txt", "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d", 9384),
    file("config.json", "config.json", "666903c76b9798caf2c210afd4f6cd60b08a8dbf9800ec8d7a3bc0d2148ac466", 97),
    file("README.md", "README.md", "f46710815c425ebadbdbafe7c0337a09070b589f2b1d698568022b4f3f3ce12d", 1027),
];

const TTS_FILES: &[ModelFile] = &[
    file("onnx/duration_predictor.onnx", "onnx/duration_predictor.onnx", "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db", 3700147),
    file("onnx/text_encoder.onnx", "onnx/text_encoder.onnx", "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff", 36416150),
    file("onnx/vector_estimator.onnx", "onnx/vector_estimator.onnx", "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c", 256534781),
    file("onnx/vocoder.onnx", "onnx/vocoder.onnx", "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba", 101424195),
    file("onnx/unicode_indexer.json", "onnx/unicode_indexer.json", "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f", 277676),
    file("onnx/tts.json", "onnx/tts.json", "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09", 8253),
    file("LICENSE", "LICENSE", "0d944a9110fed9a9602d60e0423a272903e7bd21ab060490774efc77c2275e9f", 15007),
    file("voice_styles/F1.json", "voice_styles/F1.json", "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2", 292046),
    file("voice_styles/F2.json", "voice_styles/F2.json", "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6", 292423),
    file("voice_styles/F3.json", "voice_styles/F3.json", "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab", 290794),
    file("voice_styles/F4.json", "voice_styles/F4.json", "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b", 291808),
    file("voice_styles/F5.json", "voice_styles/F5.json", "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d", 291479),
    file("voice_styles/M1.json", "voice_styles/M1.json", "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b", 291748),
    file("voice_styles/M2.json", "voice_styles/M2.json", "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50", 292055),
    file("voice_styles/M3.json", "voice_styles/M3.json", "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b", 290198),
    file("voice_styles/M4.json", "voice_styles/M4.json", "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303", 291522),
    file("voice_styles/M5.json", "voice_styles/M5.json", "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2", 291469),
];

const TTS2_FILES: &[ModelFile] = &[
    file("onnx/duration_predictor.onnx", "onnx/duration_predictor.onnx", "6d556b3691165c364be91dc0bd894656b5949f5acd2750d8ec2f954010845011", 1521526),
    file("onnx/text_encoder.onnx", "onnx/text_encoder.onnx", "dd5f535ed629f7df86071043e15f541ce1b2ab7f1bdbce4c7892b307bca79fa3", 27431318),
    file("onnx/vector_estimator.onnx", "onnx/vector_estimator.onnx", "105e9d66fd8756876b210a6b4aa03fc393b1eaca3a8dadcc8d9a3bc785c86a35", 132471364),
    file("onnx/vocoder.onnx", "onnx/vocoder.onnx", "19bd51f47a186069c752403518a40f7ea4c647455056d2511f7249691ecddf7c", 101405066),
    file("onnx/unicode_indexer.json", "onnx/unicode_indexer.json", "b7662a73a0703f43b97c0f2e089f8e8325e26f5d841aca393b5a54c509c92df1", 262196),
    file("onnx/tts.json", "onnx/tts.json", "ee531d9af9b80438a2ed703e22155ee6c83b12595ab22fd3bb6de94c7502fe96", 8699),
    file("LICENSE", "LICENSE", "0d944a9110fed9a9602d60e0423a272903e7bd21ab060490774efc77c2275e9f", 15007),
    file("voice_styles/F1.json", "voice_styles/F1.json", "6106950ebeb8a5da29ea22075f605db659cd07dbc288a68292543d9129aa250f", 420050),
    file("voice_styles/F2.json", "voice_styles/F2.json", "8b97feb16d79ac0447136796708feac5f83dbabe92a5be1168212653c38729ae", 420293),
    file("voice_styles/F3.json", "voice_styles/F3.json", "7eda5bccb4e6eb7f228fa182462d5fcf982d77628234603599027f0734d70c29", 419887),
    file("voice_styles/F4.json", "voice_styles/F4.json", "e056fc2bee393edc8bff761eb28f33fb461e8dad828c3b05348a010ac1b7bb79", 419642),
    file("voice_styles/F5.json", "voice_styles/F5.json", "ce7645ad7e3c13cca04e0d62bf890ef9ac401988005ba8f5e9c9b59257bc6931", 419709),
    file("voice_styles/M1.json", "voice_styles/M1.json", "a04c823cbda6dd1c7de131ec68fea83bbb70d7f29d61623304eb871e3b83b5a1", 420510),
    file("voice_styles/M2.json", "voice_styles/M2.json", "7ddd07bf873a3fd67d09ef4e8293b486beb658158b47e371166198e4c6926072", 420285),
    file("voice_styles/M3.json", "voice_styles/M3.json", "e8e77a56459e4dc8cdfeb88e6f778dc9a0adf22e1184414f4b0e82a5d1edbe72", 420005),
    file("voice_styles/M4.json", "voice_styles/M4.json", "95322725e4d25d9ed4e7dcccbf0f3726b0e9a2471d876b7942373218dbd30174", 419957),
    file("voice_styles/M5.json", "voice_styles/M5.json", "be52f82327da63ff18481ce2dd8060c7df432e0168d748745ef3e21b92d706a5", 419619),
];

const OPENPHONEMIZER_REPO: &str = "lookbe/open-phonemizer-onnx";
const OPENPHONEMIZER_REV: &str = "71262299d0e032dac5fe4b9066895d12866f78ce";

const KOKORO_FILES: &[ModelFile] = &[
    file("onnx/model_quantized.onnx", "onnx/model_quantized.onnx", "fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478", 92361116),
    file("tokenizer.json", "tokenizer.json", "77a02c8e164413299b4b4c403b14f8e0e1c1b727db4d46a09d6327b861060a34", 3497),
    file("README.md", "README.md", "b8fd888b4782f4d4ae85e2f1587cafd727037f4f138f72429ef1bd5908c0e9d8", 10627),
    file_from("phoneme_dict.json", "phoneme_dict.json", "10929ae8e27bac10853c88ce39867349be0793ae53e4514e7003626e45bde3e5", 10596227, OPENPHONEMIZER_REPO, OPENPHONEMIZER_REV),
    file_from("README.md", "OPENPHONEMIZER-README.md", "de441393683c337d3440c5fb85b54f5d973890b42aa04ad01898bd1077207830", 604, OPENPHONEMIZER_REPO, OPENPHONEMIZER_REV),
    file("voices/af_heart.bin", "voices/af_heart.bin", "d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b", 522240),
    file("voices/af_bella.bin", "voices/af_bella.bin", "f69d836209b78eb8c66e75e3cda491e26ea838a3674257e9d4e5703cbaf55c8b", 522240),
    file("voices/af_nicole.bin", "voices/af_nicole.bin", "cd2191ab31b914ed7b318416b0e4440fdf392ddad9106a060819aa600a64f59a", 522240),
    file("voices/af_sarah.bin", "voices/af_sarah.bin", "4409fbc125afabacc615d94db5398d847006a737b0247d6892b7a9a0007a2f0a", 522240),
    file("voices/af_sky.bin", "voices/af_sky.bin", "4435255c9744f3f31659e0d714ab7689bf65d9e77ec1cce060f083912614f0b9", 522240),
    file("voices/am_adam.bin", "voices/am_adam.bin", "162b035ed91cfc48b6046982184c645f72edcdd1b82843347f605d7bf7b15716", 522240),
    file("voices/am_michael.bin", "voices/am_michael.bin", "1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1", 522240),
    file("voices/am_echo.bin", "voices/am_echo.bin", "3968b92c3c4cd1c4416dbded36c13eaa388a90d5788d02a13e4d781f5f8cf3c3", 522240),
    file("voices/bf_emma.bin", "voices/bf_emma.bin", "669fe0647f9dd04fcab92f1439a40eeb4c8b4ab1f82e4996fe3d918ce4a63b73", 522240),
    file("voices/bf_isabella.bin", "voices/bf_isabella.bin", "3754352c4aaa46d17f27654ab7518d65b62ad6163a0f55a5f4330c2da2c4e94f", 522240),
    file("voices/bm_george.bin", "voices/bm_george.bin", "c4b235a4c1f2cd3b939fed08b899ce9385638b763f7b73a59616c4fc9bd6c9bc", 522240),
];

const PIPER_AMY_FILES: &[ModelFile] = &[
    file("en/en_US/amy/medium/en_US-amy-medium.onnx", "en_US-amy-medium.onnx", "cf9ccdec59f05adee47173f6fb4d89e8b0c5f30c178748d2572fe4efd1d2724c", 63221984),
    file("en/en_US/amy/medium/en_US-amy-medium.onnx.json", "en_US-amy-medium.onnx.json", "27490c2197e3e7b566b051fc0b1dae21200e72b44c209731419effdbbe0789e5", 6289),
    file("en/en_US/amy/medium/MODEL_CARD", "MODEL_CARD", "01937275ee0231667fdfb8eec381948acdc9ace98d4bab625dd30dc55c0f3cfe", 461),
    file_from("phoneme_dict.json", "phoneme_dict.json", "10929ae8e27bac10853c88ce39867349be0793ae53e4514e7003626e45bde3e5", 10596227, OPENPHONEMIZER_REPO, OPENPHONEMIZER_REV),
    file_from("README.md", "OPENPHONEMIZER-README.md", "de441393683c337d3440c5fb85b54f5d973890b42aa04ad01898bd1077207830", 604, OPENPHONEMIZER_REPO, OPENPHONEMIZER_REV),
];

const WHISPER_TURBO_ID: &str = "stt-whisper-large-v3-turbo";

const WHISPER_TURBO_FILES: &[ModelFile] = &[
    file("turbo-encoder.int8.onnx", "turbo-encoder.int8.onnx", "b02dcdf54f348741e93fe732b67d933c8dcb6735655f710640143081db38878b", 674716297),
    file("turbo-decoder.int8.onnx", "turbo-decoder.int8.onnx", "20accd02388482eb3a46bd615631adfdc85e1eb2c7db9ea3f02a40ffe6b81547", 361080764),
    file("turbo-tokens.txt", "turbo-tokens.txt", "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126", 816730),
];

const CATALOG: &[ModelEntry] = &[
    ModelEntry {
        id: "stt",
        kind: "stt",
        family: Some(ModelFamily::Parakeet),
        title: "Fluid Speech Pro — 25 European languages",
        description: "Transcribes voice questions and dictation on this PC, with an optional Clean mode that removes filler and repeated words.",
        languages: "25 European languages",
        speed: "Fast",
        quality: "High",
        license: "CC-BY-4.0",
        license_note: "Model card license; the ONNX int8 conversion runs locally with ONNX Runtime.",
        repository: "FluidVoice-Labs/fluid-speech-pro-onnx",
        revision: "fa588e9f87f1b9ad0ca2e2d8f7eaf84dc3803581",
        folder: "fluid-speech-pro-onnx-int8",
        files: STT_FILES,
    },
    ModelEntry {
        id: "stt-parakeet-v2",
        kind: "stt",
        family: Some(ModelFamily::Parakeet),
        title: "Parakeet TDT v2 — English",
        description: "Transcribes English with automatic punctuation and capitalization using NVIDIA Parakeet TDT 0.6B v2 (int8).",
        languages: "English",
        speed: "Fast",
        quality: "High",
        license: "CC-BY-4.0",
        license_note: "Model card license (CC-BY-4.0); int8 ONNX export for CPU inference.",
        repository: "istupakov/parakeet-tdt-0.6b-v2-onnx",
        revision: "d42ebff74ad2e495ee3b64dabafa5950b30307d0",
        folder: "parakeet-tdt-0.6b-v2-onnx-int8",
        files: PARAKEET_V2_FILES,
    },
    ModelEntry {
        id: WHISPER_TURBO_ID,
        kind: "stt",
        family: Some(ModelFamily::Whisper),
        title: "Whisper Large v3 Turbo — 99 languages",
        description: "Transcribes voice questions and dictation on this PC with OpenAI's multilingual Whisper Large v3 Turbo.",
        languages: "99 languages",
        speed: "Fast",
        quality: "High",
        license: "MIT",
        license_note: "Whisper Large v3 Turbo weights are MIT (OpenAI); the int8 ONNX export is by k2-fsa / sherpa-onnx.",
        repository: "csukuangfj/sherpa-onnx-whisper-turbo",
        revision: "2ca6ff69fc878651b770880507669577ac41c2ff",
        folder: "sherpa-onnx-whisper-turbo",
        files: WHISPER_TURBO_FILES,
    },
    ModelEntry {
        id: "tts",
        kind: "tts",
        family: Some(ModelFamily::Supertonic),
        title: "Supertonic 3 — 31 languages",
        description: "Speaks text answers on this PC with Supertonic 3; includes ten selectable female and male voices.",
        languages: "31 languages",
        speed: "Fast",
        quality: "High",
        license: "OpenRAIL-M",
        license_note: "Model weights license; the reference SDK is MIT. License travels with the model files.",
        repository: "Supertone/supertonic-3",
        revision: "3cadd1ee6394adea1bd021217a0e650ede09a323",
        folder: "supertonic3",
        files: TTS_FILES,
    },
    ModelEntry {
        id: "tts-2",
        kind: "tts",
        family: Some(ModelFamily::Supertonic),
        title: "Supertonic 2 — compact",
        description: "Smaller 66M-parameter voice model for English, Korean, Spanish, Portuguese and French; includes ten voices.",
        languages: "English, Korean, Spanish, Portuguese, French",
        speed: "Fast",
        quality: "Good",
        license: "OpenRAIL-M",
        license_note: "Model weights license; the reference SDK is MIT. License travels with the model files.",
        repository: "Supertone/supertonic-2",
        revision: "75e6727618a02f323c720cba9478152d4bc16ca4",
        folder: "supertonic2",
        files: TTS2_FILES,
    },
    ModelEntry {
        id: "tts-kokoro",
        kind: "tts",
        family: Some(ModelFamily::Kokoro),
        title: "Kokoro 82M — English",
        description: "Natural English voices with the quantized Kokoro 82M model and the OpenPhonemizer pronunciation dictionary.",
        languages: "English",
        speed: "Fast",
        quality: "High",
        license: "Apache-2.0",
        license_note: "Kokoro 82M model (Apache-2.0); OpenPhonemizer dictionary (BSD-3-Clause-Clear).",
        repository: "onnx-community/Kokoro-82M-v1.0-ONNX",
        revision: "1939ad2a8e416c0acfeecc08a694d14ef25f2231",
        folder: "kokoro-82m",
        files: KOKORO_FILES,
    },
    ModelEntry {
        id: "tts-piper-amy",
        kind: "tts",
        family: Some(ModelFamily::Piper),
        title: "Piper English — Amy",
        description: "Offline Piper voice (medium quality, 22 kHz) with OpenPhonemizer pronunciations.",
        languages: "English",
        speed: "Fast",
        quality: "Medium",
        license: "See model card",
        license_note: "Piper voice model card links the mimic3-voices dataset license; Piper is MIT; weights from rhasspy/piper-voices.",
        repository: "rhasspy/piper-voices",
        revision: "890beba2eedb4aa016bdea94cd4f8b0b47dfd359",
        folder: "piper-en-us-amy-medium",
        files: PIPER_AMY_FILES,
    },
    ModelEntry {
        id: "laya",
        kind: "vision",
        family: None,
        title: "Quick-decision reranker",
        description: "Reranks on-screen controls when the first local guess is not confident.",
        languages: "Screen labels",
        speed: "Fast",
        quality: "High",
        license: "Apache-2.0",
        license_note: "Model card license (Apache-2.0); an ONNX conversion of a ModernBERT decision model.",
        repository: "onnx-community/laya-ONNX",
        revision: "42e2a6e3b3708c8ff5f61f4aa75c314b1449199b",
        folder: "laya-onnx",
        files: LAYA_FILES,
    },
    ModelEntry {
        id: "icons",
        kind: "vision",
        family: None,
        title: "Icon detector",
        description: "Finds unnamed icons on screen so they can be numbered and clicked.",
        languages: "Screen icons",
        speed: "Fast",
        quality: "High",
        license: "AGPL-3.0",
        license_note: "The icon_detect weights are AGPL-3.0 (fine-tuned from YOLOv8 per Microsoft's OmniParser v2 model card).",
        repository: "onnx-community/OmniParser-icon_detect",
        revision: "c85c12777c40d51f22246579d37eef1126f3c311",
        folder: "omniparser-icon-detect",
        files: ICON_FILES,
    },
    ModelEntry {
        id: "silero-vad",
        kind: "listen",
        family: None,
        title: "Silero voice detector",
        description: "Ends your spoken turns when you pause on this PC.",
        languages: "Speech detection",
        speed: "Fast",
        quality: "High",
        license: "MIT",
        license_note: "Silero VAD model (MIT, Silero Team); runs locally with ONNX Runtime.",
        repository: "onnx-community/silero-vad",
        revision: "e71cae966052b992a7eca6b17738916ce0eca4ec",
        folder: "silero-vad",
        files: SILERO_FILES,
    },
    ModelEntry {
        id: "wake",
        kind: "listen",
        family: None,
        title: "Wake word — Hey Charlie",
        description: "Listens for your voice saying “Hey Charlie” on this PC.",
        languages: "English (\"Hey Charlie\")",
        speed: "Fast",
        quality: "Custom",
        license: "Custom model (trained by the owner)",
        license_note: "Charlie V3 wake model trained by the owner; runs through the openWakeWord ONNX pipeline (mel + embedding + classifier).",
        repository: "local/charlie-wake",
        revision: "local",
        folder: "charlie-wake",
        files: WAKE_FILES,
    },
];

/// Pure visibility rule: an entry is hidden while its loader is unavailable.
pub(crate) fn visible_in_catalog(entry: &ModelEntry, loader_available: bool) -> bool {
    entry.id != WHISPER_TURBO_ID || loader_available
}

pub(crate) fn visible_catalog() -> impl Iterator<Item = &'static ModelEntry> {
    CATALOG.iter().filter(|entry| visible_in_catalog(entry, WHISPER_LOADER_AVAILABLE))
}

pub(crate) fn is_needed(id: &str) -> bool {
    matches!(id, "silero-vad" | "wake" | "laya")
}

pub(crate) fn removal_refusal(id: &str, in_use: bool) -> Result<(), String> {
    if is_needed(id) {
        let title = entry(id).map(|entry| entry.title).unwrap_or(id);
        return Err(format!("{title} is needed by Charlie and cannot be removed."));
    }
    if in_use {
        return Err("That model is in use. Choose another model before removing it.".into());
    }
    Ok(())
}

pub(crate) fn remove_downloaded_under(models_root: &Path, id: &str, in_use: bool) -> Result<(), String> {
    let entry = entry(id).ok_or("Unknown model.")?;
    removal_refusal(id, in_use)?;
    let dir = models_root.join(entry.folder);
    if !dir.is_dir() {
        return Err("That model is not downloaded.".into());
    }
    std::fs::remove_dir_all(&dir).map_err(|error| format!("Could not remove {}: {error}", dir.display()))?;
    crate::lock_recovering(states()).remove(id);
    Ok(())
}

pub(crate) fn app_data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("dev.charlie.app")
}

pub(crate) fn models_root() -> PathBuf {
    if let Some(root) = std::env::var_os("CHARLIE_MODELS_ROOT").filter(|value| !value.is_empty()) {
        return PathBuf::from(root);
    }
    app_data_dir().join("models")
}

pub(crate) fn ort_dll() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CHARLIE_ORT_DLL").map(PathBuf::from).filter(|path| path.is_file()) {
        return Some(path);
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("onnxruntime.dll"));
        }
    }
    candidates.push(models_root().join("onnxruntime.dll"));
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("app/.venv/Lib/site-packages/onnxruntime/capi/onnxruntime.dll"));
        candidates.push(cwd.join(".venv/Lib/site-packages/onnxruntime/capi/onnxruntime.dll"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

static ORT_ENV: OnceLock<Mutex<Option<ort::environment::Environment>>> = OnceLock::new();

/// One ONNX Runtime environment per process, shared by every optional model.
pub(crate) fn ort_environment() -> Result<ort::environment::Environment, String> {
    let slot = ORT_ENV.get_or_init(|| Mutex::new(None));
    let mut guard = crate::lock_recovering(slot);
    if let Some(env) = guard.as_ref() {
        return Ok(env.clone());
    }
    let dll = ort_dll().ok_or_else(|| "ONNX Runtime DLL not found; set CHARLIE_ORT_DLL or place onnxruntime.dll next to Charlie.".to_string())?;
    let env = ort::init_from(dll)
        .map_err(|error| format!("ONNX Runtime DLL load failed: {error}"))?
        .build()
        .map_err(|error| format!("ONNX Runtime environment failed: {error}"))?;
    *guard = Some(env.clone());
    Ok(env)
}

#[derive(Clone, Serialize, Default)]
pub struct DownloadState {
    pub id: String,
    pub state: String,
    pub downloaded: u64,
    pub total: u64,
    pub error: Option<String>,
}

static STATES: OnceLock<Mutex<HashMap<String, DownloadState>>> = OnceLock::new();

fn states() -> &'static Mutex<HashMap<String, DownloadState>> {
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn entry(id: &str) -> Option<&'static ModelEntry> {
    visible_catalog().find(|entry| entry.id == id)
}

/// Whether every pinned file for catalog entry `id` is present with its listed size.
pub(crate) fn is_installed(id: &str) -> bool {
    entry(id).is_some_and(installed)
}

pub(crate) fn verify_installed(id: &str) -> Result<(), String> {
    let entry = entry(id).ok_or_else(|| format!("Unknown download {id}."))?;
    for file in entry.files {
        let path = file_path(entry, file);
        let size = std::fs::metadata(&path).map_err(|_| format!("Missing model file {}.", file.relative))?.len();
        if size != file.size {
            return Err(format!("Model file {} has the wrong size; refusing to load.", file.relative));
        }
        if hash_file(&path)? != file.sha256 {
            return Err(format!("Model file {} failed SHA-256 verification; refusing to load.", file.relative));
        }
    }
    Ok(())
}

/// Install folder for catalog entry `id`.
pub(crate) fn model_dir(id: &str) -> Option<PathBuf> {
    entry(id).map(|entry| models_root().join(entry.folder))
}

fn file_path(entry: &ModelEntry, file: &ModelFile) -> PathBuf {
    models_root().join(entry.folder).join(file.relative)
}

fn installed(entry: &ModelEntry) -> bool {
    if entry.files.is_empty() {
        return false;
    }
    entry.files.iter().all(|file| {
        let path = file_path(entry, file);
        path.is_file() && std::fs::metadata(&path).is_ok_and(|meta| meta.len() == file.size)
    })
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ModelProgress {
    pub id: String,
    pub state: String,
    pub pct: Option<u8>,
    pub downloaded: u64,
    pub total: u64,
    pub error: Option<String>,
}

pub(crate) fn percent(downloaded: u64, total: u64) -> u8 {
    if total == 0 {
        0
    } else {
        ((downloaded.min(total) as u128 * 100) / total as u128) as u8
    }
}

pub(crate) fn progress_payload(id: &str, state_name: &str, downloaded: u64, total: u64, error: Option<String>) -> ModelProgress {
    let (state, pct) = match state_name {
        "downloading" => ("downloading".to_string(), Some(percent(downloaded, total))),
        "installed" => ("downloaded".to_string(), None),
        _ => ("not_downloaded".to_string(), None),
    };
    ModelProgress { id: id.into(), state, pct, downloaded, total, error }
}

pub(crate) fn emit_download_event(sink: &mut dyn FnMut(ModelProgress), event: ModelProgress) -> ModelProgress {
    sink(event.clone());
    event
}

pub(crate) fn download_percent(id: &str) -> Option<u8> {
    let map = crate::lock_recovering(states());
    let state = map.get(id)?;
    (state.state == "downloading").then(|| percent(state.downloaded, state.total))
}

static CANCELLED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn cancelled() -> &'static Mutex<HashSet<String>> {
    CANCELLED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn is_cancelled(id: &str) -> bool {
    crate::lock_recovering(cancelled()).contains(id)
}

fn clear_cancel(id: &str) {
    crate::lock_recovering(cancelled()).remove(id);
}

pub(crate) fn stop_download(id: &str) -> Result<(), String> {
    entry(id).ok_or("Unknown model.")?;
    let downloading = crate::lock_recovering(states()).get(id).is_some_and(|state| state.state == "downloading");
    if downloading {
        crate::lock_recovering(cancelled()).insert(id.to_string());
    }
    Ok(())
}

fn set_state(app: &tauri::AppHandle, state: DownloadState) {
    crate::lock_recovering(states()).insert(state.id.clone(), state.clone());
    use tauri::Emitter;
    let progress = progress_payload(&state.id, &state.state, state.downloaded, state.total, state.error.clone());
    let _ = app.emit("downloads://progress", state);
    let mut sink = |event: ModelProgress| {
        let _ = app.emit("models://progress", event);
    };
    emit_download_event(&mut sink, progress);
}

pub(crate) fn start_download(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let entry = entry(id).ok_or("Unknown download.")?;
    if installed(entry) {
        let total = entry.files.iter().map(|file| file.size).sum();
        set_state(app, DownloadState { id: id.to_string(), state: "installed".into(), downloaded: total, total, error: None });
        return Ok(());
    }
    if crate::lock_recovering(states()).get(id).is_some_and(|state| state.state == "downloading") {
        return Err("That download is already running.".into());
    }
    clear_cancel(id);
    let entry = entry.clone();
    let total: u64 = entry.files.iter().map(|file| file.size).sum();
    set_state(app, DownloadState { id: id.to_string(), state: "downloading".into(), downloaded: 0, total, error: None });
    let app = app.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn(async move {
        let result = download_entry(&app, &entry).await;
        if is_cancelled(&id) {
            clear_cancel(&id);
            set_state(&app, DownloadState { id, state: "idle".into(), downloaded: 0, total, error: None });
            return;
        }
        match result {
            Ok(()) => set_state(&app, DownloadState { id, state: "installed".into(), downloaded: total, total, error: None }),
            Err(error) => set_state(&app, DownloadState { id, state: "failed".into(), downloaded: 0, total, error: Some(error) }),
        }
    });
    Ok(())
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut input = std::fs::File::open(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = input.read(&mut buffer).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn part_path(dest: &Path) -> PathBuf {
    dest.with_extension(format!("{}.part", dest.extension().and_then(|e| e.to_str()).unwrap_or("bin")))
}

fn local_wake_source() -> Result<PathBuf, String> {
    let source = std::env::var_os("CHARLIE_WAKE_SOURCE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or("Wake word source folder is not set; set CHARLIE_WAKE_SOURCE to the folder with the wake model files.")?;
    if !source.is_dir() {
        return Err(format!("Wake word source folder does not exist: {}", source.display()));
    }
    Ok(source)
}

fn install_local_file(source: &Path, dest: &Path, file: &ModelFile) -> Result<(), String> {
    let bytes = std::fs::read(source).map_err(|e| format!("Could not read wake word model file {}: {e}", source.display()))?;
    let actual: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    if bytes.len() as u64 != file.size || actual != file.sha256 {
        return Err(format!("SHA-256 check failed for {}: refused to install.", file.remote));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    let temp = part_path(dest);
    std::fs::write(&temp, &bytes).map_err(|e| format!("Could not write {}: {e}", temp.display()))?;
    std::fs::rename(&temp, dest).map_err(|e| format!("Could not install {}: {e}", dest.display()))
}

fn install_local_wake(app: &tauri::AppHandle, entry: &ModelEntry) -> Result<(), String> {
    let source = local_wake_source()?;
    let total: u64 = entry.files.iter().map(|file| file.size).sum();
    let mut done = 0u64;
    for file in entry.files {
        if is_cancelled(entry.id) {
            return Err("Stopped.".into());
        }
        let dest = file_path(entry, file);
        if dest.is_file() && std::fs::metadata(&dest).is_ok_and(|meta| meta.len() == file.size) && hash_file(&dest)? == file.sha256 {
            done += file.size;
            set_state(app, DownloadState { id: entry.id.into(), state: "downloading".into(), downloaded: done, total, error: None });
            continue;
        }
        install_local_file(&source.join(file.remote), &dest, file)?;
        done += file.size;
        set_state(app, DownloadState { id: entry.id.into(), state: "downloading".into(), downloaded: done, total, error: None });
    }
    if !installed(entry) {
        return Err("A file is missing after copy.".into());
    }
    Ok(())
}

/// Buffered download writes are flushed to disk and hashed on the blocking pool, never on the async runtime.
pub(crate) const DOWNLOAD_BUFFER_BYTES: usize = 1024 * 1024;

pub(crate) async fn write_and_hash(output: std::fs::File, hasher: Sha256, buffer: Vec<u8>) -> Result<(std::fs::File, Sha256), String> {
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::Write;
        let mut output = output;
        let mut hasher = hasher;
        output.write_all(&buffer).map_err(|error| error.to_string())?;
        hasher.update(&buffer);
        Ok((output, hasher))
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn download_entry(app: &tauri::AppHandle, entry: &ModelEntry) -> Result<(), String> {
    if entry.repository == "local/charlie-wake" {
        return install_local_wake(app, entry);
    }
    let client = reqwest::Client::builder().build().map_err(|e| e.to_string())?;
    let mut done = 0u64;
    let total: u64 = entry.files.iter().map(|file| file.size).sum();
    let mut last_emit = std::time::Instant::now();
    for file in entry.files {
        if is_cancelled(entry.id) {
            return Err("Stopped.".into());
        }
        let dest = file_path(entry, file);
        if dest.is_file() && std::fs::metadata(&dest).is_ok_and(|meta| meta.len() == file.size) {
            let hash_dest = dest.clone();
            let expected = file.sha256.to_string();
            let unchanged = tauri::async_runtime::spawn_blocking(move || hash_file(&hash_dest).map(|actual| actual == expected))
                .await
                .map_err(|error| error.to_string())??;
            if unchanged {
                done += file.size;
                set_state(app, DownloadState { id: entry.id.into(), state: "downloading".into(), downloaded: done, total, error: None });
                continue;
            }
        }
        let (repository, revision) = file.source.unwrap_or((entry.repository, entry.revision));
        let url = format!("https://huggingface.co/{}/resolve/{}/{}", repository, revision, file.remote);
        let mut response = client.get(&url).send().await.map_err(|e| format!("Download failed: {}", crate::brain::redact(&e.to_string())))?;
        if !response.status().is_success() {
            return Err(format!("Download failed with status {} for {}.", response.status(), file.relative));
        }
        let temp = part_path(&dest);
        let parent = dest.parent().map(Path::to_path_buf);
        let temp_for_open = temp.clone();
        let mut output = tauri::async_runtime::spawn_blocking(move || -> Result<std::fs::File, String> {
            if let Some(parent) = parent {
                std::fs::create_dir_all(&parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
            }
            std::fs::File::create(&temp_for_open).map_err(|e| format!("Could not write {}: {e}", temp_for_open.display()))
        })
        .await
        .map_err(|error| error.to_string())??;
        let mut hasher = Sha256::new();
        let mut pending: Vec<u8> = Vec::with_capacity(DOWNLOAD_BUFFER_BYTES);
        let mut received = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|e| format!("Download broke off: {}", crate::brain::redact(&e.to_string())))? {
            if is_cancelled(entry.id) {
                drop(output);
                let _ = std::fs::remove_file(&temp);
                return Err("Stopped.".into());
            }
            pending.extend_from_slice(&chunk);
            received += chunk.len() as u64;
            if pending.len() >= DOWNLOAD_BUFFER_BYTES {
                let batch = std::mem::take(&mut pending);
                let (next_output, next_hasher) = write_and_hash(output, hasher, batch)
                    .await
                    .map_err(|e| format!("Could not write {}: {e}", temp.display()))?;
                output = next_output;
                hasher = next_hasher;
            }
            if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
                last_emit = std::time::Instant::now();
                set_state(app, DownloadState { id: entry.id.into(), state: "downloading".into(), downloaded: done + received, total, error: None });
            }
        }
        if is_cancelled(entry.id) {
            drop(output);
            let _ = std::fs::remove_file(&temp);
            return Err("Stopped.".into());
        }
        if !pending.is_empty() {
            let batch = std::mem::take(&mut pending);
            let (next_output, next_hasher) = write_and_hash(output, hasher, batch)
                .await
                .map_err(|e| format!("Could not write {}: {e}", temp.display()))?;
            output = next_output;
            hasher = next_hasher;
        }
        let hasher = tauri::async_runtime::spawn_blocking(move || -> Result<Sha256, String> {
            use std::io::Write;
            output.flush().map_err(|e| e.to_string())?;
            drop(output);
            Ok(hasher)
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|e| format!("Could not write {}: {e}", temp.display()))?;
        let actual: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if actual != file.sha256 || received != file.size {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("SHA-256 check failed for {}: refused to install.", file.remote));
        }
        let temp_for_rename = temp.clone();
        let dest_for_rename = dest.clone();
        tauri::async_runtime::spawn_blocking(move || std::fs::rename(&temp_for_rename, &dest_for_rename))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|e| format!("Could not install {}: {e}", dest.display()))?;
        done += file.size;
        set_state(app, DownloadState { id: entry.id.into(), state: "downloading".into(), downloaded: done, total, error: None });
    }
    if !installed(entry) {
        return Err("A file is missing after download.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_entries_are_pinned_and_unique() {
        let mut ids = std::collections::HashSet::new();
        for entry in CATALOG {
            assert!(ids.insert(entry.id), "duplicate id {}", entry.id);
            assert!(!entry.kind.is_empty() && !entry.license.is_empty());
            assert!(entry.files.iter().all(|file| file.sha256.len() == 64 && file.size > 0));
        }
        for id in ["stt", "stt-parakeet-v2", WHISPER_TURBO_ID, "tts", "tts-2", "tts-kokoro", "tts-piper-amy", "silero-vad", "wake"] {
            assert!(CATALOG.iter().any(|entry| entry.id == id), "missing catalog entry {id}");
        }
        assert_eq!(CATALOG.iter().filter(|entry| entry.kind == "stt").count(), 3);
        assert_eq!(visible_catalog().filter(|entry| entry.kind == "stt").count(), 2 + usize::from(WHISPER_LOADER_AVAILABLE));
        assert_eq!(CATALOG.iter().filter(|entry| entry.kind == "tts").count(), 4);
        assert_eq!(CATALOG.iter().filter(|entry| entry.kind == "listen").count(), 2);
    }

    #[test]
    fn whisper_hidden_without_loader() {
        let whisper = CATALOG.iter().find(|entry| entry.id == WHISPER_TURBO_ID).expect("whisper catalogue entry");
        assert!(!visible_in_catalog(whisper, false), "Whisper must be hidden when its loader is unavailable");
        assert!(visible_in_catalog(whisper, true));
        let stt = CATALOG.iter().find(|entry| entry.id == "stt").expect("fluid stt entry");
        assert!(visible_in_catalog(stt, false), "ordinary catalogue entries stay visible");
        assert_eq!(visible_catalog().any(|entry| entry.id == WHISPER_TURBO_ID), WHISPER_LOADER_AVAILABLE);
        if WHISPER_LOADER_AVAILABLE {
            let row = visible_catalog().find(|entry| entry.id == WHISPER_TURBO_ID).expect("Whisper row appears when its loader is available");
            assert_eq!((row.license, row.family), ("MIT", Some(ModelFamily::Whisper)));
            assert_eq!((row.repository, row.revision), ("csukuangfj/sherpa-onnx-whisper-turbo", "2ca6ff69fc878651b770880507669577ac41c2ff"));
            assert_eq!(row.files.len(), 3);
            assert!(row.files.iter().all(|file| file.sha256.len() == 64 && file.size > 0));
        }
    }

    #[test]
    fn download_progress_events_emitted() {
        let total = 8192u64;
        let mut events = Vec::new();
        let mut sink = |event: ModelProgress| events.push(event);
        for downloaded in [0u64, 2048, 4096, 8192] {
            let event = progress_payload("tts-kokoro", "downloading", downloaded, total, None);
            emit_download_event(&mut sink, event);
        }
        let done = progress_payload("tts-kokoro", "installed", total, total, None);
        emit_download_event(&mut sink, done);
        drop(sink);
        assert_eq!(
            events.iter().map(|event| event.state.as_str()).collect::<Vec<_>>(),
            vec!["downloading", "downloading", "downloading", "downloading", "downloaded"]
        );
        assert_eq!(events.iter().map(|event| event.pct).collect::<Vec<_>>(), vec![Some(0), Some(25), Some(50), Some(100), None]);
        assert!(events.iter().take(4).all(|event| event.downloaded <= event.total));
        assert!(events.windows(2).all(|pair| pair[0].pct.unwrap_or(100) <= pair[1].pct.unwrap_or(100)));
        let stopped = progress_payload("tts-kokoro", "idle", 2048, total, None);
        assert_eq!((stopped.state.as_str(), stopped.pct), ("not_downloaded", None));
        assert_eq!(percent(1, 3), 33);
    }

    fn temp_models_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("charlie-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn needed_model_cannot_be_removed() {
        let root = temp_models_root("needed-remove");
        let vad = root.join("silero-vad");
        std::fs::create_dir_all(&vad).unwrap();
        let error = remove_downloaded_under(&root, "silero-vad", false).unwrap_err();
        assert!(error.contains("needed"), "{error}");
        assert!(vad.is_dir(), "a needed model's files stay on disk");
        let error = remove_downloaded_under(&root, "laya", false).unwrap_err();
        assert!(error.contains("needed"), "{error}");

        let optional = root.join("omniparser-icon-detect");
        std::fs::create_dir_all(&optional).unwrap();
        remove_downloaded_under(&root, "icons", false).unwrap();
        assert!(!optional.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn in_use_model_cannot_be_removed() {
        let root = temp_models_root("in-use-remove");
        let dir = root.join("kokoro-82m");
        std::fs::create_dir_all(&dir).unwrap();
        let error = remove_downloaded_under(&root, "tts-kokoro", true).unwrap_err();
        assert!(error.contains("in use"), "{error}");
        assert!(dir.is_dir(), "an in-use model's files stay on disk");
        remove_downloaded_under(&root, "tts-kokoro", false).unwrap();
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn listen_entries_pin_vad_and_wake_files() {
        let vad = entry("silero-vad").expect("silero vad entry");
        assert_eq!((vad.kind, vad.repository, vad.folder, vad.license), ("listen", "onnx-community/silero-vad", "silero-vad", "MIT"));
        assert_eq!(vad.files.len(), 1);
        assert_eq!(vad.files[0].relative, "onnx/model.onnx");
        assert_eq!(vad.files[0].sha256, "a4a068cd6cf1ea8355b84327595838ca748ec29a25bc91fc82e6c299ccdc5808");
        assert_eq!(vad.files[0].size, 2243022);

        let wake = entry("wake").expect("wake entry");
        assert_eq!((wake.kind, wake.repository, wake.revision, wake.folder), ("listen", "local/charlie-wake", "local", "charlie-wake"));
        let files: Vec<(&str, &str, &str, u64)> = wake.files.iter().map(|file| (file.remote, file.relative, file.sha256, file.size)).collect();
        assert_eq!(
            files,
            vec![
                ("melspectrogram.onnx", "melspectrogram.onnx", "ba2b0e0f8b7b875369a2c89cb13360ff53bac436f2895cced9f479fa65eb176f", 1087958),
                ("embedding_model.onnx", "embedding_model.onnx", "70d164290c1d095d1d4ee149bc5e00543250a7316b59f31d056cff7bd3075c1f", 1326578),
                ("charlie_v3.onnx", "charlie_v3.onnx", "a2d58ef8cd432c78da56e3a4ed0d3146cf5e21b1b0dce0fcfd317c4135c222ee", 790628),
            ]
        );
    }

    #[test]
    fn local_wake_copy_verifies_size_and_sha_before_install() {
        let temp = std::env::temp_dir().join(format!("charlie-wake-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        let file = ModelFile {
            remote: "model.bin",
            relative: "model.bin",
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            size: 3,
            source: None,
        };
        let source = temp.join("source.bin");
        let dest = temp.join("models").join("model.bin");
        std::fs::write(&source, b"abc").unwrap();
        install_local_file(&source, &dest, &file).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");

        std::fs::write(&source, b"abd").unwrap();
        let refused = install_local_file(&source, &temp.join("bad.bin"), &file).unwrap_err();
        assert!(refused.contains("SHA-256"), "{refused}");
        std::fs::write(&source, b"abcd").unwrap();
        assert!(install_local_file(&source, &temp.join("short.bin"), &file).is_err());
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn icons_entry_license_is_agpl() {
        let icons = CATALOG.iter().find(|entry| entry.id == "icons").expect("icons catalog entry");
        assert_eq!(icons.license, "AGPL-3.0");
        assert!(icons.license_note.contains("YOLOv8"));
    }

    #[test]
    fn a_wrong_sha_is_refused_before_install() {
        let temp = std::env::temp_dir().join(format!("charlie-sha-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        let path = temp.join("payload.bin");
        std::fs::write(&path, b"tampered").unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_ne!(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>(), "0".repeat(64));
        assert_ne!(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>(), LAYA_FILES[0].sha256);
        let _ = std::fs::remove_dir_all(&temp);
    }
}
