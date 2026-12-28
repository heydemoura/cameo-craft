//! What the app takes from the computer: files, threads, clocks and dialogs.
//! The browser build has its own of each, in web/sys.rs, under the same names.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use craft::platform::watch::FileStamp;
pub use craft::{atomic, dialogs};
pub use std::time::Instant;
pub use std::{fs, thread};

pub fn now() -> SystemTime {
    SystemTime::now()
}

/// The folder for the app's own data.
pub fn data_dir() -> Option<PathBuf> {
    dirs::data_local_dir()
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}

pub fn is_file(path: &Path) -> bool {
    path.is_file()
}

pub fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    std::path::absolute(path)
}

/// A path as people should read it.
pub fn shown(path: &Path) -> String {
    path.display().to_string()
}
