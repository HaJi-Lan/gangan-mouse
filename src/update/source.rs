pub(super) const GITHUB_REPOSITORY: &str = "https://github.com/HaJi-Lan/gangan-mouse.git";

#[derive(Clone, Copy)]
pub enum Branch {
    Main,
    Dev,
}

impl Branch {
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Dev => "dev",
        }
    }
}
