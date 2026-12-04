use super::*;
use crate::update_paths::{self, UPDATER};
use std::{io::{BufRead, BufReader, Read}, process::Stdio, thread, time::{Duration, Instant}};

#[derive(serde::Deserialize)]
pub(super) struct Release {
    pub tag: String,
    pub size: u64,
    sha256: String,
    #[serde(skip)]
    commit: String,
}

fn python_command(layout: &Layout, args: &[&std::ffi::OsStr]) -> Command {
    let mut command = Command::new(&layout.python);
    hide(&mut command)
        .arg(layout.root.join("scripts/release_update.py")).args(args)
        .current_dir(&layout.root).env("PYTHONUTF8", "1");
    command
}

fn python(layout: &Layout, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>, String> {
    let output = python_command(layout, args).output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(output.stdout)
}

fn stage_package(layout: &Layout, release: &Release, next: &Path, report: &mut Progress<'_>) -> Result<(), String> {
    let mut child = python_command(layout, &["stage".as_ref(), release.tag.as_ref(),
        release.size.to_string().as_ref(), release.sha256.as_ref(), release.commit.as_ref(), next.as_os_str()])
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|error| error.to_string())?;
    let mut stderr = child.stderr.take().unwrap();
    let errors = thread::spawn(move || {
        let mut message = String::new();
        let _ = stderr.read_to_string(&mut message);
        message
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        let Ok((stage, percent)) = serde_json::from_str::<(String, Option<u8>)>(&line) else { continue; };
        let label = match stage.as_str() {
            "download" => "正在下载 Windows 基础包…",
            "verify" => "正在校验 Windows 基础包…",
            "unpack" => "正在解压 Windows 基础包…",
            _ => continue,
        };
        report(label, percent.filter(|percent| *percent <= 100));
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    let error = errors.join().unwrap_or_default();
    if status.success() { return Ok(()); }
    let error = error.trim();
    Err(if error.is_empty() { format!("准备 Windows 基础包失败：{status}") } else { error.into() })
}

pub(super) fn resolve(layout: &Layout, plan: &UpdatePlan) -> Result<Release, String> {
    if layout.root != layout.upstream || !layout.root.join(UPDATER).is_file()
        || !layout.root.join("runtime/gangan-core-revision").is_file() {
        return Err("请先安装带更新助手的 Windows 基础包。".into());
    }
    let mut release: Release = serde_json::from_slice(&python(layout, &["resolve".as_ref()])?)
        .map_err(|error| error.to_string())?;
    let commit = fetch_commit(layout, GITHUB_REPOSITORY, &format!("refs/tags/{}", release.tag))?;
    if commit == plan.baseline || !contains_commit(layout, &plan.after, &commit)?
        || !contains_commit(layout, &commit, &plan.before)? || !contains_commit(layout, &commit, &plan.baseline)? {
        return Err("所选分支暂无可安装的正式 Windows 基础包。".into());
    }
    release.commit = commit;
    Ok(release)
}

fn remove_finished_transaction(transaction: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if fs::symlink_metadata(transaction)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(std::io::Error::other("更新目录是重解析点"));
        }
    }
    // The running Windows helper can keep its EXE locked briefly after writing finished.
    match fs::remove_file(transaction.join(UPDATER)) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let finished = transaction.join("finished");
    for entry in fs::read_dir(transaction)? {
        let entry = entry?;
        let path = entry.path();
        if path == finished { continue; }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    // Keep the marker while deleting the backup so a partial cleanup can be retried.
    fs::remove_file(&finished)?;
    if let Err(error) = fs::remove_dir(transaction) {
        let _ = fs::write(finished, b"");
        return Err(error);
    }
    Ok(())
}

pub(crate) fn cleanup_finished(root: &Path, wait_for_updater: bool) -> Result<(), String> {
    let Some(transaction) = update_paths::transaction(root) else { return Ok(()); };
    let finished = transaction.join("finished");
    if !wait_for_updater && !finished.is_file() { return Ok(()); }

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if finished.is_file() {
            match remove_finished_transaction(&transaction) {
                Ok(()) => return Ok(()),
                Err(error) if Instant::now() >= deadline => return Err(error.to_string()),
                Err(_) => (),
            }
        } else if Instant::now() >= deadline {
            return Err("更新助手尚未确认更新完成".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub(super) fn handoff(layout: &Layout, plan: &UpdatePlan, release: &Release, report: &mut Progress<'_>) -> Result<Value, String> {
    let clean = || -> Result<(), String> {
        plan.verify_local(layout)?;
        if !git(layout, &["status", "--porcelain", "--untracked-files=all"])?.is_empty() {
            return Err("安装目录存在本地代码或未跟踪的文件，请处理后再更新。".into());
        }
        Ok(())
    };
    clean()?;
    let root = &layout.root;
    let transaction = update_paths::transaction(root).ok_or("无法创建安装目录旁的更新目录。")?;
    if transaction.exists() {
        if !transaction.join("finished").is_file() {
            return Err(format!("上次更新仍在运行或需要恢复：{}", transaction.display()));
        }
        remove_finished_transaction(&transaction).map_err(|e| e.to_string())?;
    }
    fs::create_dir(&transaction).map_err(|e| e.to_string())?;
    let result = (|| {
        let next = transaction.join("next");
        fs::create_dir(&next).map_err(|e| e.to_string())?;
        stage_package(layout, release, &next, report)?;
        report("正在核对安装文件…", None);
        let staged_layout = Layout { root: next.clone(), python: next.join("toolkit/python.exe"),
            upstream: next.clone(), bridge: next.join("bridge/worker.py") };
        if git(&staged_layout, &["rev-parse", "HEAD"])? != release.commit {
            return Err("基础包内的 Git 提交与发行版标签不一致。".into());
        }
        if plan.local_branch != "main" {
            git(&staged_layout, &["branch", "-m", &plan.local_branch])?;
        }
        clean()?;
        report("正在启动更新助手，随后将自动重启…", None);
        let helper = transaction.join(UPDATER);
        fs::copy(root.join(UPDATER), &helper).map_err(|e| e.to_string())?;
        let mut child = hide(&mut Command::new(helper)).current_dir(&transaction)
            .arg(root).arg(std::process::id().to_string()).spawn().map_err(|e| e.to_string())?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if transaction.join("ready").is_file() {
                return Ok(json!({"handoff":true,"after":release.commit,"release":release.tag}));
            }
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("更新助手提前退出。".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err("无法启动更新助手。".into())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&transaction);
    }
    result
}
