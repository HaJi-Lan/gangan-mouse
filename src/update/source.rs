use super::{fs, same_source, Path, Value};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    #[default]
    GitHub,
    Gitee,
}

impl Platform {
    pub const ALL: [Self; 2] = [Self::GitHub, Self::Gitee];

    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::Gitee => "Gitee",
        }
    }

    pub fn repository(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/HaJi-Lan/gangan-mouse.git",
            Self::Gitee => "https://gitee.com/hajilan/gangan-mouse.git",
        }
    }

    pub fn release_api(self) -> &'static str {
        match self {
            Self::GitHub => "https://api.github.com/repos/HaJi-Lan/gangan-mouse/releases",
            Self::Gitee => "https://gitee.com/api/v5/repos/hajilan/gangan-mouse/releases",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Branch {
    #[default]
    Main,
    Dev,
}

impl Branch {
    pub const ALL: [Self; 2] = [Self::Main, Self::Dev];

    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Dev => "dev",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Source {
    pub platform: Platform,
    pub branch: Branch,
}

impl Source {
    pub fn load(root: &Path) -> Result<Self, String> {
        let data = match fs::read(root.join("runtime/update-source.json")) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("无法读取更新源配置：{error}")),
        };
        let value: Value = serde_json::from_slice(&data)
            .map_err(|error| format!("更新源配置无效：{error}"))?;
        if value.get("platform").is_some() {
            return serde_json::from_value(value).map_err(|error| format!("更新源配置无效：{error}"));
        }
        let repository = value["repository"].as_str().ok_or("更新源配置缺少更新平台")?;
        let branch = value["branch"].as_str().ok_or("更新源配置缺少更新分支")?;
        Ok(Self {
            platform: Platform::ALL.into_iter()
                .find(|platform| same_source(repository.trim(), platform.repository()))
                .unwrap_or_default(),
            branch: if branch.trim() == "dev" { Branch::Dev } else { Branch::Main },
        })
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        let directory = root.join("runtime");
        let data = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        fs::create_dir_all(&directory)
            .and_then(|()| crate::native::config_file::replace(&directory.join("update-source.json"), &data))
            .map_err(|error| format!("无法保存更新源配置：{error}"))
    }
}
