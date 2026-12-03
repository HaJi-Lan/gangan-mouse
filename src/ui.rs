use super::{Desktop, editor::{Draft, Editor, Key}, help, runtime::Work, update::{Branch, Platform, RELEASES_URL, Source, UpdatePlan}};
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, sync::mpsc::{self, Receiver, TryRecvError}, time::Duration};

const BACKGROUND: Color32 = Color32::from_rgb(243, 246, 249);
const PANEL: Color32 = Color32::from_rgb(255, 255, 255);
const SURFACE: Color32 = Color32::from_rgb(239, 243, 247);
const BORDER: Color32 = Color32::from_rgb(218, 225, 232);
const INK: Color32 = Color32::from_rgb(26, 38, 52);
const ACCENT: Color32 = Color32::from_rgb(23, 96, 129);
const ACCENT_SURFACE: Color32 = Color32::from_rgb(224, 240, 249);
const MUTED: Color32 = Color32::from_rgb(83, 98, 115);
const SUCCESS: Color32 = Color32::from_rgb(26, 117, 80);
const DANGER: Color32 = Color32::from_rgb(160, 51, 57);
const COMPACT_WIDTH: f32 = 1020.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkspaceTab {
    Settings,
    Execution,
    Windows,
    Logs,
}

pub(super) enum UpdateStatus {
    Idle,
    Checking(Receiver<Result<Option<UpdatePlan>, String>>),
    Checked(Result<Option<UpdatePlan>, String>),
}

fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).strong().color(PANEL))
        .fill(ACCENT)
        .min_size(egui::vec2(76.0, 30.0))
}

fn panel_frame(fill: Color32) -> egui::Frame {
    egui::Frame::none().fill(fill).inner_margin(egui::Margin::symmetric(14.0, 12.0))
}

fn config_choices<'a>(
    ui: &mut egui::Ui,
    configs: &'a [String],
    selected: &str,
    editor: &Editor,
    can_switch: bool,
) -> Option<&'a str> {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("配置").strong().color(MUTED));
        let mut next = None;
        for name in configs {
            let title = if editor.count(name) > 0 {
                format!("{name} · 未保存")
            } else {
                name.clone()
            };
            let button = egui::Button::new(title)
                .selected(name == selected)
                .min_size(egui::vec2(64.0, 26.0))
                .rounding(5.0)
                .wrap();
            if ui.add_enabled(can_switch, button).clicked() && name != selected {
                next = Some(name.as_str());
            }
        }
        next
    }).inner
}

struct TaskEntry<'a> {
    task: &'a str,
    enabled: bool,
    modified: bool,
}

impl<'a> TaskEntry<'a> {
    fn new(task: &'a str, config: &str, saved: Option<&HashMap<String, bool>>, editor: &Editor) -> Self {
        let draft = editor.value(&Key::new(config, task, "scheduler", "enable")).and_then(Value::as_bool);
        let saved = saved.and_then(|switches| switches.get(task)).copied().unwrap_or(false);
        Self { task, enabled: draft.unwrap_or(saved), modified: draft.is_some() }
    }
}

fn workspace_tabs(ui: &mut egui::Ui, selected: &mut WorkspaceTab, compact: bool) -> WorkspaceTab {
    let mut tab = if !compact && *selected == WorkspaceTab::Settings {
        WorkspaceTab::Execution
    } else {
        *selected
    };
    ui.horizontal_wrapped(|ui| {
        for (choice, label) in [
            (WorkspaceTab::Settings, "参数设置"),
            (WorkspaceTab::Execution, "运行预览"),
            (WorkspaceTab::Windows, "窗口绑定"),
            (WorkspaceTab::Logs, "日志"),
        ] {
            if choice == WorkspaceTab::Settings && !compact { continue; }
            if ui.add_sized([0.0, 30.0], egui::Button::new(label).selected(tab == choice)).clicked() {
                *selected = choice;
                tab = choice;
            }
        }
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    tab
}

#[derive(serde::Deserialize)]
pub(super) struct DesktopWindow {
    title: String,
    hwnd: u64,
    pid: u32,
    x: i32,
    y: i32,
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    target: String,
    owner: Option<String>,
}

impl DesktopWindow {
    fn details(&self) -> String {
        let size = if self.width > 0 && self.height > 0 {
            format!("{}×{} · ", self.width, self.height)
        } else {
            String::new()
        };
        format!("{size}PID {} · ({}, {})", self.pid, self.x, self.y)
    }
}

#[derive(Default)]
pub(super) struct MouseSyncSelection {
    targets: HashSet<String>,
    primary: Option<String>,
}

fn desktop_window_rows<'a>(
    ui: &mut egui::Ui,
    windows: Option<&'a [DesktopWindow]>,
    target: &str,
    editable: bool,
    mut sync: Option<&mut MouseSyncSelection>,
) -> Option<&'a str> {
    let Some(windows) = windows else {
        ui.small(if target.is_empty() { "刷新列表以查找已打开的游戏窗口。" } else { "已绑定桌面窗口，刷新列表可查看详情。" });
        return None;
    };
    if windows.is_empty() {
        ui.label("未找到桌面窗口。打开游戏后再刷新列表。");
    }
    if !target.is_empty() && !windows.iter().any(|window| window.target == target) {
        ui.colored_label(DANGER, "绑定的窗口已失效，请重新选择。");
    }

    let mut next_target = None;
    for window in windows {
        ui.push_id(&window.target, |ui| {
            let selected = window.target == target;
            egui::Frame::none()
                .fill(if selected { ACCENT_SURFACE } else { PANEL })
                .stroke(egui::Stroke::new(1.0_f32, if selected { ACCENT } else { BORDER }))
                .rounding(8.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(&window.title).strong()).wrap());
                    ui.label(RichText::new(window.details()).size(12.0).color(MUTED))
                        .on_hover_text(format!("HWND {:#X}", window.hwnd));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if selected {
                            ui.colored_label(ACCENT, "已绑定");
                            if ui.add_enabled(editable, egui::Button::new("校准尺寸")).clicked() {
                                next_target = Some(window.target.as_str());
                            }
                        } else if let Some(owner) = &window.owner {
                            ui.label(RichText::new(format!("{owner} 使用中")).size(12.0).color(MUTED));
                        } else if ui.add_enabled(editable, egui::Button::new("绑定")).clicked() {
                            next_target = Some(window.target.as_str());
                        }
                        if let Some(sync) = sync.as_deref_mut() {
                            let mut marked = sync.targets.contains(&window.target);
                            if ui.add_enabled(editable, egui::Checkbox::new(&mut marked, "同步")).changed() {
                                if marked {
                                    sync.targets.insert(window.target.clone());
                                } else {
                                    sync.targets.remove(&window.target);
                                }
                            }
                            if marked {
                                if sync.primary.as_deref() == Some(window.target.as_str()) {
                                    ui.colored_label(ACCENT, "主窗口");
                                } else if ui.add_enabled(editable, egui::Button::new("设为主窗口")).clicked() {
                                    sync.primary = Some(window.target.clone());
                                }
                            }
                        }
                    });
                });
            ui.add_space(4.0);
        });
    }
    next_target
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn configuration_buttons_wrap_without_hiding_profiles() {
        let configs = (1..=8).map(|index| format!("Profile {index}")).collect::<Vec<_>>();
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 240.0));
        let output = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let manage = ui.button("Manage");
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        assert!(ui.max_rect().right() < manage.rect.left());
                        assert!(config_choices(ui, &configs, &configs[0], &Editor::default(), true).is_none());
                    });
                });
            });
        });
        let positions = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if configs.contains(&text.galley.job.text) => {
                assert!(shape.clip_rect.contains_rect(text.visual_bounding_rect()));
                Some(text.pos.y)
            }
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(positions.len(), configs.len());
        assert!(positions.last().unwrap() > positions.first().unwrap());
    }

    #[test]
    fn enabled_task_entries_follow_the_selected_config_and_unsaved_changes() {
        let mut editor = Editor::default();
        let saved = HashMap::from([("Orochi".into(), true), ("Exploration".into(), false)]);
        let entries = |config, switches, editor: &Editor| {
            ["Orochi", "Exploration"].into_iter()
                .map(|task| TaskEntry::new(task, config, switches, editor))
                .filter(|entry| entry.enabled)
                .map(|entry| (entry.task, entry.modified))
                .collect::<Vec<_>>()
        };
        assert_eq!(entries("a", Some(&saved), &editor), [("Orochi", false)]);
        for (task, enabled) in [("Orochi", false), ("Exploration", true)] {
            editor.change(Key::new("a", task, "scheduler", "enable"), Draft {
                value: Value::Bool(enabled),
                kind: "boolean".into(),
                title: "启用此任务".into(),
            }, &Value::Bool(!enabled));
        }
        assert_eq!(entries("a", Some(&saved), &editor), [("Exploration", true)]);
        assert!(entries("b", None, &editor).is_empty());
        editor.discard("a");
        assert_eq!(entries("a", Some(&saved), &editor), [("Orochi", false)]);
    }

    #[test]
    fn refresh_shows_both_windows_with_the_same_title_without_opening_a_menu() {
        let windows = [0xE0ADA, 0x408DE].map(|hwnd| DesktopWindow {
            title: "阴阳师-MuMu模拟器专版".into(),
            hwnd,
            pid: 1,
            x: 20,
            y: 20,
            width: 1280,
            height: 720,
            target: hwnd.to_string(),
            owner: None,
        });
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 240.0))),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(desktop_window_rows(ui, Some(&windows), "", true, None).is_none());
            });
        });
        let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        }).collect();
        assert!(!labels.contains(&"使用桌面版自动绑定设置"));
        assert_eq!(labels.iter().filter(|label| **label == "阴阳师-MuMu模拟器专版").count(), 2);
        assert_eq!(labels.iter().filter(|label| **label == "绑定").count(), 2);
    }

    #[test]
    fn narrow_workspace_keeps_settings_and_window_controls_in_reach() {
        for (width, compact) in [(350.0, false), (610.0, true)] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 190.0))),
                ..Default::default()
            };
            let mut tab = WorkspaceTab::Settings;
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert!(workspace_tabs(ui, &mut tab, compact)
                        == if compact { WorkspaceTab::Settings } else { WorkspaceTab::Execution });
                    assert!(ui.cursor().top() < 65.0);
                });
            });
            let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            }).collect();
            assert_eq!(labels.contains(&"参数设置"), compact);
            assert!(labels.contains(&"运行预览"));
            assert!(labels.contains(&"窗口绑定"));
            assert!(labels.contains(&"日志"));
        }
    }
}

pub fn theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Light);
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = PANEL;
    visuals.window_fill = BACKGROUND;
    visuals.extreme_bg_color = SURFACE;
    visuals.faint_bg_color = BACKGROUND;
    visuals.selection.bg_fill = ACCENT_SURFACE;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(232, 232, 232);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(232, 232, 232);
    visuals.widgets.active.bg_fill = Color32::from_rgb(217, 217, 217);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(217, 217, 217);
    visuals.override_text_color = Some(INK);
    ctx.set_visuals_of(egui::Theme::Light, visuals);
}

pub(super) struct ConfigNameDialog {
    action: ConfigNameAction,
    name: String,
    focus: bool,
}

enum ConfigNameAction {
    Create,
    Copy(String),
    Rename(String),
}

impl Desktop {
    fn busy(&self) -> bool {
        self.updating || self.deleting || self.editor.busy()
            || self.pending_action.is_some() || self.config_name_dialog.is_some()
    }
    fn editable(&self) -> bool { self.online && !self.busy() }
    fn mouse_sync_active(&self) -> bool {
        #[cfg(windows)]
        { self.mouse_sync.is_some() }
        #[cfg(not(windows))]
        { false }
    }
    fn task_editable(&self) -> bool { self.editable() && !self.mouse_sync_active() }
    #[cfg(windows)]
    pub(super) fn stop_mouse_sync(&mut self) {
        self.mouse_sync = None;
        self.pending_action = Some("mouse_sync_end".into());
        self.message = "正在关闭鼠标同步…".into();
        self.worker.request(json!({"command":"mouse_sync_end"}));
    }
    fn key(&self, group: &str, argument: &str) -> Key {
        Key::new(&self.selected, &self.task, group, argument)
    }
    fn action(&mut self, command: &str) {
        self.error = None;
        self.message = match command { "delete" => "正在删除配置…", "stop" => "正在停止配置…", _ => "正在处理…" }.into();
        self.pending_action = Some(command.into());
        self.worker.request(json!({"command":command,"config":self.selected}));
    }
    pub(super) fn send_next_save(&mut self) {
        if let Some(request) = self.editor.next_request() { self.worker.request(request); }
        else if let Some(config) = self.editor.take_start() {
            self.pending_action = Some("start".into());
            self.message = "正在启动配置…".into();
            self.worker.request(json!({"command":"start","config":config,
                "capture_backend":self.app_settings.capture_backend.as_str()}));
        }
    }
    fn save(&mut self, start: bool) {
        if self.mouse_sync_active() { return; }
        self.error = None;
        match self.editor.begin(&self.selected, start) {
            Ok(()) => { self.message = "正在保存修改…".into(); self.send_next_save(); }
            Err(error) => { self.error = Some(error); }
        }
    }
    fn navigate(&mut self, task: String, compact: bool) {
        if compact {
            self.workspace_tab = WorkspaceTab::Settings;
        }
        if task == self.task { return; }
        self.task = task;
        self.groups = Value::Null;
        self.schema();
    }
    fn config_selector(&mut self, ui: &mut egui::Ui) {
        let can_switch = !self.busy() && !self.mouse_sync_active();
        if let Some(name) = config_choices(ui, &self.configs, &self.selected, &self.editor, can_switch) {
            self.selected = name.to_owned();
            self.groups = Value::Null;
            self.schema();
        }
    }
    fn config_management(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("管理配置", |ui| {
            let can_manage = self.task_editable() && !self.selected.is_empty();
            if ui.add_enabled(self.task_editable(), egui::Button::new("新建")).clicked() {
                self.open_config_name_dialog(ConfigNameAction::Create);
                ui.close_menu();
            }
            if ui.add_enabled(can_manage, egui::Button::new("复制"))
                .on_hover_text("复制当前配置已保存的设置")
                .clicked()
            {
                self.open_config_name_dialog(ConfigNameAction::Copy(self.selected.clone()));
                ui.close_menu();
            }
            if ui.add_enabled(can_manage, egui::Button::new("删除")).clicked() {
                self.deleting = true;
                self.action("delete");
                ui.close_menu();
            }
            let can_rename = can_manage
                && self.states.get(&self.selected).copied().unwrap_or(0) == 0
                && self.editor.count(&self.selected) == 0;
            if ui.add_enabled(can_rename, egui::Button::new("重命名"))
                .on_disabled_hover_text("请选择已停止且没有待保存修改的配置")
                .clicked()
            {
                self.open_config_name_dialog(ConfigNameAction::Rename(self.selected.clone()));
                ui.close_menu();
            }
        });
    }
    fn open_config_name_dialog(&mut self, action: ConfigNameAction) {
        self.error = None;
        let name = match &action {
            ConfigNameAction::Create => String::new(),
            ConfigNameAction::Copy(source) => format!("{}-副本", source.chars().take(61).collect::<String>()),
            ConfigNameAction::Rename(source) => source.clone(),
        };
        self.config_name_dialog = Some(ConfigNameDialog { action, name, focus: true });
    }
    fn show_config_name_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.config_name_dialog.take() else { return };
        let (title, button, command, source, progress) = match &dialog.action {
            ConfigNameAction::Create => ("新建配置", "创建", "create", None, "正在创建配置…"),
            ConfigNameAction::Copy(source) => ("复制配置", "复制", "copy", Some(source), "正在复制配置…"),
            ConfigNameAction::Rename(source) => ("重命名配置", "保存名称", "rename", Some(source), "正在重命名配置…"),
        };
        let editable = self.task_editable();
        let mut open = true;
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new(title)
            .id(egui::Id::new("config_name_dialog"))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .collapsible(false).resizable(false).open(&mut open)
            .show(ctx, |ui| {
                ui.label("配置名称");
                let input = ui.add_enabled(editable, egui::TextEdit::singleline(&mut dialog.name)
                    .desired_width(270.0).char_limit(64).hint_text("请输入名称"));
                if dialog.focus {
                    input.request_focus();
                    dialog.focus = false;
                }
                ui.small("可使用汉字、英文字母、数字、下划线和短横线");
                if let Some(error) = &self.error {
                    ui.colored_label(DANGER, error);
                }
                let name = dialog.name.trim();
                let valid = editable && !name.is_empty() && source.map(String::as_str) != Some(name);
                ui.horizontal(|ui| {
                    submit = ui.add_enabled(valid, primary_button(button)).clicked();
                    cancel = ui.button("取消").clicked();
                });
                submit |= valid && input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            });
        if submit {
            let name = dialog.name.trim();
            let request = match source {
                Some(source) => json!({"command":command,"config":source,"new_name":name}),
                None => json!({"command":command,"config":name}),
            };
            self.error = None;
            self.pending_action = Some(command.into());
            self.message = progress.into();
            self.worker.request(request);
        }
        if open && !cancel { self.config_name_dialog = Some(dialog); }
    }
    fn run_controls(&mut self, ui: &mut egui::Ui, running: bool) {
        if self.selected.is_empty() { return; }
        if self.mouse_sync_active() {
            ui.colored_label(ACCENT, "鼠标同步中 · 脚本已禁用");
            return;
        }
        let text = if running { "停止配置" } else if self.editor.count(&self.selected) > 0 { "保存并启动" } else { "启动配置" };
        let button = if running {
            egui::Button::new(RichText::new(text).strong().color(DANGER)).min_size(egui::vec2(76.0, 30.0))
        } else {
            primary_button(text)
        };
        if ui.add_enabled(self.task_editable(), button).clicked() {
            if running { self.action("stop"); } else { self.save(true); }
        }
        ui.colored_label(if running { SUCCESS } else { MUTED }, if running { "运行中" } else { "已停止" });
    }
    fn workspace_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, compact: bool, running: bool) {
        let tab = workspace_tabs(ui, &mut self.workspace_tab, compact);
        let minimized = ctx.input(|input| input.viewport().minimized == Some(true));
        let preview_visible = tab == WorkspaceTab::Execution && !minimized;
        self.preview.select(&self.worker, &self.selected, self.online, running, preview_visible);
        match tab {
            WorkspaceTab::Settings => self.settings_panel(ui),
            WorkspaceTab::Execution => self.execution_panel(ui, running),
            WorkspaceTab::Windows => self.desktop_window_picker(ui, running),
            WorkspaceTab::Logs => self.logs_panel(ui, ctx),
        }
    }
    fn execution_panel(&mut self, ui: &mut egui::Ui, running: bool) {
        if self.selected.is_empty() { ui.label("选择配置后查看运行状态。"); return; }
        egui::Frame::none().fill(SURFACE).rounding(6.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("当前执行").small().color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.run_controls(ui, running);
                });
            });
            let idle = crate::execution::Execution::default();
            let execution = self.executions.get(&self.selected).unwrap_or(&idle);
            ui.horizontal_wrapped(|ui| {
                let task = if !running {
                    "暂无运行任务".into()
                } else if !execution.task.is_empty() {
                    self.label(&execution.task)
                } else if execution.owner.is_empty() {
                    "等待调度".into()
                } else {
                    format!("{} · 阶段间等待", self.label(&execution.owner))
                };
                ui.label(RichText::new(task).size(16.0).strong());
                if running && execution.scrolls_started.is_some() {
                    ui.label(RichText::new(format!("绘卷总计 {}", execution.elapsed())).color(ACCENT));
                } else if running && !execution.task.is_empty() {
                    ui.label(RichText::new(format!("已运行 {}", execution.elapsed())).color(ACCENT));
                }
            });
            if running && !execution.task.is_empty() && !execution.owner.is_empty() && execution.owner != execution.task {
                ui.small(format!("所属任务：{}", self.label(&execution.owner)));
            }
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().id_salt("execution_status").show(ui, |ui| {
            let upcoming = self.executions.get(&self.selected).map(|execution| execution.upcoming()).unwrap_or_default();
            ui.label(RichText::new("接下来的任务").strong());
            if upcoming.is_empty() { ui.label(RichText::new("等待调度信息").size(13.0).color(MUTED)); }
            for (index, (task, status)) in upcoming.into_iter().enumerate() {
                let fill = if index % 2 == 0 { SURFACE } else { Color32::TRANSPARENT };
                egui::Frame::none().fill(fill).rounding(4.0)
                    .inner_margin(egui::Margin::symmetric(9.0, 5.0)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let width = ui.available_width() - ui.spacing().item_spacing.x;
                            let status_width = (width * 0.52).min(146.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(width - status_width, 0.0),
                                egui::Layout::left_to_right(egui::Align::Min),
                                |ui| {
                                    ui.set_width(width - status_width);
                                    ui.add(egui::Label::new(self.label(&task)).wrap());
                                },
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                ui.add(egui::Label::new(RichText::new(status).small().color(MUTED)).wrap());
                            });
                        });
                    });
            }
            ui.add_space(8.0);
            let dirty = self.editor.count(&self.selected) > 0;
            self.preview.show(ui, &self.worker, running, dirty);
            let mut others: Vec<_> = self.states.iter().filter(|(name, state)| **state != 0 && *name != &self.selected).map(|(name, _)| name.clone()).collect();
            others.sort();
            if !others.is_empty() {
                ui.add_space(8.0);
                ui.strong("其他运行配置");
                ui.horizontal_wrapped(|ui| {
                    for name in others {
                        let task = self.executions.get(&name).map(|e| self.label(&e.task))
                            .filter(|t| !t.is_empty()).unwrap_or_else(|| "等待调度".into());
                        if ui.add_enabled(!self.busy(), egui::Button::new(format!("{name} · {task}")).wrap()).clicked() {
                            self.selected = name;
                            self.groups = Value::Null;
                            self.schema();
                        }
                    }
                });
            }
        });
    }
    fn desktop_window_picker(&mut self, ui: &mut egui::Ui, running: bool) {
        let Some(target) = self.desktop_targets.get(&self.selected) else {
            ui.label("选择配置后查看桌面窗口。");
            return;
        };
        let editable = self.editable();
        let windows = self.desktop_windows.as_ref()
            .filter(|(config, _)| config == &self.selected)
            .map(|(_, windows)| windows.as_slice());
        let refresh = ui.horizontal_wrapped(|ui| {
            let label = windows.map_or_else(|| "桌面窗口".into(), |windows| format!("桌面窗口 · {}", windows.len()));
            ui.strong(label);
            ui.add_enabled(editable, egui::Button::new("刷新窗口列表")).clicked()
        }).inner;
        #[cfg(windows)]
        let stop_sync = egui::Frame::none().fill(SURFACE).rounding(6.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let mut stop_sync = false;
            let any_running = self.states.values().any(|state| *state != 0);
            let sync = &mut self.mouse_sync_selection;
            let mut enabled = self.mouse_sync.is_some();
            let targets: Vec<_> = windows.into_iter().flatten()
                .filter(|window| sync.targets.contains(&window.target))
                .map(|window| window.target.clone()).collect();
            let primary_available = sync.primary.as_ref().is_none_or(|primary| targets.contains(primary));
            let can_toggle = editable && (enabled || (!any_running && targets.len() >= 2 && primary_available));
            let toggle = ui.horizontal_wrapped(|ui| {
                let toggle = ui.add_enabled(can_toggle, egui::Checkbox::new(&mut enabled, "鼠标同步")).changed();
                ui.label(RichText::new(format!("已选 {} 个", targets.len())).small().color(MUTED));
                toggle
            }).inner;
            if toggle {
                if enabled {
                    self.error = None;
                    self.pending_action = Some("mouse_sync_begin".into());
                    self.worker.request(json!({"command":"mouse_sync_begin","config":self.selected,
                        "targets":targets,"primary":sync.primary}));
                } else {
                    stop_sync = true;
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.small(if sync.primary.is_some() { "仅主窗口触发" } else { "任意同步窗口触发" });
                if sync.primary.is_some()
                    && ui.add_enabled(editable && !enabled, egui::Button::new("恢复任意窗口触发").small()).clicked()
                {
                    sync.primary = None;
                }
            });
            if !primary_available {
                ui.colored_label(DANGER, "主窗口未在当前同步列表中，请重新勾选或指定主窗口。");
            }
            if self.mouse_sync.is_some() {
                ui.small("同步调整已勾选窗口的客户区");
                let can_resize = editable && !stop_sync;
                ui.horizontal_wrapped(|ui| {
                    for (resolution, label) in [(720, "720p"), (480, "480p"), (360, "360p")] {
                        if ui.add_enabled(can_resize && self.pending_action.is_none(), egui::Button::new(label)).clicked() {
                            self.error = None;
                            self.message = format!("正在调整同步窗口到 {label}…");
                            self.pending_action = Some("mouse_sync_resize".into());
                            self.worker.request(json!({"command":"mouse_sync_resize","resolution":resolution}));
                        }
                    }
                });
            } else if any_running {
                ui.small("请先停止所有配置，再开启鼠标同步。");
            } else if windows.is_some_and(|windows| windows.len() >= 2) {
                ui.small("勾选至少两个窗口，可指定一个主窗口。同分辨率的窗口才会同步点击。");
            }
            stop_sync
        }).inner;
        if running {
            ui.small("切换窗口会中断当前任务，并用所选窗口重新调度。");
        }
        ui.add_space(5.0);
        let binding_editable = editable && !self.mouse_sync_active() && !self.busy();
        #[cfg(windows)]
        let sync = Some(&mut self.mouse_sync_selection);
        #[cfg(not(windows))]
        let sync = None;
        let next_target = egui::ScrollArea::vertical().id_salt("desktop_windows_panel").auto_shrink([false, false])
            .show(ui, |ui| desktop_window_rows(ui, windows, target, binding_editable, sync).map(str::to_owned)).inner;

        #[cfg(windows)]
        if stop_sync {
            self.stop_mouse_sync();
            return;
        }
        if self.busy() { return; }
        if refresh {
            self.action("desktop_windows");
        } else if let Some(next_target) = next_target {
            self.error = None;
            self.message = "正在调整桌面窗口尺寸…".into();
            self.pending_action = Some("select_desktop_window".into());
            self.worker.request(json!({"command":"select_desktop_window","config":self.selected,"target":next_target,
                "capture_backend":self.app_settings.capture_backend.as_str()}));
        }
    }
    fn task_navigation(&mut self, ui: &mut egui::Ui, compact: bool) {
        ui.label(RichText::new("任务").size(17.0).strong());
        if self.mouse_sync_active() {
            ui.small("关闭鼠标同步后使用脚本任务。");
            return;
        }
        ui.separator();
        let saved = self.task_switches.get(&self.selected);
        let groups: Vec<_> = self.menu.as_object().into_iter().flatten().filter_map(|(category, tasks)| {
            let entries: Vec<_> = tasks.as_array()?.iter().filter_map(Value::as_str)
                .map(|task| TaskEntry::new(task, &self.selected, saved, &self.editor)).collect();
            (!entries.is_empty()).then_some((category, entries))
        }).collect();
        let next_task = egui::ScrollArea::vertical().id_salt("task_choices").show(ui, |ui| {
            let mut next_task = None;
            ui.push_id("enabled_tasks", |ui| {
                ui.label(RichText::new("已启用").size(12.0).color(MUTED));
                let mut enabled = groups.iter().flat_map(|(_, entries)| entries).filter(|entry| entry.enabled).peekable();
                if enabled.peek().is_none() {
                    ui.small(if !self.selected.is_empty() && saved.is_none() && self.online {
                        "正在读取任务状态…"
                    } else {
                        "暂无已启用任务"
                    });
                }
                for entry in enabled {
                    if self.task_navigation_button(ui, entry) { next_task = Some(entry.task); }
                }
            });
            ui.separator();
            for (category, entries) in &groups {
                ui.add_space(7.0);
                ui.label(RichText::new(self.label(category)).size(12.0).color(MUTED));
                for entry in entries {
                    if self.task_navigation_button(ui, entry) { next_task = Some(entry.task); }
                }
            }
            next_task.map(str::to_owned)
        }).inner;
        if let Some(task) = next_task { self.navigate(task, compact); }
    }
    fn task_navigation_button(&self, ui: &mut egui::Ui, entry: &TaskEntry<'_>) -> bool {
        let mut title = self.label(entry.task);
        if entry.modified { title.push_str(" · 未保存"); }
        let text = RichText::new(title).color(if entry.enabled { ACCENT } else { INK });
        let button = egui::Button::new(text).selected(self.task == entry.task)
            .wrap().min_size(egui::vec2(ui.available_width(), 27.0));
        ui.push_id(entry.task, |ui| ui.add_enabled(!self.busy(), button).clicked()).inner
    }
    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        if self.mouse_sync_active() {
            ui.heading("鼠标同步");
            ui.label("脚本任务与参数设置已暂停。");
            return;
        }
        if self.selected.is_empty() {
            ui.add_space(12.0); ui.heading("从一个配置开始");
        ui.label("添加配置后即可绑定游戏窗口和启用任务。");
        ui.add_space(5.0);
            if ui.add_enabled(self.task_editable(), egui::Button::new("创建第一个配置")).clicked() {
                self.open_config_name_dialog(ConfigNameAction::Create);
            }
            return;
        }
        if self.restart_required { ui.colored_label(ACCENT, "软件已更新，请关闭并重新打开以使用新版本。"); }
        ui.label(RichText::new(self.label(&self.task)).size(23.0).strong());
        ui.horizontal_wrapped(|ui| {
            if let Some(field) = self.groups["scheduler"].as_array().and_then(|fields| fields.iter().find(|f| f["name"] == "enable")).cloned() {
                let key = self.key("scheduler", "enable");
                let mut checked = self.editor.value(&key).unwrap_or(&field["value"]).as_bool().unwrap_or(false);
                if ui.add_enabled(self.editable(), egui::Checkbox::new(&mut checked, "启用此任务")).changed() {
                    self.editor.change(key, Draft { value:json!(checked), kind:"boolean".into(), title:"启用此任务".into() }, &field["value"]);
                    ui.ctx().request_repaint();
                }
            }
            ui.checkbox(&mut self.show_help, "显示说明");
        });
        let note = help::description(&self.translations, &self.task, None);
        if self.show_help && !note.is_empty() {
            egui::CollapsingHeader::new("任务说明").id_salt((&self.task, "task_note")).default_open(false)
                .show(ui, |ui| { ui.add(egui::Label::new(RichText::new(note).size(13.0).color(MUTED)).wrap()); });
        }
        ui.add_space(9.0);
        if self.groups.is_null() { ui.horizontal(|ui| { ui.spinner(); ui.label("正在加载设置…"); }); }
        else {
            ui.add_enabled_ui(self.editable(), |ui| {
                egui::ScrollArea::vertical().id_salt((&self.selected, &self.task, "settings")).show(ui, |ui| { self.fields(ui); });
            });
        }
    }
    fn fields(&mut self, ui: &mut egui::Ui) {
        let mut groups: Vec<_> = self.groups.as_object().cloned().unwrap_or_default().into_iter().collect();
        groups.sort_by_key(|(name, _)| name == "scheduler");
        for (group, fields) in groups {
            let fields: Vec<_> = fields.as_array().into_iter().flatten().filter(|field| {
                !(group == "scheduler" && field["name"] == "enable")
            }).cloned().collect();
            if fields.is_empty() { continue; }
            egui::Frame::none().fill(PANEL).rounding(8.0)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .inner_margin(12.0).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::CollapsingHeader::new(RichText::new(self.label(&group)).strong().size(16.0))
                    .id_salt((&self.selected, &self.task, &group)).default_open(group != "scheduler")
                    .show(ui, |ui| {
                    for field in &fields {
                        let key = field["name"].as_str().unwrap_or("");
                        let title = self.label(key);
                        let note = help::description(&self.translations, key, field["description"].as_str());
                        let id = self.key(&group, key);
                        let mut value = self.editor.value(&id).unwrap_or(&field["value"]).clone();
                        let changed = value != field["value"];
                        ui.push_id((&self.selected.clone(), &self.task.clone(), &group, key), |ui| {
                            ui.add_space(5.0);
                            ui.horizontal(|ui| {
                                let label_width = (ui.available_width() * 0.42).clamp(110.0, 200.0);
                                let label = if changed { format!("{title} ·") } else { title.clone() };
                                ui.add_sized([label_width, 24.0], egui::Label::new(RichText::new(label).strong()
                                    .color(if changed { ACCENT } else { INK })).wrap().halign(egui::Align::Min)).on_hover_text(&note);
                                if let Some(options) = field["enumEnum"].as_array() {
                                    let current = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
                                    egui::ComboBox::from_id_salt("value").width((ui.available_width() - 8.0).min(300.0)).selected_text(self.label(&current)).show_ui(ui, |ui| {
                                        for option in options {
                                            let text = option.as_str().map(str::to_string).unwrap_or_else(|| option.to_string());
                                            ui.selectable_value(&mut value, option.clone(), self.label(&text));
                                        }
                                    });
                                } else if let Some(mut checked) = value.as_bool() {
                                    let status = if checked { "已开启" } else { "已关闭" };
                                    ui.checkbox(&mut checked, status);
                                    value = Value::Bool(checked);
                                } else {
                                    let mut text = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
                                    let width = ui.available_width().min(360.0);
                                    if ui.add(egui::TextEdit::singleline(&mut text).desired_width(width).margin(egui::vec2(6.0, 4.0))).changed() {
                                        value = Value::String(text);
                                    }
                                }
                            });
                            if self.show_help && !note.is_empty() {
                                if note.contains('\n') || note.chars().count() > 90 {
                                    egui::CollapsingHeader::new(RichText::new("展开使用说明").size(13.0).color(MUTED))
                                        .id_salt("note").default_open(false).show(ui, |ui| {
                                        ui.add(egui::Label::new(RichText::new(&note).size(13.0).color(MUTED)).wrap());
                                    });
                                } else {
                                    ui.add(egui::Label::new(RichText::new(&note).size(13.0).color(MUTED)).wrap());
                                }
                            }
                            ui.add_space(3.0);
                        });
                        self.editor.change(id, Draft { value, kind:field["type"].as_str().unwrap_or("").into(), title }, &field["value"]);
                    }
                });
            });
            ui.add_space(8.0);
        }
    }
    fn logs_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::Frame::none().fill(SURFACE).rounding(6.0)
            .inner_margin(egui::Margin::symmetric(10.0, 7.0)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.show_all_logs, "所有配置");
                    ui.checkbox(&mut self.errors_only, "只看异常");
                    ui.checkbox(&mut self.follow_logs, "跟随最新");
                });
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("复制").clicked() {
                ctx.copy_text(self.visible_logs().map(|line| line.text.as_str()).collect::<Vec<_>>().join("\n"));
                self.message = "日志已复制".into();
            }
            if ui.button("清空显示").clicked() {
                self.logs.clear();
            }
            if ui.add_enabled(self.online && self.pending_action.is_none() && !self.selected.is_empty(), egui::Button::new("导出诊断日志")).clicked() {
                self.pending_action = Some("export_logs".into());
                self.worker.request(json!({"command":"export_logs","config":self.selected}));
                self.message = "正在提取近期日志与识别裁片…".into();
            }
            if ui.button("打开日志目录").clicked() {
                let directory = self.update_root.join("runtime/diagnostics");
                if let Err(error) = std::fs::create_dir_all(&directory).and_then(|_| std::process::Command::new("explorer.exe").arg(&directory).spawn().map(|_| ())) {
                    self.error = Some(format!("无法打开日志目录：{error}"));
                }
            }
        });
        ui.add_space(5.0);
        egui::Frame::none().fill(PANEL).stroke(egui::Stroke::new(1.0_f32, BORDER)).rounding(6.0)
            .inner_margin(egui::Margin::symmetric(9.0, 7.0)).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("log_lines").auto_shrink([false, false])
                    .stick_to_bottom(self.follow_logs).show(ui, |ui| {
                        let mut lines = self.visible_logs().peekable();
                        if lines.peek().is_none() {
                            ui.label(RichText::new("没有符合当前筛选的日志。").small().color(MUTED));
                        }
                        for line in lines {
                            let color = if line.warning { Color32::from_rgb(156, 88, 18) } else { INK };
                            let mut content = RichText::new(&line.text).monospace().size(13.0).color(color);
                            if line.warning {
                                content = content.background_color(Color32::from_rgb(255, 243, 220));
                            }
                            ui.add(egui::Label::new(content).wrap());
                        }
                    });
            });
    }
    fn visible_logs(&self) -> impl Iterator<Item = &super::LogLine> {
        self.logs.iter().filter(|line| {
            (self.show_all_logs || line.config.is_empty() || line.config == self.selected)
                && (!self.errors_only || line.warning)
        })
    }
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive();
        #[cfg(windows)]
        if let Err(error) = self.annotator.update(_frame, &self.update_root) {
            self.error = Some(error);
        }
        #[cfg(windows)]
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::A)) {
            self.annotator.open(&self.selected, ctx);
        }
        #[cfg(windows)]
        if !self.busy() && self.mouse_sync.as_ref().is_some_and(|sync| !sync.is_running()) {
            self.stop_mouse_sync();
            self.error = Some("鼠标同步已停止，请重新启用".into());
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.task_editable() && self.editor.count(&self.selected) > 0
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::S)) { self.save(false); }
        egui::TopBottomPanel::top("toolbar").frame(egui::Frame::none().fill(PANEL)
            .inner_margin(egui::Margin::symmetric(14.0, 8.0))).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Image::new((self.icon.id(), egui::vec2(28.0, 28.0))));
                ui.label(RichText::new("肝肝鼠").size(18.0).strong());
                #[cfg(windows)]
                if self.mouse_sync.is_some() && ui.add_enabled(self.editable(), egui::Button::new("关闭鼠标同步").small()).clicked() {
                    self.stop_mouse_sync();
                }
                ui.separator();
                if ui.button("截图模式").clicked() {
                    self.capture_backend_draft = Some(self.app_settings.capture_backend);
                }
                let update = ui.add_enabled(!self.updating && !self.restart_required, egui::Button::new("更新软件"));
                let update = if self.editor.total() > 0 {
                    update.on_hover_text("请先保存或撤销未保存的修改，再确认更新。")
                } else {
                    update
                };
                if update.clicked() {
                    self.show_update = true;
                }
                #[cfg(windows)]
                if ui.add_enabled(!self.annotator.is_starting(), egui::Button::new("素材标注"))
                    .on_hover_text("Ctrl+Shift+A").clicked()
                {
                    self.annotator.open(&self.selected, ctx);
                }
                ui.label(RichText::new(format!("版本 {}", self.revision)).small().color(MUTED));
            });
            ui.add_space(6.0);
            egui::Frame::none().fill(BACKGROUND).stroke(egui::Stroke::new(1.0_f32, BORDER))
                .rounding(6.0).inner_margin(egui::Margin::symmetric(9.0, 6.0)).show(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        self.config_management(ui);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            self.config_selector(ui);
                        });
                    });
                });
        });
        egui::TopBottomPanel::bottom("status").min_height(38.0)
            .frame(egui::Frame::none().fill(PANEL).inner_margin(egui::Margin::symmetric(14.0, 6.0)))
            .show(ctx, |ui| {
            let count = self.editor.count(&self.selected);
            ui.horizontal(|ui| {
                let status_width = ui.available_width() - if count > 0 { 270.0 } else { 0.0 };
                ui.allocate_ui_with_layout(egui::vec2(status_width, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if self.editor.busy() || self.updating || self.pending_action.is_some() { ui.spinner(); }
                    let connection = if self.online { "已连接" } else if self.updating { "正在更新" } else { "未连接" };
                    ui.colored_label(if self.online { SUCCESS } else { MUTED }, connection);
                    if let Some(error) = self.error.clone() {
                        if ui.small_button("关闭提示").clicked() { self.error = None; }
                        ui.add(egui::Label::new(RichText::new(&error).color(DANGER)).truncate()).on_hover_text(error);
                    } else if !self.message.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&self.message).size(12.0).color(MUTED)).truncate())
                            .on_hover_text(&self.message);
                    }
                });
                if count > 0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(self.task_editable(), primary_button("保存修改")).on_hover_text("Ctrl+S").clicked() { self.save(false); }
                        if ui.add_enabled(!self.busy() && !self.mouse_sync_active(), egui::Button::new("撤销修改")).clicked() { self.editor.discard(&self.selected); }
                        ui.label(RichText::new(format!("{count} 项待保存")).size(12.0).color(ACCENT));
                    });
                }
            });
        });
        let running = self.states.get(&self.selected).copied().unwrap_or(0) != 0;
        let width = ctx.screen_rect().width();
        let compact = width < COMPACT_WIDTH;
        egui::SidePanel::left("task_navigation")
            .default_width(if compact { 168.0 } else { 196.0 })
            .width_range(152.0..=230.0)
            .frame(panel_frame(PANEL))
            .show(ctx, |ui| self.task_navigation(ui, compact));
        if !compact {
            egui::SidePanel::right("workspace_details")
                .default_width((width * 0.36).min(460.0))
                .width_range(300.0..=width * 0.45)
                .frame(panel_frame(PANEL))
                .show(ctx, |ui| self.workspace_panel(ui, ctx, false, running));
        }
        egui::CentralPanel::default().frame(panel_frame(BACKGROUND)).show(ctx, |ui| {
            if compact {
                self.workspace_panel(ui, ctx, true, running);
            } else {
                self.settings_panel(ui);
            }
        });
        self.show_config_name_dialog(ctx);
        if let Some(mut backend) = self.capture_backend_draft {
            use crate::app_settings::{AppSettings, CaptureBackend};
            let mut open = true;
            let mut close = false;
            egui::Window::new("截图模式").open(&mut open).collapsible(false).resizable(false)
                .default_width(400.0).show(ctx, |ui| {
                ui.radio_value(&mut backend, CaptureBackend::Gdi, "GDI（默认）");
                ui.add(egui::Label::new("直接使用 Rust GDI 获取游戏窗口画面。").wrap());
                ui.radio_value(&mut backend, CaptureBackend::Auto, "自动（WGC 优先）");
                ui.add(egui::Label::new("优先使用 Windows 图形捕获（WGC）。系统不支持 WGC 或暂时取不到画面时，自动回退到 GDI。").wrap());
                if backend == CaptureBackend::Wgc {
                    ui.small("当前通过环境变量启用了仅 WGC 模式。");
                }
                ui.add_space(6.0);
                ui.add(egui::Label::new("保存后对所有配置下次启动时生效。运行预览继续使用 GDI。").wrap());
                ui.horizontal(|ui| {
                    if ui.add_enabled(backend != CaptureBackend::Wgc, egui::Button::new("保存")).clicked() {
                        let settings = AppSettings { capture_backend: backend };
                        match settings.save(&self.update_root) {
                            Ok(()) => {
                                self.app_settings = settings;
                                self.error = None;
                                self.message = "截图模式已保存，下次启动配置时生效".into();
                                close = true;
                            }
                            Err(error) => self.error = Some(error),
                        }
                    }
                    if ui.button("取消").clicked() { close = true; }
                });
            });
            self.capture_backend_draft = (open && !close).then_some(backend);
        }
        if self.show_update {
            self.update_dialog(ctx);
        }
    }
}

impl Desktop {
    fn update_dialog(&mut self, ctx: &egui::Context) {
        if let UpdateStatus::Checking(result) = &self.update_status {
            match result.try_recv() {
                Ok(result) => self.update_status = UpdateStatus::Checked(result),
                Err(TryRecvError::Disconnected) => {
                    self.update_status = UpdateStatus::Checked(Err("版本检查已中断，请重试。".into()));
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let checking = matches!(self.update_status, UpdateStatus::Checking(_));
        let mut open = true;
        let mut window = egui::Window::new("更新软件").collapsible(false).resizable(false)
            .default_width(330.0);
        if !checking {
            window = window.open(&mut open);
        }
        window.show(ctx, |ui| {
            let previous = self.update_source.clone();
            ui.add_enabled_ui(!checking, |ui| {
                egui::Grid::new("update_source_options").spacing([14.0, 8.0]).show(ui, |ui| {
                    ui.label("更新地址");
                    egui::ComboBox::from_id_salt("update_platform").width(128.0)
                        .selected_text(self.update_source.platform.label()).show_ui(ui, |ui| {
                            for platform in Platform::ALL {
                                ui.selectable_value(&mut self.update_source.platform, platform, platform.label());
                            }
                        });
                    ui.end_row();
                    ui.label("更新分支");
                    egui::ComboBox::from_id_salt("update_branch").width(128.0)
                        .selected_text(self.update_source.branch.name()).show_ui(ui, |ui| {
                            for branch in Branch::ALL {
                                ui.selectable_value(&mut self.update_source.branch, branch, branch.name());
                            }
                        });
                    ui.end_row();
                });
            });
            if self.update_source != previous {
                self.update_status = UpdateStatus::Idle;
            }
            ui.add_space(8.0);
            let ready = match &self.update_status {
                UpdateStatus::Idle => false,
                UpdateStatus::Checking(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("正在检查更新…");
                    });
                    false
                }
                UpdateStatus::Checked(Ok(Some(plan))) => {
                    ui.colored_label(SUCCESS, format!("发现更新 {}", plan.label()));
                    if let Some(reason) = plan.release_reason() {
                        ui.label(reason);
                        ui.label("请下载包含此更新的 Windows 基础包。");
                        ui.hyperlink_to("前往 GitHub Releases", RELEASES_URL);
                        false
                    } else {
                        ui.label("确认后将停止当前任务，并应用已检查的 Git 提交。");
                        true
                    }
                }
                UpdateStatus::Checked(Ok(None)) => {
                    ui.label("没有可应用的新提交。");
                    false
                }
                UpdateStatus::Checked(Err(error)) => {
                    ui.add(egui::Label::new(RichText::new(error).color(DANGER)).wrap());
                    false
                }
            };
            ui.horizontal(|ui| {
                if ui.add_enabled(!checking, egui::Button::new("检查更新")).clicked() {
                    let (sender, receiver) = mpsc::channel();
                    let result = self.update_source.save(&self.update_root).and_then(|()| {
                        self.worker.tx.send(Work::CheckUpdate(self.update_source.clone(), sender))
                            .map_err(|_| "无法启动版本检查。".to_string())
                    });
                    self.update_status = match result {
                        Ok(()) => UpdateStatus::Checking(receiver),
                        Err(error) => UpdateStatus::Checked(Err(error)),
                    };
                }
                if !ready && ui.add_enabled(!checking, egui::Button::new("恢复默认")).clicked() {
                    self.update_source = Source::default();
                    self.update_status = UpdateStatus::Idle;
                }
                if ready {
                    let can_update = !self.busy() && !self.mouse_sync_active() && self.editor.total() == 0;
                    let confirm = ui.add_enabled(can_update, primary_button("确认更新"));
                    if confirm.on_disabled_hover_text("请先保存或撤销未保存的修改，并关闭鼠标同步。").clicked() {
                        let status = std::mem::replace(&mut self.update_status, UpdateStatus::Idle);
                        if let UpdateStatus::Checked(Ok(Some(plan))) = status {
                            match self.worker.tx.send(Work::InstallUpdate(plan)) {
                                Ok(()) => {
                                    self.show_update = false;
                                    self.updating = true;
                                    self.online = false;
                                    self.states.clear();
                                    self.executions.clear();
                                    self.message = "正在应用肝肝鼠更新…".into();
                                }
                                Err(_) => self.update_status = UpdateStatus::Checked(Err("无法启动更新。".into())),
                            }
                        }
                    }
                }
                if ui.add_enabled(!checking, egui::Button::new("关闭")).clicked() {
                    self.show_update = false;
                }
            });
        });
        if !open || !self.show_update {
            self.show_update = false;
            self.update_status = UpdateStatus::Idle;
            self.update_source = Source::load(&self.update_root).unwrap_or_default();
        }
    }
}
