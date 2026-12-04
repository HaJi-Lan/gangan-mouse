#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "update_paths.rs"]
mod paths;

#[cfg(windows)]
mod windows_updater {
    use crate::paths::{self, APP, STARTED_ENV, UPDATER};
    use std::{
        fs, io,
        os::windows::fs::MetadataExt,
        path::{Path, PathBuf},
        process::{Child, Command},
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, WaitForSingleObject},
        UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
    };

    fn wait_for_app(pid: u32, transaction: &Path) -> io::Result<()> {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = fs::write(transaction.join("ready"), b"").and_then(|()| {
            match unsafe { WaitForSingleObject(process, 120_000) } {
                WAIT_OBJECT_0 => Ok(()),
                _ => Err(io::Error::other("等待旧版程序退出失败")),
            }
        });
        unsafe { CloseHandle(process) };
        result
    }

    fn copy_data(from: &Path, to: &Path) -> io::Result<()> {
        let metadata = match fs::symlink_metadata(from) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(format!("无法迁移重解析点 {}", from.display())));
        }
        if metadata.is_dir() {
            fs::create_dir_all(to)?;
            for entry in fs::read_dir(from)? {
                let entry = entry?;
                copy_data(&entry.path(), &to.join(entry.file_name()))?;
            }
        } else {
            fs::create_dir_all(to.parent().unwrap())?;
            fs::copy(from, to)?;
        }
        Ok(())
    }

    fn preserve_data(root: &Path, staged: &Path) -> io::Result<()> {
        let config = root.join("config");
        for entry in fs::read_dir(config)? {
            let entry = entry?;
            if !entry.file_name().eq_ignore_ascii_case("template.json") {
                copy_data(&entry.path(), &staged.join("config").join(entry.file_name()))?;
            }
        }
        for name in ["log", "screenshots", "data", "runtime/app-settings.json",
            "runtime/update-history.jsonl", "runtime/update-source.json", "runtime/diagnostics"] {
            copy_data(&root.join(name), &staged.join(name))?;
        }
        Ok(())
    }

    fn launch(root: &Path, start_signal: Option<&Path>) -> io::Result<Child> {
        let mut command = Command::new(root.join(APP));
        command.current_dir(root).env_remove("OAS_DESKTOP_ROOT").env_remove(STARTED_ENV);
        if let Some(path) = start_signal {
            command.env(STARTED_ENV, path);
        }
        command.spawn()
    }

    fn launch_checked(root: &Path, signal: &Path) -> io::Result<()> {
        let mut child = launch(root, Some(signal))?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Err(io::Error::other(format!("新版程序退出：{status}"))),
                Err(error) => break Err(error),
                Ok(None) => {}
            }
            if signal.is_file() {
                return Ok(());
            }
            if Instant::now() > deadline {
                break Err(io::Error::other("等待新版程序启动超时"));
            }
            thread::sleep(Duration::from_millis(100));
        };
        let _ = child.kill();
        let _ = child.wait();
        result
    }

    fn activate(root: &Path, transaction: &Path, start: impl FnOnce(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
        let staged = transaction.join("next");
        let previous = transaction.join("previous");
        preserve_data(root, &staged)?;
        fs::rename(root, &previous)?;
        let activated = fs::rename(&staged, root);
        let result = match activated {
            Ok(()) => start(root, &transaction.join("started")),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            let rollback = (|| {
                if root.exists() {
                    fs::rename(root, &staged)?;
                }
                fs::rename(&previous, root)
            })();
            return match rollback {
                Ok(()) => Err(error),
                Err(restore) => Err(io::Error::other(format!(
                    "{error}\n恢复旧版失败：{restore}\n旧版位于 {}", previous.display()
                ))),
            };
        }
        // The new app can clean up the previous installation once we write finished.
        Ok(())
    }

    pub fn run() -> io::Result<()> {
        let mut args = std::env::args_os().skip(1);
        let root = args.next().map(PathBuf::from).ok_or_else(|| io::Error::other("请从软件内启动更新"))?;
        let pid = args.next().and_then(|value| value.to_str()?.parse().ok())
            .filter(|pid: &u32| *pid != 0).ok_or_else(|| io::Error::other("缺少主程序进程"))?;
        let transaction = paths::transaction(&root).ok_or_else(|| io::Error::other("无效的安装目录"))?;
        let helper = std::env::current_exe()?.canonicalize()?;
        if !root.is_absolute() || helper.file_name() != Some(UPDATER.as_ref())
            || helper.parent() != Some(transaction.canonicalize()?.as_path())
            || !root.join(APP).is_file() || !transaction.join("next").join(APP).is_file() {
            return Err(io::Error::other("更新文件布局无效"));
        }
        if let Err(error) = wait_for_app(pid, &transaction) {
            let _ = fs::remove_dir_all(transaction.join("next"));
            let _ = fs::write(transaction.join("finished"), b"");
            return Err(error);
        }
        let result = activate(&root, &transaction, launch_checked);
        if !transaction.join("previous").exists() || result.is_ok() {
            let _ = fs::remove_dir_all(transaction.join("next"));
            let _ = fs::write(transaction.join("finished"), b"");
        }
        if result.is_err() && !transaction.join("previous").exists() && root.join(APP).is_file() {
            let _ = launch(&root, None);
        }
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn upgrades_and_recovers_without_losing_settings_or_reverting_the_new_template() {
            let sandbox = std::env::temp_dir().join(format!("gangan-installer-test-{}", std::process::id()));
            let root = sandbox.join("app");
            let transaction = paths::transaction(&root).unwrap();
            let staged = transaction.join("next");
            for (base, version) in [(&root, "old"), (&staged, "new")] {
                fs::create_dir_all(base.join("config")).unwrap();
                fs::write(base.join(APP), version).unwrap();
                fs::write(base.join("config/template.json"), version).unwrap();
            }
            fs::write(root.join("config/account.json"), "personal").unwrap();
            let error = activate(&root, &transaction, |installed, _| {
                assert_eq!(fs::read_to_string(installed.join(APP))?, "new");
                Err(io::Error::other("cannot start new version"))
            }).unwrap_err();
            assert_eq!(error.to_string(), "cannot start new version");
            assert_eq!(fs::read_to_string(root.join(APP)).unwrap(), "old");
            assert_eq!(fs::read_to_string(root.join("config/account.json")).unwrap(), "personal");
            activate(&root, &transaction, |installed, _| {
                assert_eq!(fs::read_to_string(installed.join("config/template.json"))?, "new");
                assert_eq!(fs::read_to_string(installed.join("config/account.json"))?, "personal");
                Ok(())
            }).unwrap();
            assert_eq!(fs::read_to_string(transaction.join("previous").join(APP)).unwrap(), "old");
            fs::remove_dir_all(sandbox).unwrap();
        }
    }

    pub fn report(error: &io::Error) {
        let message: Vec<u16> = format!("肝肝鼠更新失败：{error}\0").encode_utf16().collect();
        let title: Vec<u16> = "肝肝鼠更新\0".encode_utf16().collect();
        unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
    }
}

#[cfg(windows)]
fn main() {
    if let Err(error) = windows_updater::run() {
        windows_updater::report(&error);
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("GanganMouseUpdater requires Windows");
    std::process::exit(1);
}
