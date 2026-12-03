use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) fn execute(request: &Value, payload: &[u8]) -> Result<(Value, Vec<u8>), String> {
    let name = request["name"].as_str().filter(|name| {
        (1..=64).contains(&name.chars().count()) && name.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
        })
    }).ok_or("invalid profile name")?;
    let directory = request["directory"].as_str().map(Path::new)
        .filter(|path| path.is_absolute()).ok_or("invalid profile directory")?;
    let path = directory.join(format!("{name}.json"));
    let result = if request["command"] == "config_read" {
        match fs::read(&path) {
            Ok(data) if data.len() <= 64 * 1024 * 1024 => Ok(data),
            Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidData, "profile data exceeds protocol limit")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(b"{}".to_vec()),
            Err(error) => Err(error),
        }
    } else {
        // Validate before writing so a broken request cannot replace an existing profile.
        serde_json::from_slice::<Value>(payload).map_err(|error| error.to_string())?;
        replace(&path, payload).map(|()| Vec::new())
    };
    result.map(|data| (json!({"ok":true}), data)).map_err(|error| format!("{}: {error}", path.display()))
}

pub(crate) fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let (mut file, temp) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), sequence));
        match OpenOptions::new().create_new(true).write(true).open(&temp) {
            Ok(file) => break (file, temp),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let committed = written.and_then(|()| fs::rename(&temp, path));
    if committed.is_err() {
        let _ = fs::remove_file(&temp);
    }
    committed
}
