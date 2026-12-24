//! Where Voxtral and its engine are downloaded from.

use super::ffi::LIB_FILE_NAME;
use crate::stt::adapters::setup::{Contents, Package};
use crate::stt::download::Asset;

pub static MODEL: Package = Package {
    asset: Asset {
        url: "https://huggingface.co/handy-computer/Voxtral-Mini-4B-Realtime-2602-gguf/resolve/7fd3d424fc558edca2c53808578b0541ef52a81a/Voxtral-Mini-4B-Realtime-2602-Q4_K_M.gguf",
        file_name: "Voxtral-Mini-4B-Realtime-2602-Q4_K_M.gguf",
        size: 2_830_493_984,
        sha256: "39dc1f65539373a406edea7490505822d77c12edff521744678717eef4da4723",
    },
    contents: Contents::File,
};

const CONTENTS: Contents = Contents::FileIn {
    folder: "transcribe.cpp-0.6.0",
    name: LIB_FILE_NAME,
};

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub static ENGINE: Option<Package> = Some(Package {
    asset: Asset {
        url: "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-windows-x86_64-cpu-vulkan.tar.gz",
        file_name: "transcribe-native-0.6.0-windows-x86_64-cpu-vulkan.tar.gz",
        size: 18_044_508,
        sha256: "d30604227513b5b6545544940806379b5d4e2349efd47265d4db6611cdab453f",
    },
    contents: CONTENTS,
});
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub static ENGINE: Option<Package> = Some(Package {
    asset: Asset {
        url: "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz",
        file_name: "transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz",
        size: 22_614_272,
        sha256: "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d",
    },
    contents: CONTENTS,
});
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub static ENGINE: Option<Package> = Some(Package {
    asset: Asset {
        url: "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-macos-arm64-metal.tar.gz",
        file_name: "transcribe-native-0.6.0-macos-arm64-metal.tar.gz",
        size: 2_823_711,
        sha256: "fd0449374270bf29e38669dbb503d9ab646b0ee6f04a6fff208f2e76c41bde2a",
    },
    contents: CONTENTS,
});
#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64"),
)))]
pub static ENGINE: Option<Package> = None;
