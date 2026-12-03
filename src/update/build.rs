use super::{fs, git, hide, Command, Layout};
use std::path::PathBuf;

pub(super) fn prepare(layout: &Layout, commit: &str) -> Result<PathBuf, String> {
    let directory = layout.root.join("runtime/update-build");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?.as_nanos();
    let source = format!("runtime/update-build/source-{timestamp}");
    let checkout = layout.root.join(&source);
    let binary = directory.join(format!("GanganMouse-{timestamp}.exe"));
    git(layout, &["worktree", "add", "--detach", &source, commit])?;
    let result = (|| {
        let script_name = "scripts/.gangan-update-build.ps1";
        let script = checkout.join(script_name);
        fs::create_dir_all(script.parent().unwrap()).map_err(|error| error.to_string())?;
        fs::write(&script, include_bytes!("../../scripts/build.ps1")).map_err(|error| error.to_string())?;
        let log = directory.join("update-build.log");
        let mut command = Command::new("powershell.exe");
        if std::env::var_os("GANGAN_BUILD_TOOLS").is_none() {
            command.env("GANGAN_BUILD_TOOLS", layout.root.join(".build-tools"));
        }
        let output = hide(&mut command)
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script_name).args(["-Release", "-LocalBuild", "-StageExe"]).arg(&binary)
            .arg("-BuildLogDir").arg(&directory)
            .env("CARGO_TARGET_DIR", layout.root.join("target"))
            .current_dir(&checkout).output().map_err(|error| format!("无法启动更新编译：{error}"))?;
        fs::write(&log, [output.stdout, output.stderr].concat()).map_err(|error| error.to_string())?;
        if !output.status.success() || !binary.is_file() {
            return Err(format!("无法编译此提交。请确认本机有 Rust 工具链和 MinGW GCC。\n日志：{}", log.display()));
        }
        Ok(binary.clone())
    })();
    let cleanup = git(layout, &["worktree", "remove", "--force", &source]);
    if result.is_err() || cleanup.is_err() {
        let _ = fs::remove_file(&binary);
    }
    result.and_then(|binary| cleanup.map(|_| binary))
}
