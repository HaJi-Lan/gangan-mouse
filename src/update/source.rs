pub(super) const GITHUB_REPOSITORY: &str = "https://github.com/HaJi-Lan/gangan-mouse.git";
pub(super) const GITEE_REPOSITORY: &str = "https://gitee.com/hajilan/gangan-mouse.git";

#[derive(Clone, Copy)]
pub enum Branch {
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
