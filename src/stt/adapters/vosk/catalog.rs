//! The Vosk models and library that can be downloaded from the settings.
//!
//! The models come from a mirror: the official site is out of reach from some
//! networks. Every file there is the size the official list gives, and those
//! under 400 MB and the large Russian one were compared with its MD5 as well.

#[cfg(test)]
mod tests;

use super::ffi::LIB_FILE_NAME;
use crate::stt::adapters::setup::{Contents, Package};
use crate::stt::download::Asset;
use std::fmt::{Display, Formatter};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSize {
    Small,
    Medium,
    Large,
}

impl Display for ModelSize {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        })
    }
}

pub struct Model {
    pub language: &'static str,
    pub size: ModelSize,
    pub package: Package,
}

impl PartialEq for Model {
    fn eq(&self, other: &Self) -> bool {
        self.package.asset.url == other.package.asset.url
    }
}

pub const DEFAULT_LANGUAGE: &str = "English";

/// Sorted; every language once.
pub fn languages() -> impl Iterator<Item = &'static str> {
    MODELS
        .chunk_by(|a, b| a.language == b.language)
        .map(|models| models[0].language)
}

/// From the smallest one.
pub fn models_for(language: &str) -> impl Iterator<Item = &'static Model> {
    MODELS
        .iter()
        .filter(move |model| model.language == language)
}

/// The one unpacked at `path`, going by the name of the folder.
pub fn model_at(path: &Path) -> Option<&'static Model> {
    let name = path.file_name()?;
    MODELS
        .iter()
        .find(|model| matches!(model.package.contents, Contents::Folder(folder) if name == folder))
}

/// Most models have these folders, some old ones keep everything together.
pub fn is_model(path: &Path) -> bool {
    path.join("am").is_dir() && path.join("conf").is_dir() || path.join("final.mdl").is_file()
}

macro_rules! library {
    ($version:literal, $platform:literal, $size:literal, $sha256:literal) => {
        Some(Package {
            asset: Asset {
                url: concat!(
                    "https://github.com/alphacep/vosk-api/releases/download/v",
                    $version,
                    "/vosk-",
                    $platform,
                    "-",
                    $version,
                    ".zip"
                ),
                file_name: concat!("vosk-", $platform, "-", $version, ".zip"),
                size: $size,
                sha256: $sha256,
            },
            contents: Contents::FileIn {
                folder: concat!("vosk-", $version),
                name: LIB_FILE_NAME,
            },
        })
    };
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub static LIBRARY: Option<Package> = library!(
    "0.3.45",
    "win64",
    14_882_445,
    "f1dcc9cca460630f81ea8f71794f69c80bed6556d2a4e6237b5785e1d2dff34b"
);
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub static LIBRARY: Option<Package> = library!(
    "0.3.45",
    "linux-x86_64",
    7_185_065,
    "bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2"
);
/// The last release with a build for macOS.
#[cfg(target_os = "macos")]
pub static LIBRARY: Option<Package> = library!(
    "0.3.42",
    "osx",
    4_702_506,
    "65395f196c9d0583d79949142b25560acaf9c295f36284e18433097f3adb0ea1"
);
#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64"),
    target_os = "macos",
)))]
pub static LIBRARY: Option<Package> = None;

macro_rules! model {
    ($language:literal, $size:ident, $folder:literal, $name:literal, $bytes:literal, $sha256:literal) => {
        Model {
            language: $language,
            size: ModelSize::$size,
            package: Package {
                asset: Asset {
                    url: concat!(
                        "https://huggingface.co/csukuangfj/vosk-models/resolve/0f8c7eea006dc9fe0affb33abfa3fee5934e2df4/",
                        $folder,
                        "/",
                        $name,
                        ".zip"
                    ),
                    file_name: concat!($name, ".zip"),
                    size: $bytes,
                    sha256: $sha256,
                },
                contents: Contents::Folder($name),
            },
        }
    };
}

/// By language, and from the smallest one.
#[rustfmt::skip]
static MODELS: &[Model] = &[
    model!("Arabic", Large, "asr/ar", "vosk-model-ar-0.22-linto-1.1.0", 1_377_395_170, "6fc103417517203a5503e176963e3a7e20d32da4c37f4ff21181e9d64e1f02bf"),
    model!("Arabic (Tunisia)", Small, "asr/ar", "vosk-model-small-ar-tn-0.1-linto", 165_703_754, "dec314da301a22ceee91a9c7121f469e17f6be9dbb6fce8c3d37739a20d16b38"),
    model!("Arabic (Tunisia)", Large, "asr/ar", "vosk-model-ar-tn-0.1-linto", 543_344_119, "23dda9314f921226311c241ee8d72d20e82eb0f6bf64a5dee99d8ac0f4227398"),
    model!("Breton", Large, "asr/br", "vosk-model-br-0.8", 81_838_714, "b54d9984c5b9dace1be7fbc62c46f23fc64c69a1e5ce7dd0c331f52bc3f632a0"),
    model!("Catalan", Small, "asr/ca", "vosk-model-small-ca-0.4", 43_405_881, "99f90bfff5c2b187c705ddbc20aaa2600eddc359466f404404f1db6029fba5d4"),
    model!("Chinese", Small, "asr/cn", "vosk-model-small-cn-0.22", 43_898_754, "3af8b0e7e0f835ae9d414ce5df580237a3cfb08d586c9fbbb0f7ff29ad5b14ba"),
    model!("Chinese", Large, "asr/cn", "vosk-model-cn-0.22", 1_358_736_686, "7f5580bf7ca3d9e8ce8be68337378950ed78ef974df7a7d4ead8dbe32bec2fa1"),
    model!("Czech", Small, "asr/cs", "vosk-model-small-cs-0.4-rhasspy", 46_088_666, "287c3bbefc8ad67b4ab9636eecef3d62acc3719990777d03e226db5a7f19fbda"),
    model!("Dutch", Small, "asr/nl", "vosk-model-small-nl-0.22", 40_441_176, "039811c3b829de64e4f123a9f684a53784005b212a346ac0b899dc7efce2ed0a"),
    model!("Dutch", Medium, "asr/nl", "vosk-model-nl-spraakherkenning-0.6-lgraph", 105_951_663, "ad3bdd17d19c99b6b9235669346fe79e871ecf0163b0b1efbe6d6b1ea88d9b5d"),
    model!("Dutch", Large, "asr/nl", "vosk-model-nl-spraakherkenning-0.6", 1_004_206_965, "088d40014c43684d65f3cc15f4b06ad764b4407b47854812e8364427702c8b56"),
    model!("English", Small, "asr/en", "vosk-model-small-en-us-0.15", 41_205_931, "30f26242c4eb449f948e42cb302dd7a686cb29a3423a8367f99ff41780942498"),
    model!("English", Medium, "asr/en", "vosk-model-en-us-0.22-lgraph", 130_557_655, "d9838b4aaa82a75c4a17f5aca300eaca129aaab2a7cbf951bafbb500eb9c4334"),
    model!("English", Large, "asr/en", "vosk-model-en-us-0.22", 1_913_365_522, "47f9a81ebb039dbb0bd319175c36ac393c0893b796c2b6303e64cf58c27b69f6"),
    model!("English (India)", Small, "asr/en", "vosk-model-small-en-in-0.4", 37_573_330, "20663dcac4d5cb783a579c54d98339344a688e4ec6e1b4a4b059fd1235454cc7"),
    model!("English (India)", Large, "asr/en", "vosk-model-en-in-0.5", 971_186_187, "0365c52f79308d81c2de832cf934ce42da6bf7e04dd3acd4203cacf50ab70f5c"),
    model!("Esperanto", Small, "asr/eo", "vosk-model-small-eo-0.42", 43_839_401, "4459ca908f7eae862a5975305f2a720735f5205a9884d8f559dc46fe70034636"),
    model!("Farsi", Small, "asr/fa", "vosk-model-small-fa-0.42", 53_431_220, "977cb5faa538f3a835ccfd35f5f6d8284b5c450b89c700b9bd4736b66536ad46"),
    model!("Farsi", Large, "asr/fa", "vosk-model-fa-0.42", 1_667_089_770, "5f03187838a187cd3f8766e3d329da37bf5ddd81a861081132743b76d8a8d14a"),
    model!("Filipino", Large, "asr/tl", "vosk-model-tl-ph-generic-0.6", 329_169_068, "0a2e067e716c9a084379f9d2c0d7b4764a035adc9f23a8cdc167bcfbfde51259"),
    model!("French", Small, "asr/fr", "vosk-model-small-fr-0.22", 42_233_323, "cabf6180e177eb9b3a9a9d43a437bd5e549f3a7d09525e5d69a3fed787be12ad"),
    model!("French", Large, "asr/fr", "vosk-model-fr-0.22", 1_523_026_348, "b26c34e5ea1b9f9dee6cef5e910a1d93e9adb60f1a0a3f85c069976aec481e46"),
    model!("Georgian", Small, "asr/ka", "vosk-model-small-ka-0.42", 45_682_310, "a4aa25c879c479428694d6839bbdfcaf1e879361f34f6a9301d750e95cc63b6d"),
    model!("Georgian", Large, "asr/ka", "vosk-model-ka-0.42", 733_004_425, "76c87ae665ee7931eeba26dcdab74fa4d02e95cb5ccbb7beda13f147e183a0c7"),
    model!("German", Small, "asr/de", "vosk-model-small-de-0.15", 46_499_967, "b7e53c90b1f0a38456f4cd62b366ecd58803cd97cd42b06438e2c131713d5e43"),
    model!("German", Large, "asr/de", "vosk-model-de-0.21", 2_031_717_803, "245060756f8d8394fc5b13639cf220b7620205795f30f37b6823878d4f603b2a"),
    model!("Greek", Large, "asr/el", "vosk-model-el-gr-0.7", 1_115_076_503, "59684f024e1db4ab63587c3cd5cc7ea3096b69a086cb275dbe017d7732e148e4"),
    model!("Gujarati", Small, "asr/gu", "vosk-model-small-gu-0.42", 108_054_987, "e87b7055e52b38a493a8308cf815b6fc05b9a89ef8aee18b4cbc2867cfc5f42a"),
    model!("Gujarati", Large, "asr/gu", "vosk-model-gu-0.42", 750_805_731, "e6de0d5a9bceaee3c4e9f38061e3c8e9be582a622bea29e49188b1f2627f4396"),
    model!("Hindi", Small, "asr/hi", "vosk-model-small-hi-0.22", 44_458_845, "7c50a10866889f0ac21d912c20537a055a597ed09fc1d3e5bcd798f9f0017e48"),
    model!("Hindi", Large, "asr/hi", "vosk-model-hi-0.22", 1_561_909_274, "eaf9bdbd703c79e957f7ea893502e12b336f98d7cd420138bcb224b36ccf86ac"),
    model!("Italian", Small, "asr/it", "vosk-model-small-it-0.22", 49_665_141, "9ec65e75861d1c6c2e457cccd932705340dcdf233f5b239f00733b4de0bf3267"),
    model!("Italian", Large, "asr/it", "vosk-model-it-0.22", 1_306_765_292, "5cdc9f0f596e3db270b92fc4c1fd0f1a3e3d5d19ae0d30b69fc008639257de09"),
    model!("Japanese", Small, "asr/ja", "vosk-model-small-ja-0.22", 49_704_573, "efa092d280153a77615e9e0c7d7283e93e600de3d19d3bec686c57ef19d52eac"),
    model!("Japanese", Large, "asr/ja", "vosk-model-ja-0.22", 1_045_975_323, "af620db815ef716f90355f911092ba0c7454d91d793ecdd8dee2df6342e0e9cc"),
    model!("Kazakh", Small, "asr/kz", "vosk-model-small-kz-0.42", 59_697_294, "b6d6bfe6195c866805bd18b1f56723e4d2ba4866e81df1481006d0c5704fda4f"),
    model!("Kazakh", Large, "asr/kz", "vosk-model-kz-0.42", 1_402_452_122, "3ec71d3b1b1efee07efb22f4db7b37666bc59017f3567b40557af3112ed77a86"),
    model!("Korean", Small, "asr/ko", "vosk-model-small-ko-0.22", 86_914_329, "eea36124087fed26c59996a4761519458e3bd185e8ea9d9865ad8760c4a1d989"),
    model!("Kyrgyz", Small, "asr/ky", "vosk-model-small-ky-0.42", 51_041_096, "7a3595e6a6bd138e1f82689e7b13bdc838d84d96a83cbb1848658ee5094307b2"),
    model!("Kyrgyz", Large, "asr/ky", "vosk-model-ky-0.42", 1_206_525_064, "bb91100d609768c556734e7a1e7b4ad31d488b6046c6663eb3a6aa09d2846d3c"),
    model!("Polish", Small, "asr/pl", "vosk-model-small-pl-0.22", 52_979_372, "c4cd16498ea544f446f9e9a55cbd602b71cfe5a2b6f2b0834d81e1b6fce15f0d"),
    model!("Portuguese", Small, "asr/pt", "vosk-model-small-pt-0.3", 32_453_112, "6e1ce909032e1afa7a88e68a3d628ecafff302bdf195befab308826c395e93b7"),
    model!("Portuguese", Large, "asr/pt", "vosk-model-pt-fb-v0.1.1-20220516_2113", 1_693_530_883, "19f88d07e7f540c8e52b06be0af044ed72a1b3bb29b07ae31685520f059e842e"),
    model!("Russian", Small, "asr/ru", "vosk-model-small-ru-0.22", 46_236_750, "961d5ff98a17f4aa6de69864d0aa71fa5bac682301d2b5d17a3f24c5c99a46d4"),
    model!("Russian", Large, "asr/ru", "vosk-model-ru-0.42", 1_937_602_113, "00eb9e5ed8230492da1acf702cd3548e1282256a5fdde8f188253e77217e9429"),
    model!("Spanish", Small, "asr/es", "vosk-model-small-es-0.42", 39_817_833, "09b239888f633ef2f0b4e09736e3d9936acfd810bc65d53fad45261762c6511f"),
    model!("Spanish", Large, "asr/es", "vosk-model-es-0.42", 1_484_681_703, "bbbfaf9239bed5dcb0d140886b5834fcc13c13c7fb2f2799ae790f03ff20bfce"),
    model!("Swedish", Small, "asr/sv", "vosk-model-small-sv-rhasspy-0.15", 303_504_931, "5b54f2ca8cacf9766588d05f6c8ca7e8921f054f050726e29d3516e78aefe054"),
    model!("Tajik", Small, "asr/tg", "vosk-model-small-tg-0.22", 51_879_043, "870a7e0051e0cdc019e8d5f03acd89b44ef32f8d3935e2cf4e834d61921f0175"),
    model!("Tajik", Large, "asr/tg", "vosk-model-tg-0.22", 335_635_924, "e5d2b1951a97e17c97912cb6628cba37f01ab7323d00d3a1c5f41ecc0f2c9461"),
    model!("Telugu", Small, "asr/te", "vosk-model-small-te-0.42", 60_544_249, "3e77b05becc7599a596ccebd8b22cb95eb4eca0cfca524827cdfbfd66af09497"),
    model!("Turkish", Small, "asr/tr", "vosk-model-small-tr-0.3", 36_855_784, "8c8d07cec1bce31add14967c16891c84152cdf76d391e33c08278119b9ea96e5"),
    model!("Ukrainian", Small, "asr/uk", "vosk-model-small-uk-v3-small", 143_914_407, "ee05b6a8c796c53c61cd1c821d38e897e5bd67b4d691d8797ec8f9e5100d4247"),
    model!("Ukrainian", Large, "asr/uk", "vosk-model-uk-v3", 371_048_965, "b1a0dbb9a19bfb6cdbad5bb4d43b71281ab57ad4a8c2a372656c83b994b72b1f"),
    model!("Uzbek", Small, "asr/uz", "vosk-model-small-uz-0.22", 51_061_189, "ffb77328df64f222a3fac6e368e0baff9dc1258f11b6b5ca5deaa82e5f688e6a"),
    model!("Vietnamese", Small, "asr/vn", "vosk-model-small-vn-0.4", 33_656_337, "efe5c8494212110471a79befc48c79da679e5b1fc52a4ffb500222ff86d622e5"),
    model!("Vietnamese", Large, "asr/vn", "vosk-model-vn-0.4", 74_423_562, "a8ce6ee52e369b8f23f56e87e037db10322e6d94779b08d5e1ab21cb4b737380"),
];
