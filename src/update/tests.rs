use super::*;
use std::{path::PathBuf, sync::atomic::{AtomicU64, Ordering}};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture { directory: PathBuf, seed: PathBuf, layout: Layout, source: String }

impl Fixture {
    fn run(dir: &Path, args: &[&str]) -> String {
        let output = hide(&mut Command::new("git")).args(args).current_dir(dir).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().into()
    }
    fn commit(dir: &Path) {
        Self::run(dir, &["add", "."]);
        Self::run(dir, &["-c", "user.name=Gangan test", "-c", "user.email=test@example.invalid", "commit", "-m", "fixture"]);
    }
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("gangan-update-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let seed = directory.join("seed");
        fs::create_dir_all(&seed).unwrap();
        Self::run(&seed, &["init", "-b", "main"]);
        for (name, content) in [("requirements.txt", "base\n"), ("script.py", "original\n"),
            ("tasks/existing.py", "original task\n"), ("bridge/worker.py", "original bridge\n"),
            ("src/main.rs", "fn main() {}\n"), (".gitignore", "runtime/\nconfig/\n.build-tools/\n*.exe\n")] {
            let path = seed.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        Self::commit(&seed);
        Self::run(&directory, &["clone", seed.to_str().unwrap(), "app"]);
        let root = directory.join("app");
        fs::write(root.join("GanganMouse.exe"), b"installed program").unwrap();
        let upstream = root.join("runtime/upstream");
        for name in ["script.py", "tasks/existing.py"] {
            let target = upstream.join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(seed.join(name), target).unwrap();
        }
        for (name, content) in [("config/account.json", "private config"), ("log/old.txt", "private log"),
            ("toolkit/python.exe", "python fixture"), (".git/config", "old OAS origin fixture")] {
            let target = upstream.join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, content).unwrap();
        }
        let source = Self::run(&root, &["remote", "get-url", "origin"]);
        let layout = Layout { root, upstream, python: PathBuf::new(), bridge: PathBuf::new() };
        Self { directory, seed, layout, source }
    }
    fn advance(&self, files: &[(&str, &[u8])]) {
        for (name, data) in files {
            let path = self.seed.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        Self::commit(&self.seed);
    }
    fn check(&self, branch: Branch) -> Result<UpdatePlan, String> {
        check_git_with(&self.layout, &self.source, branch)
    }

    fn update(&self) -> Result<Value, String> {
        install(&self.layout, self.check(Branch::Main)?)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.directory); }
}

#[test]
fn removes_the_completed_update_directory_but_preserves_a_pending_rollback() {
    let f = Fixture::new();
    let transaction = crate::update_paths::transaction(&f.layout.root).unwrap();
    let backup = transaction.join("previous/GanganMouse.exe");
    fs::create_dir_all(backup.parent().unwrap()).unwrap();
    fs::write(&backup, b"previous program").unwrap();
    fs::write(transaction.join(crate::update_paths::UPDATER), b"update helper").unwrap();
    fs::write(transaction.join("started"), b"").unwrap();

    cleanup_finished(&f.layout.root, false).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), b"previous program");

    fs::write(transaction.join("finished"), b"").unwrap();
    cleanup_finished(&f.layout.root, true).unwrap();
    assert!(!transaction.exists());
    assert_eq!(fs::read(f.layout.root.join(crate::update_paths::APP)).unwrap(), b"installed program");
}

#[test]
fn updates_app_bridge_and_runtime_core_preserving_user_data_and_old_git() {
    let f = Fixture::new();
    f.advance(&[("script.py", b"updated script\n"), ("bridge/worker.py", b"updated bridge\n"),
        ("assets/new.png", &[0, 255, 13, 10, 42])]);
    let result = f.update().unwrap();
    assert_eq!(result["source"], f.source);
    assert_eq!(result["branch"], "main");
    assert_eq!(result["restart_required"], true);
    assert_ne!(result["before"], result["after"]);
    assert_eq!(fs::read_to_string(f.layout.root.join("bridge/worker.py")).unwrap().trim(), "updated bridge");
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"updated script\n");
    assert_eq!(fs::read(f.layout.upstream.join("assets/new.png")).unwrap(), [0, 255, 13, 10, 42]);
    for (name, data) in [("config/account.json", "private config"), ("log/old.txt", "private log"),
        ("toolkit/python.exe", "python fixture"), (".git/config", "old OAS origin fixture")] {
        assert_eq!(fs::read_to_string(f.layout.upstream.join(name)).unwrap(), data);
    }
    let record: Value = serde_json::from_str(&fs::read_to_string(f.layout.root.join("runtime/update-history.jsonl")).unwrap()).unwrap();
    assert_eq!(record, result);
    assert!(git(&f.layout, &["status", "--porcelain"]).unwrap().is_empty());
}

#[test]
fn source_edits_are_never_overwritten() {
    let f = Fixture::new();
    fs::write(f.layout.root.join("script.py"), "local edit").unwrap();
    f.advance(&[("script.py", b"remote change\n")]);
    assert!(f.update().unwrap_err().contains("本地修改"));
    assert_eq!(fs::read_to_string(f.layout.root.join("script.py")).unwrap(), "local edit");
}

#[test]
fn runtime_edits_cancel_update_before_changing_source() {
    let f = Fixture::new();
    let before = revision(&f.layout);
    fs::write(f.layout.upstream.join("script.py"), "runtime local edit").unwrap();
    f.advance(&[("script.py", b"remote change\n")]);
    assert!(f.update().unwrap_err().contains("任务文件存在本地修改"));
    assert_eq!(revision(&f.layout), before);
    assert_eq!(fs::read_to_string(f.layout.upstream.join("script.py")).unwrap(), "runtime local edit");
}

#[test]
fn packaged_runtime_changes_require_a_new_release() {
    for path in ["requirements.txt", "requirements-in.txt", "toolkit/settings.txt", "WebView2Loader.dll"] {
        let f = Fixture::new();
        let before = revision(&f.layout);
        f.advance(&[(path, b"updated runtime\n")]);
        let plan = f.check(Branch::Main).unwrap();
        assert!(plan.available);
        assert_eq!(plan.release_reason, Some(ReleaseReason::Runtime), "{path}");
        let error = install(&f.layout, plan).unwrap_err();
        assert!(error.contains(RELEASES_URL));
        assert_eq!(revision(&f.layout), before);
        assert!(!f.layout.root.join("runtime/gangan-core-revision").exists());
    }
}

#[test]
fn local_commits_are_never_rebased_or_reset() {
    let f = Fixture::new();
    fs::write(f.layout.root.join("local.txt"), "local commit").unwrap();
    Fixture::commit(&f.layout.root);
    let before = revision(&f.layout);
    f.advance(&[("script.py", b"remote change\n")]);
    assert!(f.update().unwrap_err().contains("所选版本之外"));
    assert_eq!(revision(&f.layout), before);
}

#[test]
fn wrong_remote_is_rejected_before_fetch() {
    let f = Fixture::new();
    Fixture::run(&f.layout.root, &["remote", "set-url", "origin", "https://gitcode.com/OnmyojiAutoScript/OnmyojiAutoScript"]);
    assert!(f.update().unwrap_err().contains("更新来源不匹配"));
}

#[test]
fn unsupported_local_branch_is_not_updated() {
    let f = Fixture::new();
    Fixture::run(&f.layout.root, &["checkout", "-b", "work"]);
    assert!(f.update().unwrap_err().contains("不是本地 main 或 dev"));
}

#[test]
fn source_already_at_script_update_can_finish_runtime_sync() {
    let f = Fixture::new();
    let before = git(&f.layout, &["rev-parse", "HEAD"]).unwrap();
    let marker = f.layout.root.join("runtime/gangan-core-revision");
    fs::write(&marker, &before).unwrap();
    f.advance(&[("script.py", b"updated script\n")]);
    let after = fetch_branch(&f.layout, &f.source, Branch::Main).unwrap();
    git(&f.layout, &["merge", "--ff-only", &after]).unwrap();

    let result = f.update().unwrap();
    assert_eq!(result["after"], after);
    assert_eq!(result["restart_required"], true);
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"updated script\n");
    assert_eq!(fs::read_to_string(marker).unwrap(), after);
}

#[test]
fn deletes_managed_task_files_without_deleting_user_files() {
    let f = Fixture::new();
    fs::remove_file(f.seed.join("tasks/existing.py")).unwrap();
    Fixture::commit(&f.seed);
    f.update().unwrap();
    assert!(!f.layout.upstream.join("tasks/existing.py").exists());
    assert!(f.layout.upstream.join("config/account.json").is_file());
}

#[test]
fn source_layout_updates_without_a_second_runtime_checkout() {
    let mut f = Fixture::new();
    f.layout.upstream = f.layout.root.clone();
    f.advance(&[("script.py", b"updated source layout\n")]);
    f.update().unwrap();
    assert_eq!(fs::read_to_string(f.layout.root.join("script.py")).unwrap().trim(), "updated source layout");
}

#[test]
fn latest_version_does_not_request_restart() {
    let f = Fixture::new();
    assert!(!f.check(Branch::Main).unwrap().available);
    let result = f.update().unwrap();
    assert_eq!(result["before"], result["after"]);
    assert_eq!(result["restart_required"], false);
    assert_eq!(fs::read(f.layout.root.join("GanganMouse.exe")).unwrap(), b"installed program");
}

#[test]
fn git_updates_untagged_commits_and_preserves_unrelated_local_edits() {
    let f = Fixture::new();
    fs::write(f.layout.root.join("bridge/worker.py"), b"local bridge").unwrap();
    Fixture::run(&f.seed, &["tag", "V-test"]);
    f.advance(&[("script.py", b"untagged task change\n")]);
    let plan = f.check(Branch::Main).unwrap();
    assert!(plan.available && plan.release_reason().is_none());
    let after = Fixture::run(&f.seed, &["rev-parse", "HEAD"]);
    assert_eq!(plan.after, after);
    f.advance(&[("src/main.rs", b"fn main() { /* later commit */ }\n")]);
    let result = install(&f.layout, plan).unwrap();
    assert_eq!(result["after"], after);
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"untagged task change\n");
    assert_eq!(fs::read(f.layout.root.join("bridge/worker.py")).unwrap(), b"local bridge");
    let new_plan = f.check(Branch::Main).unwrap();
    assert_eq!(new_plan.release_reason, Some(ReleaseReason::DesktopProgram));
    assert!(install(&f.layout, new_plan).unwrap_err().contains(RELEASES_URL));
    assert_eq!(git(&f.layout, &["rev-parse", "HEAD"]).unwrap(), after);
    assert_eq!(fs::read_to_string(f.layout.root.join("runtime/gangan-core-revision")).unwrap(), after);
}

#[test]
fn checks_github_main_ignoring_previous_update_source_settings() {
    let f = Fixture::new();
    fs::write(f.layout.root.join("runtime/update-source.json"), r#"{"platform":"gitee","branch":"dev"}"#).unwrap();
    Fixture::run(&f.layout.root, &["remote", "set-url", "origin", GITEE_REPOSITORY]);
    Fixture::run(&f.layout.root, &["config", "--local", &format!("url.{}.insteadOf", f.source), GITHUB_REPOSITORY]);
    f.advance(&[("script.py", b"from main\n")]);
    let main = Fixture::run(&f.seed, &["rev-parse", "HEAD"]);
    Fixture::run(&f.seed, &["checkout", "-b", "dev"]);
    f.advance(&[("script.py", b"from dev\n")]);
    let plan = check(&f.layout).unwrap().unwrap();
    assert_eq!(plan.repository, GITHUB_REPOSITORY);
    assert_eq!(plan.branch.name(), "main");
    assert_eq!(plan.after, main);
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"original\n");
    let mut progress = Vec::new();
    install_with_progress(&f.layout, plan, &mut |message, percent| progress.push((message.to_owned(), percent))).unwrap();
    assert!(progress.iter().any(|(message, _)| message.contains("Git 提交")));
    assert!(progress.iter().any(|(_, percent)| *percent == Some(100)));
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"from main\n");
}

#[test]
fn github_fetch_tries_the_official_mirror_then_acceleration_proxies_in_order() {
    assert_eq!(fetch_repositories(GITHUB_REPOSITORY), [
        GITHUB_REPOSITORY,
        GITEE_REPOSITORY,
        "https://gh-proxy.com/https://github.com/HaJi-Lan/gangan-mouse",
        "https://gh-proxy.org/https://github.com/HaJi-Lan/gangan-mouse",
        "https://ghfast.top/https://github.com/HaJi-Lan/gangan-mouse",
    ]);
}

#[test]
fn custom_fetch_sources_do_not_use_github_proxies() {
    assert_eq!(fetch_repositories("../local/fixture.git"), ["../local/fixture.git"]);
}

#[test]
fn checks_dev_branch_without_changing_origin_or_installing() {
    let f = Fixture::new();
    assert!(f.check(Branch::Dev).err().unwrap().contains("尚未提供 dev"));
    Fixture::run(&f.seed, &["checkout", "-b", "dev"]);
    f.advance(&[("script.py", b"dev source\n")]);
    let plan = f.check(Branch::Dev).unwrap();
    assert_eq!(plan.label(), &Fixture::run(&f.seed, &["rev-parse", "HEAD"])[..8]);
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"original\n");
    f.advance(&[("script.py", b"later dev source\n")]);
    let result = install(&f.layout, plan).unwrap();
    assert_eq!(result["branch"], "dev");
    assert_eq!(git(&f.layout, &["remote", "get-url", "origin"]).unwrap(), f.source);
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"dev source\n");
}

#[test]
fn installed_baseline_still_flags_desktop_and_runtime_changes_after_source_fast_forward() {
    let f = Fixture::new();
    let before = git(&f.layout, &["rev-parse", "HEAD"]).unwrap();
    let marker = f.layout.root.join("runtime/gangan-core-revision");
    fs::write(&marker, &before).unwrap();
    f.advance(&[("assets/task-catalog.json", b"{}\n"), ("requirements.txt", b"new dependency\n"),
        ("script.py", b"updated script\n")]);
    let after = fetch_branch(&f.layout, &f.source, Branch::Main).unwrap();
    git(&f.layout, &["merge", "--ff-only", &after]).unwrap();
    let plan = f.check(Branch::Main).unwrap();
    assert!(plan.available);
    assert_eq!(plan.release_reason, Some(ReleaseReason::DesktopProgramAndRuntime));
    assert!(install(&f.layout, plan).unwrap_err().contains(RELEASES_URL));
    assert_eq!(git(&f.layout, &["rev-parse", "HEAD"]).unwrap(), after);
    assert_eq!(fs::read_to_string(&marker).unwrap(), before);
    assert_eq!(fs::read(f.layout.upstream.join("script.py")).unwrap(), b"original\n");
}
