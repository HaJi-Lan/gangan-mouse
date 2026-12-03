use crate::{layout::Layout, runtime::hide};
use serde_json::{json, Value};
use std::{fs::{self, OpenOptions}, io::Write, path::Path, process::Command};

mod source;
pub use source::{Branch, Platform, Source};

fn git_bytes(layout: &Layout, args: &[&str]) -> Result<Vec<u8>, String> {
    let git_root = layout.python.parent().unwrap_or(&layout.upstream).join("Git");
    let bundled = [git_root.join("cmd/git.exe"), git_root.join("mingw64/bin/git.exe")]
        .into_iter().find(|path| path.is_file()).unwrap_or_else(|| "git".into());
    let mut command = Command::new(bundled);
    let output = hide(&mut command).args(args).current_dir(&layout.root)
        .env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never")
        .env("LC_ALL", "C")
        .output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!("git {}：{}", args.join(" "), String::from_utf8_lossy(&output.stderr)));
    }
    Ok(output.stdout)
}

fn git(layout: &Layout, args: &[&str]) -> Result<String, String> {
    String::from_utf8(git_bytes(layout, args)?).map(|s| s.trim().to_string()).map_err(|e| e.to_string())
}

fn same_source(left: &str, right: &str) -> bool {
    let left = left.trim_end_matches('/');
    let right = right.trim_end_matches('/');
    left.strip_suffix(".git").unwrap_or(left)
        .eq_ignore_ascii_case(right.strip_suffix(".git").unwrap_or(right))
}

fn core_file(name: &str) -> bool {
    let safe = Path::new(name).components().all(|part| matches!(part, std::path::Component::Normal(_)));
    safe && (name == "script.py" || ["module/", "tasks/", "assets/", "bin/", "deploy/"].iter().any(|p| name.starts_with(p)))
}

fn blob(layout: &Layout, revision: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
    let entry = git(layout, &["ls-tree", revision, "--", name])?;
    if entry.is_empty() { return Ok(None); }
    if !entry.starts_with("100644 ") && !entry.starts_with("100755 ") {
        return Err(format!("任务文件类型不受支持：{name}"));
    }
    git_bytes(layout, &["show", &format!("{revision}:{name}")]).map(Some)
}

fn same_content(left: &[u8], right: &[u8]) -> bool {
    if left == right { return true; }
    match (std::str::from_utf8(left), std::str::from_utf8(right)) {
        (Ok(a), Ok(b)) if !a.contains('\0') && !b.contains('\0') => a.replace("\r\n", "\n") == b.replace("\r\n", "\n"),
        _ => false,
    }
}

struct CoreChange {
    name: String,
    previous: Option<Vec<u8>>,
    next: Option<Vec<u8>>,
}

fn runtime_changes(layout: &Layout, baseline: &str, after: &str) -> Result<Vec<CoreChange>, String> {
    if layout.root == layout.upstream { return Ok(vec![]); }
    let names = git_bytes(layout, &["diff", "--no-renames", "--name-only", "-z", baseline, after])?;
    let mut changes = vec![];
    for name in names.split(|b| *b == 0).filter(|name| !name.is_empty()) {
        let name = std::str::from_utf8(name).map_err(|e| e.to_string())?;
        if !core_file(name) { continue; }
        let before = blob(layout, baseline, name)?;
        let next = blob(layout, after, name)?;
        let target = layout.upstream.join(name);
        let previous = match fs::read(&target) {
            Ok(data) => Some(data),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("无法读取任务文件 {name}：{e}")),
        };
        let matches = |expected: &Option<Vec<u8>>| match (&previous, expected) {
            (Some(a), Some(b)) => same_content(a, b),
            (None, None) => true,
            _ => false,
        };
        if !matches(&before) && !matches(&next) {
            return Err(format!("任务文件存在本地修改，已取消更新：{name}"));
        }
        changes.push(CoreChange { name: name.into(), previous, next });
    }
    Ok(changes)
}

fn write_core(root: &Path, name: &str, data: &Option<Vec<u8>>) -> Result<(), String> {
    let target = root.join(name);
    match data {
        Some(bytes) => {
            fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::write(&target, bytes).map_err(|e| format!("无法写入任务文件 {name}：{e}"))
        }
        None if target.exists() => fs::remove_file(&target).map_err(|e| format!("无法移除任务文件 {name}：{e}")),
        None => Ok(()),
    }
}

fn install_core(layout: &Layout, changes: &[CoreChange]) -> Result<(), String> {
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = write_core(&layout.upstream, &change.name, &change.next) {
            let mut failures = vec![];
            for applied in changes[..=index].iter().rev() {
                if let Err(e) = write_core(&layout.upstream, &applied.name, &applied.previous) { failures.push(e); }
            }
            return Err(if failures.is_empty() { error } else { format!("{error}；恢复任务文件失败：{}", failures.join("；")) });
        }
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct Release {
    tag: String,
    target: String,
    package: Value,
}

fn release_helper(layout: &Layout, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = hide(&mut Command::new(&layout.python))
        .args(["-c", include_str!("../scripts/release_update.py")]).args(args)
        .env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8")
        .current_dir(&layout.root).output().map_err(|e| format!("无法启动程序下载：{e}"))?;
    let log = layout.root.join("runtime/update-download.log");
    let details = format!("exit: {}\n{}\n{}", output.status,
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    fs::create_dir_all(log.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::write(&log, &details).map_err(|e| format!("无法保存更新日志：{e}"))?;
    if !output.status.success() {
        return Err(format!("版本更新失败。\n日志：{}\n{}", log.display(), String::from_utf8_lossy(&output.stderr)));
    }
    Ok(output.stdout)
}

fn resolve_releases(layout: &Layout, source: &Source) -> Result<Vec<Release>, String> {
    let args = ["resolve", source.platform.release_api(), source.platform.label(), source.branch.name()];
    serde_json::from_slice(&release_helper(layout, &args)?)
        .map_err(|error| format!("版本信息无效：{error}"))
}

fn prepare_binary(layout: &Layout, commit: &str, release: &Release) -> Result<std::path::PathBuf, String> {
    let root = layout.root.to_str().ok_or("安装目录不是有效的 UTF-8 路径")?;
    release_helper(layout, &["stage", root, commit, &release.package.to_string()])?;
    Ok(layout.root.join("runtime/release-update/GanganMouse.exe"))
}

fn install_binary(layout: &Layout, staged: &Path) -> Result<(), String> {
    let directory = layout.root.join("runtime/previous-executables");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let pending = directory.join(format!("{}-{unique}.pending.exe", std::process::id()));
    let previous = directory.join(format!("{}-{unique}.exe", std::process::id()));
    fs::copy(staged, &pending).map_err(|e| format!("无法准备新程序：{e}"))?;
    let target = layout.root.join("GanganMouse.exe");
    let existed = target.exists();
    let result = (|| {
        if existed { fs::rename(&target, &previous).map_err(|e| format!("无法保留当前程序：{e}"))?; }
        if let Err(error) = fs::rename(&pending, &target) {
            if existed { fs::rename(&previous, &target).map_err(|e| format!("无法恢复当前程序：{e}"))?; }
            return Err(format!("无法替换程序，当前版本已恢复：{error}"));
        }
        Ok(())
    })();
    if pending.exists() { let _ = fs::remove_file(pending); }
    if result.is_ok() {
        let mut old: Vec<_> = fs::read_dir(&directory).into_iter().flatten().filter_map(Result::ok)
            .map(|entry| entry.path()).filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "exe") && *path != previous).collect();
        old.sort_by_key(|path| std::cmp::Reverse(fs::metadata(path).and_then(|m| m.modified()).ok()));
        for path in old.into_iter().skip(if existed { 1 } else { 2 }) { let _ = fs::remove_file(path); }
    }
    result
}

pub fn sync(layout: &Layout) -> Result<Value, String> {
    let source = Source::load(&layout.root)?;
    let plan = find_update(layout, &source)?;
    if plan.available {
        install(layout, plan)
    } else {
        Ok(plan.record(vec![]))
    }
}

pub struct UpdatePlan {
    repository: String,
    branch: Branch,
    local_branch: String,
    before: String,
    after: String,
    baseline: String,
    release: Release,
    available: bool,
}

impl UpdatePlan {
    pub fn tag(&self) -> &str { &self.release.tag }

    fn record(&self, files: Vec<String>) -> Value {
        json!({"source":self.repository,"branch":self.branch.name(),"release":self.release.tag,
            "before":self.before,"after":self.after,"files":files,"restart_required":self.available})
    }
}

fn find_update(layout: &Layout, source: &Source) -> Result<UpdatePlan, String> {
    check_with(layout, source.platform.repository(), source.branch, |layout| resolve_releases(layout, source))
}

pub fn check(layout: &Layout, source: &Source) -> Result<Option<UpdatePlan>, String> {
    let plan = find_update(layout, source)?;
    Ok(plan.available.then_some(plan))
}

pub fn install(layout: &Layout, plan: UpdatePlan) -> Result<Value, String> {
    install_with(layout, &plan, |layout, commit, release| prepare_binary(layout, commit, release).map(Some))
}

fn fetch_commit(layout: &Layout, repository: &str, reference: &str) -> Result<String, String> {
    let mut args = vec![];
    if repository == Platform::Gitee.repository() {
        args.extend(["-c", "protocol.version=0", "-c", "credential.helper="]);
    }
    args.extend(["fetch", "--no-tags", "--", repository, reference]);
    git(layout, &args)?;
    git(layout, &["rev-parse", "FETCH_HEAD^{commit}"])
}

fn contains_commit(layout: &Layout, tip: &str, commit: &str) -> Result<bool, String> {
    git(layout, &["rev-list", "-1", &format!("{tip}..{commit}")]).map(|commits| commits.is_empty())
}

fn select_release(layout: &Layout, repository: &str, branch: Branch,
    resolve: impl FnOnce(&Layout) -> Result<Vec<Release>, String>) -> Result<(Release, String), String> {
    let name = branch.name();
    let tip = fetch_commit(layout, repository, &format!("refs/heads/{name}"))
        .map_err(|error| {
            if error.contains("couldn't find remote ref") {
                format!("所选更新平台尚未提供 {name} 分支。")
            } else {
                format!("无法获取 {name} 分支。\n{error}")
            }
        })?;
    let main = if branch == Branch::Dev {
        Some(fetch_commit(layout, repository, "refs/heads/main")?)
    } else {
        None
    };
    for release in resolve(layout)? {
        if Branch::ALL.into_iter().any(|other| other != branch && other.name() == release.target) {
            continue;
        }
        let tag = format!("refs/tags/{}", release.tag);
        git(layout, &["check-ref-format", &tag]).map_err(|_| "版本标签无效".to_string())?;
        let commit = fetch_commit(layout, repository, &tag)?;
        if !contains_commit(layout, &tip, &commit)? {
            continue;
        }
        // Gitee mirrors may store the commit SHA as the Release target.
        if let Some(main) = &main {
            if release.target != name && contains_commit(layout, main, &commit)? {
                continue;
            }
        }
        return Ok((release, commit));
    }
    Err(format!("所选更新平台的 {name} 分支暂无可安装的 Windows 版本。"))
}

fn local_revision(layout: &Layout, repository: &str) -> Result<(String, String), String> {
    let top = git(layout, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().map_err(|e| e.to_string())? != layout.root.canonicalize().map_err(|e| e.to_string())? {
        return Err("安装目录不是肝肝鼠源码仓库，无法自动更新。".into());
    }
    let origin = git(layout, &["remote", "get-url", "origin"])?;
    if !same_source(&origin, repository)
        && !Platform::ALL.into_iter().any(|platform| same_source(&origin, platform.repository())) {
        return Err("更新来源不匹配，需要本项目的 GitHub 或 Gitee 仓库。".into());
    }
    let branch = git(layout, &["symbolic-ref", "--short", "HEAD"])?;
    if !Branch::ALL.into_iter().any(|supported| supported.name() == branch) {
        return Err("当前不是本地 main 或 dev 分支，已取消更新。".into());
    }
    Ok((branch, git(layout, &["rev-parse", "HEAD"])?))
}

fn require_clean_source(layout: &Layout) -> Result<(), String> {
    if git(layout, &["status", "--porcelain"])?.is_empty() {
        Ok(())
    } else {
        Err("肝肝鼠目录存在本地修改，已取消更新。".into())
    }
}

fn installed_revision(layout: &Layout, before: &str) -> Result<String, String> {
    match fs::read_to_string(layout.root.join("runtime/gangan-core-revision")) {
        Ok(value) => Ok(value.trim().to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(before.into()),
        Err(error) => Err(error.to_string()),
    }
}

fn check_with(layout: &Layout, repository: &str, branch: Branch,
    resolve: impl FnOnce(&Layout) -> Result<Vec<Release>, String>) -> Result<UpdatePlan, String> {
    let (local_branch, before) = local_revision(layout, repository)?;
    let baseline = installed_revision(layout, &before)?;
    if ![40, 64].contains(&baseline.len()) || !baseline.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("任务版本记录无效，已取消更新。".into());
    }
    let (release, after) = select_release(layout, repository, branch, resolve)?;
    let available = if contains_commit(layout, &after, &before)? {
        before != after || baseline != after || !layout.root.join("GanganMouse.exe").is_file()
    } else if contains_commit(layout, &before, &after)? && contains_commit(layout, &baseline, &after)? {
        false
    } else {
        return Err("当前源码包含所选版本之外的提交，无法快进更新。".into());
    };
    if available {
        require_clean_source(layout)?;
        check_dependencies(layout, &before, &baseline, &after)?;
    }
    Ok(UpdatePlan { repository: repository.into(), branch, local_branch, before, after, baseline, release, available })
}

fn check_dependencies(layout: &Layout, before: &str, baseline: &str, after: &str) -> Result<(), String> {
    for base in [before, baseline] {
        for path in ["requirements.txt", "requirements-in.txt"] {
            if !git(layout, &["diff", base, after, "--", path])?.is_empty() {
                return Err("Python 依赖已变化，请解压新版基础包以使用对应的运行环境。".into());
            }
        }
    }
    Ok(())
}

fn install_with(layout: &Layout, plan: &UpdatePlan,
    prepare: impl FnOnce(&Layout, &str, &Release) -> Result<Option<std::path::PathBuf>, String>) -> Result<Value, String> {
    let UpdatePlan { repository, local_branch, before, after, baseline, release, .. } = plan;
    let verify_local = || {
        let (branch, head) = local_revision(layout, repository)?;
        if &branch != local_branch || &head != before || installed_revision(layout, before)? != *baseline {
            return Err("本地版本已变化，请重新检查更新。".into());
        }
        require_clean_source(layout)
    };
    verify_local()?;
    if !plan.available {
        return Ok(plan.record(vec![]));
    }
    let changes = runtime_changes(layout, baseline, after)?;
    let replace_binary = !layout.root.join("GanganMouse.exe").is_file() || baseline != after;
    let binary = if replace_binary { prepare(layout, after, release)? } else { None };
    verify_local()?;
    let changes = if binary.is_some() { runtime_changes(layout, baseline, after)? } else { changes };
    let files = git_bytes(layout, &["diff", "--name-only", "-z", before, after])?;
    let files: Vec<_> = files.split(|b| *b == 0).filter(|name| !name.is_empty()).map(|name| String::from_utf8_lossy(name).to_string()).collect();
    let state = layout.root.join("runtime");
    let marker = state.join("gangan-core-revision");
    fs::create_dir_all(&state).map_err(|e| e.to_string())?;
    let mut history = OpenOptions::new().create(true).append(true).open(state.join("update-history.jsonl")).map_err(|e| e.to_string())?;
    // Keep the installed version marker until both runtime and binary are installed.
    fs::write(&marker, baseline).map_err(|e| e.to_string())?;
    git(layout, &["merge", "--ff-only", after])?;
    install_core(layout, &changes)?;
    if let Some(binary) = binary {
        if let Err(error) = install_binary(layout, &binary) {
            for change in changes.iter().rev() { write_core(&layout.upstream, &change.name, &change.previous)?; }
            return Err(error);
        }
        let _ = fs::remove_file(binary);
    }
    fs::write(&marker, after).map_err(|e| format!("更新已完成，但任务版本记录失败：{e}"))?;
    let record = plan.record(files);
    writeln!(history, "{record}").map_err(|e| format!("更新已完成，但记录失败：{e}"))?;
    Ok(record)
}

pub fn revision(layout: &Layout) -> String {
    git(layout, &["rev-parse", "--short", "HEAD"]).unwrap_or_else(|_| "未知".into())
}

#[cfg(test)]
mod tests;
