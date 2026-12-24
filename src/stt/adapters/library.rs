//! Opens the native libraries of the offline engines.

use libloading::Library;
use std::path::Path;

/// These libraries come with others beside them. Windows looks for those next
/// to the program, not next to the library, unless told otherwise.
#[cfg(target_os = "windows")]
pub fn open(path: &Path) -> Result<Library, libloading::Error> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as WindowsLibrary};

    if !path.is_absolute() {
        return unsafe { Library::new(path) };
    }
    unsafe { WindowsLibrary::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }
        .map(Library::from)
}

#[cfg(not(target_os = "windows"))]
pub fn open(path: &Path) -> Result<Library, libloading::Error> {
    unsafe { Library::new(path) }
}
