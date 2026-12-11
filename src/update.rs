use crate::{layout::Layout, runtime::hide};
use serde_json::{json, Value};
use std::{fs::{self, OpenOptions}, io::Write, path::Path, process::Command};

mod source;
mod release;
pub(crate) use release::cleanup_finished;
use source::{Branch, GITHUB_REPOSITORY, GITEE_REPOSITORY};

pub const RELEASES_URL: &str = "https://github.com/HaJi-Lan/gangan-mouse/releases";
type Progress<'a> = dyn FnMut(&str, Option<u8>) + 'a;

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

fn install_core(layout: &Layout, changes: &[CoreChange], report: &mut Progress<'_>) -> Result<(), String> {
    let count = changes.len();
    let mut percent = 0;
    if count != 0 {
        report("正在同步任务文件…", Some(percent));
    }
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = write_core(&layout.upstream, &change.name, &change.next) {
            let mut failures = vec![];
            for applied in changes[..=index].iter().rev() {
                if let Err(e) = write_core(&layout.upstream, &applied.name, &applied.previous) { failures.push(e); }
            }
            return Err(if failures.is_empty() { error } else { format!("{error}；恢复任务文件失败：{}", failures.join("；")) });
        }
        let next = ((index + 1) * 100 / count) as u8;
        if next != percent {
            percent = next;
            report("正在同步任务文件…", Some(percent));
        }
    }
    Ok(())
}

pub fn sync(layout: &Layout) -> Result<Value, String> {
    let plan = plan_for(layout)?;
    install(layout, plan)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReleaseReason {
    DesktopProgram,
    Runtime,
    DesktopProgramAndRuntime,
}

impl ReleaseReason {
    fn description(self) -> &'static str {
        match self {
            Self::DesktopProgram => "此更新需要新版桌面程序。",
            Self::Runtime => "此更新涉及 Python 依赖或随包运行环境。",
            Self::DesktopProgramAndRuntime => "此更新涉及桌面程序和随包运行环境。",
        }
    }
}

pub struct UpdatePlan {
    repository: String,
    branch: Branch,
    local_branch: String,
    before: String,
    after: String,
    baseline: String,
    available: bool,
    release_reason: Option<ReleaseReason>,
    release: Option<release::Release>,
    release_error: Option<String>,
}

impl UpdatePlan {
    pub fn label(&self) -> &str {
        &self.after[..8]
    }

    pub fn release_reason(&self) -> Option<&'static str> {
        self.release_reason.map(ReleaseReason::description)
    }

    pub fn release_package(&self) -> Option<(&str, u64)> {
        self.release.as_ref().map(|release| (release.tag.as_str(), release.size))
    }

    pub fn release_error(&self) -> Option<&str> {
        self.release_error.as_deref()
    }

    fn verify_local(&self, layout: &Layout) -> Result<(), String> {
        let (branch, head) = local_revision(layout, &self.repository)?;
        if branch != self.local_branch || head != self.before || installed_revision(layout, &head)? != self.baseline {
            return Err("本地版本已变化，请重新检查更新。".into());
        }
        Ok(())
    }

    fn record(&self, files: Vec<String>) -> Value {
        json!({"source":self.repository,"branch":self.branch.name(),"release":null,
            "before":self.before,"after":self.after,"files":files,"restart_required":self.available})
    }
}

pub fn check(layout: &Layout) -> Result<Option<UpdatePlan>, String> {
    let plan = plan_for(layout)?;
    Ok(plan.available.then_some(plan))
}

fn plan_for(layout: &Layout) -> Result<UpdatePlan, String> {
    let mut plan = check_git_with(layout, GITHUB_REPOSITORY, Branch::Main)?;
    if plan.release_reason.is_some() {
        match release::resolve(layout, &plan) {
            Ok(release) => plan.release = Some(release),
            Err(error) => plan.release_error = Some(error),
        }
    }
    Ok(plan)
}

fn fetch_commit(layout: &Layout, repository: &str, reference: &str) -> Result<String, String> {
    let repositories = fetch_repositories(repository);
    let mut errors = Vec::new();
    for candidate in repositories {
        match git(layout, &["fetch", "--no-tags", "--", &candidate, reference]) {
            Ok(_) => return git(layout, &["rev-parse", "FETCH_HEAD^{commit}"]),
            Err(error) => errors.push(format!("{candidate}: {error}")),
        }
    }
    Err(format!("鏃犳硶浠庢墍鏈夋洿鏂版簮鑾峰彇鎻愪氦銆俓n{}", errors.join("\n")))
}

fn fetch_repositories(repository: &str) -> Vec<String> {
    if !same_source(repository, GITHUB_REPOSITORY) {
        return vec![repository.to_owned()];
    }

    let github_url = repository.strip_suffix(".git").unwrap_or(repository);
    let mut repositories = vec![repository.to_owned(), GITEE_REPOSITORY.to_owned()];
    repositories.extend(["gh-proxy.com", "gh-proxy.org", "ghfast.top"]
        .into_iter()
        .map(|host| format!("https://{host}/{github_url}")));
    repositories
}

fn contains_commit(layout: &Layout, tip: &str, commit: &str) -> Result<bool, String> {
    git(layout, &["rev-list", "-1", &format!("{tip}..{commit}")]).map(|commits| commits.is_empty())
}

fn fetch_branch(layout: &Layout, repository: &str, branch: Branch) -> Result<String, String> {
    let name = branch.name();
    fetch_commit(layout, repository, &format!("refs/heads/{name}"))
        .map_err(|error| {
            if error.contains("couldn't find remote ref") {
                format!("所选更新平台尚未提供 {name} 分支。")
            } else {
                format!("无法获取 {name} 分支。\n{error}")
            }
        })
}

fn local_revision(layout: &Layout, repository: &str) -> Result<(String, String), String> {
    let top = git(layout, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().map_err(|e| e.to_string())? != layout.root.canonicalize().map_err(|e| e.to_string())? {
        return Err("安装目录不是肝肝鼠源码仓库，无法自动更新。".into());
    }
    let origin = git(layout, &["remote", "get-url", "origin"])?;
    if !same_source(&origin, repository)
        && ![GITHUB_REPOSITORY, GITEE_REPOSITORY].into_iter().any(|allowed| same_source(&origin, allowed)) {
        return Err("更新来源不匹配，需要本项目的 GitHub 或 Gitee 仓库。".into());
    }
    let branch = git(layout, &["symbolic-ref", "--short", "HEAD"])?;
    if !Branch::ALL.into_iter().any(|supported| supported.name() == branch) {
        return Err("当前不是本地 main 或 dev 分支，已取消更新。".into());
    }
    Ok((branch, git(layout, &["rev-parse", "HEAD"])?))
}

fn installed_revision(layout: &Layout, before: &str) -> Result<String, String> {
    match fs::read_to_string(layout.root.join("runtime/gangan-core-revision")) {
        Ok(value) => Ok(value.trim().to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(before.into()),
        Err(error) => Err(error.to_string()),
    }
}

fn check_git_with(layout: &Layout, repository: &str, branch: Branch) -> Result<UpdatePlan, String> {
    let (local_branch, before) = local_revision(layout, repository)?;
    let baseline = installed_revision(layout, &before)?;
    if ![40, 64].contains(&baseline.len()) || !baseline.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("任务版本记录无效，已取消更新。".into());
    }
    let after = fetch_branch(layout, repository, branch)?;
    let missing_executable = !layout.root.join(crate::update_paths::APP).is_file();
    let available = if contains_commit(layout, &after, &before)? && contains_commit(layout, &after, &baseline)? {
        before != after || baseline != after || missing_executable
    } else if contains_commit(layout, &before, &after)? && contains_commit(layout, &baseline, &after)? {
        false
    } else {
        return Err("当前源码包含所选版本之外的提交，无法快进更新。".into());
    };

    let mut release_reason = None;
    if available {
        // The source checkout can be ahead of the installed program and Python environment.
        let desktop = missing_executable || files_changed(layout, &baseline, &after, &[
            "src", "build.rs", "Cargo.toml", "Cargo.lock", ".cargo", "rust-toolchain", "rust-toolchain.toml",
            "assets/app.ico", "assets/app-icon.rgba", "assets/task-catalog.json",
        ])?;
        let runtime_paths = [
            "requirements.txt", "requirements-in.txt", "toolkit", ":(glob)**/*.dll",
        ];
        let runtime = files_changed(layout, &baseline, &after, &runtime_paths)?
            || (baseline != before && files_changed(layout, &before, &after, &runtime_paths)?);
        release_reason = match (desktop, runtime) {
            (true, false) => Some(ReleaseReason::DesktopProgram),
            (false, true) => Some(ReleaseReason::Runtime),
            (true, true) => Some(ReleaseReason::DesktopProgramAndRuntime),
            (false, false) => None,
        };
    }
    Ok(UpdatePlan { repository: repository.into(), branch, local_branch, before, after, baseline,
        available, release_reason, release: None, release_error: None })
}

fn files_changed(layout: &Layout, base: &str, after: &str, paths: &[&str]) -> Result<bool, String> {
    let mut args = vec!["diff", "--no-renames", "--name-only", base, after, "--"];
    args.extend_from_slice(paths);
    git_bytes(layout, &args).map(|files| !files.is_empty())
}

pub fn install(layout: &Layout, plan: UpdatePlan) -> Result<Value, String> {
    install_with_progress(layout, plan, &mut |_, _| {})
}

pub fn install_with_progress(layout: &Layout, plan: UpdatePlan, report: &mut Progress<'_>) -> Result<Value, String> {
    report("正在核对本地版本…", None);
    if let Some(release) = &plan.release {
        return release::handoff(layout, &plan, release, report);
    }
    if let Some(reason) = plan.release_reason() {
        if let Some(error) = plan.release_error() {
            return Err(format!("{reason} {error} {RELEASES_URL}"));
        }
        return Err(format!("{reason} 请下载包含此更新的 Windows 基础包。{RELEASES_URL}"));
    }
    let UpdatePlan { before, after, baseline, .. } = &plan;
    plan.verify_local(layout)?;
    if !plan.available {
        return Ok(plan.record(vec![]));
    }
    report("正在准备更新文件…", None);
    let changes = runtime_changes(layout, baseline, after)?;
    let files = git_bytes(layout, &["diff", "--name-only", "-z", before, after])?;
    let files: Vec<_> = files.split(|b| *b == 0).filter(|name| !name.is_empty()).map(|name| String::from_utf8_lossy(name).to_string()).collect();
    let state = layout.root.join("runtime");
    let marker = state.join("gangan-core-revision");
    fs::create_dir_all(&state).map_err(|e| e.to_string())?;
    let mut history = OpenOptions::new().create(true).append(true).open(state.join("update-history.jsonl")).map_err(|e| e.to_string())?;
    // Keep the prior runtime revision available if synchronization needs to be retried.
    let write_revision = |revision: &str| {
        crate::native::config_file::replace(&marker, revision.as_bytes()).map_err(|e| e.to_string())
    };
    write_revision(baseline)?;
    report("正在应用 Git 提交…", None);
    git(layout, &["merge", "--ff-only", "--no-overwrite-ignore", after])
        .map_err(|error| format!("无法应用 Git 更新，请检查本地修改或冲突。\n{error}"))?;
    install_core(layout, &changes, report)?;
    report("正在保存更新记录…", None);
    write_revision(after).map_err(|e| format!("更新已完成，但任务版本记录失败：{e}"))?;
    let record = plan.record(files);
    writeln!(history, "{record}").map_err(|e| format!("更新已完成，但记录失败：{e}"))?;
    Ok(record)
}

pub fn revision(layout: &Layout) -> String {
    git(layout, &["rev-parse", "--short", "HEAD"]).unwrap_or_else(|_| "未知".into())
}

#[cfg(test)]
mod tests;
