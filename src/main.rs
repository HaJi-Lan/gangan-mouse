#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod layout;
mod app_settings;
mod instance;
mod help;
mod editor;
mod execution;
mod execution_preview;
#[cfg(windows)]
mod annotator;
mod ui;
mod runtime;
mod task_catalog;
mod task_worker;
mod native;
#[cfg(windows)]
mod mouse_sync;
mod update;
mod update_paths;

use eframe::egui;
use layout::Layout;
use runtime::Worker;
use serde_json::{json, Value};
use std::{collections::{HashMap, VecDeque}, time::{Duration, Instant}};

struct LogLine {
    config: String,
    text: String,
    warning: bool,
}

struct Desktop {
    worker: Worker,
    revision: String,
    online: bool,
    updating: bool,
    app_settings: app_settings::AppSettings,
    capture_backend_draft: Option<app_settings::CaptureBackend>,
    show_update: bool,
    update_status: ui::UpdateStatus,
    update_root: std::path::PathBuf,
    restart_required: bool,
    deleting: bool,
    config_name_dialog: Option<ui::ConfigNameDialog>,
    message: String,
    error: Option<String>,
    configs: Vec<String>,
    selected: String,
    task: String,
    menu: Value,
    translations: Value,
    groups: Value,
    editor: editor::Editor,
    pending_action: Option<String>,
    show_help: bool,
    workspace_tab: ui::WorkspaceTab,
    errors_only: bool,
    follow_logs: bool,
    icon: egui::TextureHandle,
    states: HashMap<String, i64>,
    logs: VecDeque<LogLine>,
    task_switches: HashMap<String, HashMap<String, bool>>,
    executions: HashMap<String, execution::Execution>,
    preview: execution_preview::Preview,
    #[cfg(windows)]
    annotator: annotator::Annotator,
    desktop_targets: HashMap<String, String>,
    desktop_windows: Option<(String, Vec<ui::DesktopWindow>)>,
    window_page_config: String,
    window_preview_target: Option<String>,
    arrangement: ui::window_arrangement::Arrangement,
    arrangement_requested: bool,
    #[cfg(windows)]
    mouse_sync: Option<mouse_sync::MouseSync>,
    #[cfg(windows)]
    mouse_sync_selection: ui::window_arrangement::MouseSyncSelection,
    show_all_logs: bool,
}

impl Desktop {
    fn new(cc: &eframe::CreationContext<'_>, layout: Layout) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(data) = std::fs::read("C:/Windows/Fonts/msyh.ttc") {
            fonts.font_data.insert("chinese".into(), egui::FontData::from_owned(data));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "chinese".into());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("chinese".into());
        }
        cc.egui_ctx.set_fonts(fonts);
        ui::theme(&cc.egui_ctx);
        let mut style = (*cc.egui_ctx.style_of(egui::Theme::Light)).clone();
        style.spacing.item_spacing = egui::vec2(7.0, 4.0);
        style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        cc.egui_ctx.set_style_of(egui::Theme::Light, style);
        let app_settings = app_settings::AppSettings::load(&layout.root);
        let settings_error = app_settings.as_ref().err().cloned();
        Self {
            app_settings: app_settings.unwrap_or_default(), capture_backend_draft: None,
            update_root: layout.root.clone(), show_update: false,
            update_status: ui::UpdateStatus::Idle,
            revision: update::revision(&layout), worker: Worker::new(layout, true), online: false,
            updating: false, message: "正在初始化任务运行环境…".into(),
            restart_required: false,
            deleting: false,
            config_name_dialog: None,
            error: settings_error,
            configs: vec![], selected: String::new(), task: "Script".into(), menu: Value::Null,
            translations: Value::Null, groups: Value::Null, editor: editor::Editor::default(),
            pending_action: None, show_help: true, workspace_tab: ui::WorkspaceTab::Settings,
            errors_only: false, follow_logs: true,
            icon: cc.egui_ctx.load_texture("app", egui::ColorImage::from_rgba_unmultiplied([128, 128], include_bytes!("../assets/app-icon.rgba")), egui::TextureOptions::LINEAR),
            states: HashMap::new(), logs: VecDeque::new(), show_all_logs: false,
            task_switches: HashMap::new(), executions: HashMap::new(),
            preview: execution_preview::Preview::default(),
            #[cfg(windows)]
            annotator: Default::default(),
            desktop_targets: HashMap::new(), desktop_windows: None,
            window_page_config: String::new(), window_preview_target: None,
            arrangement: Default::default(), arrangement_requested: false,
            #[cfg(windows)]
            mouse_sync: None,
            #[cfg(windows)]
            mouse_sync_selection: Default::default(),
        }
    }
    fn label(&self, key: &str) -> String {
        self.translations.get(key).and_then(Value::as_str).unwrap_or(key).to_string()
    }
    fn schema(&self) {
        if !self.selected.is_empty() {
            self.worker.request(json!({"command":"schema","config":self.selected,"task":self.task}));
        }
    }
    fn log(&mut self, config: String, text: String) {
        let lower = text.to_lowercase();
        let warning = lower.contains("error") || lower.contains("warning")
            || text.contains("失败") || text.contains("异常");
        let text = if config.is_empty() { text } else { format!("[{config}] {text}") };
        self.logs.push_back(LogLine { config, text, warning });
        while self.logs.len() > 1500 { self.logs.pop_front(); }
    }
    fn receive(&mut self, ctx: &egui::Context) {
        for _ in 0..500 {
            let Ok(event) = self.worker.events.try_recv() else { break; };
            match event["event"].as_str().unwrap_or("") {
                "ready" => {
                    let mut installed_release = false;
                    if let (Some(signal), Some(transaction)) = (
                        std::env::var_os(update_paths::STARTED_ENV), update_paths::transaction(&self.update_root),
                    ) {
                        let expected = transaction.join("started");
                        if std::path::Path::new(&signal) == expected && !expected.exists() {
                            installed_release = std::fs::write(expected, b"").is_ok();
                        }
                    }
                    self.pending_action = None;
                    self.task_switches.clear();
                    self.desktop_targets.clear();
                    self.desktop_windows = None;
                    self.window_page_config.clear();
                    self.window_preview_target = None;
                    self.arrangement = Default::default();
                    self.arrangement_requested = false;
                    #[cfg(windows)]
                    {
                        self.mouse_sync = None;
                        self.mouse_sync_selection = Default::default();
                    }
                    let completing_update = self.updating;
                    self.online = true;
                    self.updating = false;
                    if self.restart_required { self.message = "肝肝鼠更新完成，请关闭并重新打开软件。".into(); }
                    else if !completing_update { self.message = "运行环境已连接".into(); }
                    if installed_release {
                        self.message = "肝肝鼠更新完成。".into();
                        self.update_status = ui::UpdateStatus::Complete(self.message.clone());
                        self.show_update = true;
                    }
                    self.worker.request(json!({"command":"hello"}));
                    let _ = self.worker.tx.send(runtime::Work::CleanupUpdate { wait_for_updater: installed_release });
                }
                "log" => self.log(event["config"].as_str().unwrap_or("").into(), event["text"].as_str().unwrap_or("").into()),
                "state" => {
                    let name = event["config"].as_str().unwrap_or("").to_string();
                    let state = event["state"].as_i64().unwrap_or(0);
                    if state == 0 { self.executions.remove(&name); }
                    self.states.insert(name, state);
                }
                "task" => {
                    let name = event["config"].as_str().unwrap_or("").to_string();
                    self.executions.entry(name.clone()).or_default().apply(&event["data"]);
                    if let Some(state) = event["data"]["state"].as_i64() {
                        if state == 0 { self.executions.remove(&name); }
                        self.states.insert(name, state);
                    }
                }
                "fatal" => {
                    #[cfg(windows)]
                    { self.mouse_sync = None; }
                    self.online = false; self.updating = false; self.deleting = false; self.pending_action = None; self.editor.cancel(); self.states.clear(); self.executions.clear(); self.error = Some(event["error"].as_str().unwrap_or("运行环境退出").into());
                }
                "error" => { self.pending_action = None; self.editor.cancel(); self.updating = false; self.error = Some(event["error"].as_str().unwrap_or("操作失败").into()); }
                "update_progress" if self.updating => {
                    if let Some(message) = event["message"].as_str() {
                        self.update_status = ui::UpdateStatus::Installing {
                            message: message.into(),
                            percent: event["percent"].as_u64().and_then(|value| u8::try_from(value).ok()),
                        };
                    }
                }
                "update_failed" => {
                    let error = event["error"].as_str().unwrap_or("更新失败。");
                    self.message = "更新失败".into();
                    self.update_status = ui::UpdateStatus::Checked(Err(error.into()));
                }
                "updated" => {
                    self.states.clear(); self.executions.clear();
                    self.restart_required |= event["data"]["restart_required"] == true;
                    self.message = if self.restart_required { "肝肝鼠更新完成，请关闭并重新打开软件。" } else { "肝肝鼠已是最新版本。" }.into();
                    self.update_status = ui::UpdateStatus::Complete(self.message.clone());
                    self.revision = event["data"]["after"].as_str().unwrap_or("").chars().take(8).collect();
                    self.log(String::new(), format!("更新完成：{}", event["data"]));
                }
                "update_handoff" => {
                    self.message = "基础包校验通过，正在重启并安装更新…".into();
                    self.updating = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                "preview_target" => self.preview.receive(&event),
                "response" => {
                    if event["command"] == "preview" {
                        self.preview.receive(&event);
                        continue;
                    }
                    if event["ok"] == true {
                        if let (Some(config), Some(switches)) = (event["data"]["config"].as_str(), event["data"]["task_switches"].as_object()) {
                            self.task_switches.insert(config.into(), switches.iter().filter_map(|(task, value)| value.as_bool().map(|v| (task.clone(), v))).collect());
                            if event["data"]["desktop_enabled"] == true {
                                let target = event["data"]["window_target"].as_str().unwrap_or("");
                                self.desktop_targets.insert(config.into(), target.into());
                            } else {
                                self.desktop_targets.remove(config);
                            }
                        }
                    }
                    if self.editor.acknowledge(event["id"].as_str(), event["ok"] == true) {
                        if event["ok"] == true {
                            let data = &event["data"];
                            if data["config"] == self.selected && data["task"] == "Script"
                                && self.states.get(&self.selected).copied().unwrap_or(0) == 0
                            {
                                self.preview.reset_target();
                            }
                            if data["config"] == self.selected && data["task"] == self.task { self.groups = data["groups"].clone(); }
                            self.message = format!("已保存 {} 项修改", self.editor.saved);
                            self.send_next_save();
                            if !self.editor.busy() { self.groups = Value::Null; self.schema(); }
                        } else {
                            self.message = format!("已保存 {} 项，其余修改仍保留", self.editor.saved);
                            self.error = Some(event["error"].as_str().unwrap_or("保存失败，请检查输入").into());
                            self.groups = Value::Null; self.schema();
                        }
                        continue;
                    }
                    let completes_action = self.pending_action.as_deref() == event["command"].as_str();
                    if completes_action { self.pending_action = None; }
                    if event["ok"] != true {
                        if event["command"] == "delete" { self.deleting = false; }
                        if event["command"] == "select_desktop_window" {
                            self.preview.reset_target();
                            self.schema();
                            self.worker.request(json!({"command":"desktop_windows","config":self.selected}));
                        }
                        self.error = Some(event["error"].as_str().unwrap_or("操作失败").into());
                        continue;
                    }
                    let data = &event["data"];
                    match event["command"].as_str().unwrap_or("") {
                        "hello" | "create" | "copy" | "rename" | "delete" => {
                            self.groups = Value::Null;
                            let message = match event["command"].as_str() {
                                Some("create") => Some("配置已创建"),
                                Some("copy") => Some("配置已复制"),
                                Some("rename") => Some("配置已重命名"),
                                _ => None,
                            };
                            if let Some(message) = message {
                                self.config_name_dialog = None;
                                self.preview.reset_target();
                                self.desktop_windows = None;
                                self.window_page_config.clear();
                                self.window_preview_target = None;
                                self.message = message.into();
                            }
                            if let Some(name) = data["renamed"].as_str() {
                                self.states.remove(name);
                                self.executions.remove(name);
                                self.desktop_targets.remove(name);
                                self.task_switches.remove(name);
                            }
                            if event["command"] == "delete" {
                                self.deleting = false;
                                if let Some(name) = data["deleted"].as_str() {
                                    self.states.remove(name);
                                    self.executions.remove(name);
                                    self.editor.discard(name);
                                    self.desktop_targets.remove(name);
                                    self.task_switches.remove(name);
                                }
                                self.groups = Value::Null;
                                self.log(String::new(), format!("已删除配置 {}", data["deleted"]));
                            }
                            self.configs = data["configs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                            if !data["menu"].is_null() { self.menu = data["menu"].clone(); self.translations = data["translations"].clone(); }
                            if let Some(name) = data["selected"].as_str() { self.selected = name.into(); }
                            if !self.configs.contains(&self.selected) { self.selected = self.configs.first().cloned().unwrap_or_default(); }
                            self.schema();
                        }
                        "schema" | "set" => {
                            if data["config"] == self.selected && data["task"] == self.task {
                                self.groups = data["groups"].clone();
                            }
                        }
                        "start" => { self.message = "配置已启动".into(); },
                        "stop" => self.message = "配置已停止".into(),
                        "desktop_windows" => {
                            if let Ok(windows) = serde_json::from_value(data["windows"].clone()) {
                                self.desktop_windows = data["config"].as_str().map(|config| (config.into(), windows));
                            }
                            if completes_action {
                                self.message = "窗口列表已刷新".into();
                            }
                        }
                        "window_arrangement" => {
                            if let Err(error) = self.arrangement.update(data.clone()) {
                                self.error = Some(format!("无法读取窗口与屏幕：{error}"));
                            } else if completes_action {
                                self.message = "窗口与屏幕已刷新".into();
                            }
                        }
                        "arrange_windows" | "close_windows" => {
                            let summary = if event["command"] == "close_windows" {
                                let closed = data["closed"].as_array().map_or(0, Vec::len);
                                #[cfg(windows)]
                                if data["all_windows"] == true {
                                    self.mouse_sync = None;
                                    self.mouse_sync_selection = Default::default();
                                }
                                self.preview.reset_target();
                                format!("已关闭 {closed} 个窗口")
                            } else {
                                let moved = data["moved"].as_u64().unwrap_or(0);
                                format!("已排列 {moved} 个窗口")
                            };
                            let errors: Vec<_> = data["errors"].as_array().into_iter().flatten()
                                .filter_map(Value::as_str).collect();
                            if !errors.is_empty() {
                                self.error = Some(format!("{summary}，{}", errors.join("；")));
                            }
                            self.message = summary;
                            if let Err(error) = self.arrangement.update(data.clone()) {
                                self.error.get_or_insert_with(|| format!("无法刷新窗口列表：{error}"));
                            }
                            if self.desktop_targets.contains_key(&self.selected) {
                                self.worker.request(json!({"command":"desktop_windows","config":self.selected}));
                            }
                        }
                        #[cfg(windows)]
                        "mouse_sync_begin" => {
                            let targets = serde_json::from_value::<Vec<String>>(data["targets"].clone());
                            let primary = data["primary"].as_str();
                            let select_all = data["all_windows"] == true;
                            match targets.map_err(|err| err.to_string())
                                .and_then(|targets| {
                                    let sync = mouse_sync::MouseSync::start(targets.clone(), primary)?;
                                    if select_all {
                                        self.mouse_sync_selection.select_all(targets, primary);
                                        self.worker.request(json!({"command":"window_arrangement"}));
                                    }
                                    Ok(sync)
                                })
                            {
                                Ok(sync) => {
                                    self.mouse_sync = Some(sync);
                                    self.message = "鼠标同步已开启".into();
                                }
                                Err(error) => {
                                    self.stop_mouse_sync();
                                    self.error = Some(error);
                                }
                            }
                        }
                        #[cfg(windows)]
                        "mouse_sync_end" => {
                            if self.desktop_targets.contains_key(&self.selected) {
                                self.worker.request(json!({"command":"desktop_windows","config":self.selected}));
                            }
                            self.worker.request(json!({"command":"window_arrangement"}));
                            self.preview.reset_target();
                            self.message = "鼠标同步已关闭".into();
                        }
                        "select_desktop_window" => {
                            if let (Some(config), Some(target)) = (data["config"].as_str(), data["window_target"].as_str()) {
                                self.desktop_targets.insert(config.into(), target.into());
                            }
                            self.preview.reset_target();
                            self.window_preview_target = None;
                            self.worker.request(json!({"command":"desktop_windows","config":self.selected}));
                            if data["size_ready"] == false {
                                self.error = Some("窗口客户区未能调整到 1280 × 720".into());
                            }
                            self.message = if data["restarted"] == true {
                                "已切换目标，配置已重新开始调度"
                            } else if data["window_target"] == "" {
                                "已解除窗口绑定"
                            } else if data["size_ready"] == true {
                                "已选择桌面窗口，客户区为 1280 × 720"
                            } else { "已保存桌面窗口选择" }.into();
                        }
                        "export_logs" => {
                            let path = data["path"].as_str().unwrap_or("");
                            self.message = format!("诊断日志已导出：{path}");
                            self.log(self.selected.clone(), format!("诊断日志已导出：{path}"));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

}


fn check(layout: Layout) -> Result<(), String> {
    let worker = Worker::new(layout, false);
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        let event = worker.events.recv_timeout(Duration::from_secs(1));
        match event {
            Ok(event) if event["event"] == "ready" => worker.request(json!({"command":"hello"})),
            Ok(event) if event["event"] == "response" => {
                if event["ok"] != true { return Err(event.to_string()); }
                println!("{event}");
                return Ok(());
            }
            Ok(event) if event["event"] == "fatal" => return Err(event.to_string()),
            _ => {}
        }
    }
    Err("运行环境检查超时".into())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(position) = std::env::args().position(|arg| arg == "--task-worker") {
        let command = std::env::args().nth(position + 1).ok_or("missing task name")?;
        return task_worker::run(&command);
    }
    if std::env::args().any(|arg| arg == "--native-worker") {
        return native::serve().map_err(|e| std::io::Error::other(e).into());
    }
    if std::env::args().any(|arg| arg == "--task-catalog") {
        task_catalog::TaskCatalog::bundled();
        println!("{}", task_catalog::SOURCE);
        return Ok(());
    }
    let layout = Layout::discover().map_err(std::io::Error::other)?;
    if let Some(transaction) = update_paths::transaction(&layout.root) {
        let start_signal = std::env::var_os(update_paths::STARTED_ENV);
        let updater_launch = start_signal.as_deref() == Some(transaction.join("started").as_os_str());
        if transaction.join("previous").is_dir() && !transaction.join("finished").is_file() && !updater_launch {
            return Err("更新助手正在安装或恢复软件，请等待其完成。".into());
        }
    }
    #[cfg(windows)]
    let _instance = instance::Instance::acquire(&layout.root).map_err(std::io::Error::other)?;
    if std::env::args().any(|arg| arg == "--check") {
        return check(layout).map_err(|e| std::io::Error::other(e).into());
    }
    if std::env::args().any(|arg| arg == "--update") {
        let result = update::sync(&layout).map_err(std::io::Error::other)?;
        println!("{result}");
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1220.0, 780.0]).with_min_inner_size([800.0, 560.0])
            .with_icon(egui::IconData { rgba: include_bytes!("../assets/app-icon.rgba").to_vec(), width: 128, height: 128 }),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("肝肝鼠", options, Box::new(move |cc| Ok(Box::new(Desktop::new(cc, layout)))))?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        #[cfg(windows)]
        if !std::env::args().any(|arg| matches!(arg.as_str(), "--check" | "--update" | "--task-catalog" | "--native-worker" | "--task-worker")) {
            let message: Vec<u16> = format!("肝肝鼠启动失败：{error}\0").encode_utf16().collect();
            let title: Vec<u16> = "肝肝鼠\0".encode_utf16().collect();
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
            }
        }
        std::process::exit(1);
    }
}
