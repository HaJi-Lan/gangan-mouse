use std::{ffi::OsString, path::{Path, PathBuf}};

pub const UPDATER: &str = "GanganMouseUpdater.exe";
pub const APP: &str = "GanganMouse.exe";
pub const STARTED_ENV: &str = "GANGAN_UPDATE_STARTING";

pub fn transaction(root: &Path) -> Option<PathBuf> {
    let mut name = OsString::from(".");
    name.push(root.file_name()?);
    name.push(".gangan-update");
    Some(root.with_file_name(name))
}
