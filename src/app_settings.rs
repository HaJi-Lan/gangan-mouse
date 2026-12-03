use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CaptureBackend {
    #[default]
    Gdi,
    Auto,
    Wgc,
}

impl CaptureBackend {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Gdi => "gdi",
            Self::Auto => "auto",
            Self::Wgc => "wgc",
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct AppSettings {
    pub(crate) capture_backend: CaptureBackend,
}

impl AppSettings {
    pub(crate) fn load(root: &Path) -> Result<Self, String> {
        match fs::read(root.join("runtime/app-settings.json")) {
            Ok(data) => serde_json::from_slice(&data).map_err(|error| format!("截图模式设置格式无效：{error}")),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let capture_backend = match std::env::var("GANGAN_CAPTURE_BACKEND").as_deref() {
                    Ok("auto") => CaptureBackend::Auto,
                    Ok("wgc") => CaptureBackend::Wgc,
                    _ => CaptureBackend::Gdi,
                };
                Ok(Self { capture_backend })
            }
            Err(error) => Err(format!("无法读取截图模式设置：{error}")),
        }
    }

    pub(crate) fn save(&self, root: &Path) -> Result<(), String> {
        let directory = root.join("runtime");
        let data = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        fs::create_dir_all(&directory)
            .and_then(|()| crate::native::config_file::replace(&directory.join("app-settings.json"), &data))
            .map_err(|error| format!("无法保存截图模式设置：{error}"))
    }
}
