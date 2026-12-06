use super::{primary_button, Desktop, ACCENT, DANGER, INK, MUTED, PANEL, SUCCESS, SURFACE};
use eframe::egui::{self, Color32, RichText};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct MouseSyncSelection {
    targets: HashSet<String>,
    primary: Option<String>,
}

impl MouseSyncSelection {
    pub(crate) fn select_all(&mut self, targets: Vec<String>, primary: Option<&str>) {
        self.targets = targets.into_iter().collect();
        self.primary = primary.map(str::to_owned);
    }

    fn controls(&mut self, ui: &mut egui::Ui, windows: &[Window], editable: bool, active: bool, running: bool) -> Option<Value> {
        let targets: Vec<_> = windows.iter().filter(|window| self.targets.contains(&window.target))
            .map(|window| window.target.as_str()).collect();
        ui.horizontal_wrapped(|ui| {
            ui.strong("鼠标同步");
            ui.small(format!("已选 {} 个", targets.len()));
        });
        if active {
            return ui.add_enabled(editable, egui::Button::new("关闭鼠标同步")).clicked()
                .then(|| json!({"command": "mouse_sync_end"}));
        }
        let request = ui.horizontal_wrapped(|ui| {
            let can_start = editable && !running;
            let start = ui.add_enabled(can_start && targets.len() >= 2, egui::Button::new("开启鼠标同步")).clicked();
            let start_all = ui.add_enabled(can_start, egui::Button::new("一键全部同步"))
                .on_hover_text("同步所有已恢复显示的游戏窗口。相同客户区尺寸的窗口会同步左键点击、长按、拖动和滚轮。")
                .clicked();
            if self.primary.is_some() && ui.add_enabled(editable, egui::Button::new("恢复任意窗口触发").small()).clicked() {
                self.primary = None;
            }
            let primary = self.primary.as_deref().filter(|primary| targets.contains(primary));
            if start_all {
                return Some(json!({"command": "mouse_sync_begin", "all_windows": true, "primary": self.primary}));
            }
            start.then(|| json!({"command": "mouse_sync_begin", "targets": targets, "primary": primary}))
        }).inner;
        if running {
            ui.small("请先停止所有配置，再开启鼠标同步。");
        } else {
            ui.small("勾选至少两个窗口。画面宽高各允许相差 1 像素，可指定主窗口。");
        }
        request
    }

    fn window_controls(&mut self, ui: &mut egui::Ui, window: &Window, editable: bool) {
        let mut marked = self.targets.contains(&window.target);
        if ui.add_enabled(editable, egui::Checkbox::new(&mut marked, "同步")).changed() {
            if marked {
                self.targets.insert(window.target.clone());
            } else {
                self.targets.remove(&window.target);
                if self.primary.as_deref() == Some(&window.target) {
                    self.primary = None;
                }
            }
        }
        if marked {
            if self.primary.as_deref() == Some(&window.target) {
                ui.colored_label(ACCENT, "主窗口");
            } else if ui.add_enabled(editable, egui::Button::new("设为主窗口").small()).clicked() {
                self.primary = Some(window.target.clone());
            }
        }
    }
}

pub(crate) struct Arrangement {
    snapshot: Option<Snapshot>,
    device: String,
    quarters: bool,
    columns: i32,
    gap: i32,
    margin: i32,
    excluded: HashSet<String>,
    close_targets: HashSet<String>,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self {
            snapshot: None,
            device: String::new(),
            quarters: false,
            columns: 3,
            gap: 0,
            margin: 0,
            excluded: HashSet::new(),
            close_targets: HashSet::new(),
        }
    }
}

#[derive(Deserialize)]
struct Snapshot {
    monitors: Vec<Monitor>,
    windows: Vec<Window>,
}

#[derive(Deserialize)]
struct Monitor {
    device: String,
    work: [i32; 4],
}

#[derive(Deserialize)]
struct Window {
    target: String,
    title: String,
    hwnd: u64,
    bound_to: Option<String>,
    frame: [i32; 2],
    minimized: bool,
    maximized: bool,
    fixed_position: bool,
}

impl Window {
    fn label(&self) -> &str {
        self.bound_to.as_deref().unwrap_or(&self.title)
    }

    fn unavailable(&self) -> Option<&'static str> {
        if self.minimized { Some("已最小化") }
        else if self.maximized { Some("已最大化") }
        else if self.fixed_position { Some("运行中 · 固定坐标") }
        else { None }
    }
}

fn size(rect: [i32; 4]) -> [i32; 2] {
    [rect[2] - rect[0], rect[3] - rect[1]]
}

fn quarter_cells([left, top, right, bottom]: [i32; 4]) -> [[i32; 4]; 4] {
    let left_width = (right - left) / 2;
    let top_height = (bottom - top) / 2;
    let right_width = right - left - left_width;
    let bottom_height = bottom - top - top_height;
    let middle_x = left + left_width;
    let middle_y = top + top_height;
    [
        [left, top, left_width, top_height],
        [middle_x, top, right_width, top_height],
        [left, middle_y, left_width, bottom_height],
        [middle_x, middle_y, right_width, bottom_height],
    ]
}

fn grid_cells(work: [i32; 4], columns: i32, gap: i32, margin: i32, windows: &[&Window]) -> Vec<[i32; 4]> {
    let count = windows.len() as i32;
    if count == 0 {
        return Vec::new();
    }
    let [width, height] = size(work);
    let rows = (count + columns - 1) / columns;
    let cell_width = (width - 2 * margin - (columns - 1) * gap) / columns;
    let max_cell_height = (height - 2 * margin - (rows - 1) * gap) / rows;
    let tallest = windows.iter().map(|window| {
        let [frame_width, frame_height] = window.frame;
        ((cell_width - frame_width) * 9 + 15) / 16 + frame_height
    }).max().unwrap_or(0);
    let cell_height = max_cell_height.min(tallest);
    (0..count).map(|index| [
        work[0] + margin + index % columns * (cell_width + gap),
        work[1] + margin + index / columns * (cell_height + gap),
        cell_width,
        cell_height,
    ]).collect()
}

fn fit_window([_, _, width, height]: [i32; 4], [frame_width, frame_height]: [i32; 2]) -> Option<[i32; 2]> {
    let client_width = (width - frame_width).min((height - frame_height) * 16 / 9);
    (client_width >= 2).then(|| [client_width + frame_width, (client_width * 9 + 8) / 16 + frame_height])
}

impl Arrangement {
    pub(super) fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub(crate) fn update(&mut self, data: Value) -> Result<(), serde_json::Error> {
        let mut snapshot: Snapshot = serde_json::from_value(data)?;
        snapshot.monitors.retain(|monitor| size(monitor.work).iter().all(|&value| value > 0));
        snapshot.windows.sort_by(|a, b| a.label().cmp(b.label()).then(a.hwnd.cmp(&b.hwnd)));
        let targets: HashSet<&str> = snapshot.windows.iter().map(|window| window.target.as_str()).collect();
        self.excluded.retain(|target| targets.contains(target.as_str()));
        self.close_targets.retain(|target| targets.contains(target.as_str()));
        if !snapshot.monitors.iter().any(|monitor| monitor.device == self.device) {
            self.device = snapshot.monitors.first().map(|monitor| monitor.device.clone()).unwrap_or_default();
        }
        self.snapshot = Some(snapshot);
        Ok(())
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        editable: bool,
        states: &HashMap<String, i64>,
        mut sync: Option<&mut MouseSyncSelection>,
        sync_active: bool,
    ) -> Option<Value> {
        let request = ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(editable, egui::Button::new("刷新窗口与屏幕")).clicked() {
                return Some(json!({"command": "window_arrangement"}));
            }
            ui.add_enabled(editable, egui::Button::new(RichText::new("一键关闭全部").color(DANGER)))
                .on_hover_text("关闭当前所有游戏窗口，并停止这些窗口正在运行的配置。")
                .clicked()
                .then(|| json!({"command": "close_windows", "all_windows": true}))
        }).inner;
        if request.is_some() {
            return request;
        }
        let Some(snapshot) = &self.snapshot else {
            ui.small("正在等待窗口列表");
            return None;
        };
        let monitor_label = |monitor: &Monitor| {
            let [width, height] = size(monitor.work);
            let device = monitor.device.trim_start_matches(r"\\.\").replace("DISPLAY", "显示器 ");
            format!("{device} · {width}×{height}")
        };
        let Some(current) = snapshot.monitors.iter().find(|monitor| monitor.device == self.device) else {
            ui.small("未检测到显示器");
            return None;
        };
        egui::ComboBox::from_id_salt("arrangement_monitor").selected_text(monitor_label(current)).show_ui(ui, |ui| {
            for monitor in &snapshot.monitors {
                ui.selectable_value(&mut self.device, monitor.device.clone(), monitor_label(monitor));
            }
        });
        let monitor = snapshot.monitors.iter().find(|monitor| monitor.device == self.device).unwrap_or(current);
        let work = monitor.work;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.quarters, false, "自定义网格");
            ui.selectable_value(&mut self.quarters, true, "四分屏");
            if !self.quarters {
                ui.add(egui::DragValue::new(&mut self.columns).range(1..=16).prefix("每行 "));
                ui.add(egui::DragValue::new(&mut self.gap).range(0..=240).prefix("间距 "));
                ui.add(egui::DragValue::new(&mut self.margin).range(0..=240).prefix("留白 "));
            }
        });

        let windows: Vec<_> = snapshot.windows.iter()
            .filter(|window| window.unavailable().is_none() && !self.excluded.contains(&window.target))
            .collect();
        let [width, height] = size(work);
        let cells = if self.quarters {
            quarter_cells(work).to_vec()
        } else {
            grid_cells(work, self.columns, self.gap, self.margin, &windows)
        };
        let tiles: Option<Vec<_>> = windows.iter().zip(&cells)
            .map(|(window, &cell)| fit_window(cell, window.frame)).collect();
        ui.strong(if self.quarters { "四分屏预览" } else { "网格预览" });
        let scale = (ui.available_width().max(1.0) / width as f32).min(235.0 / height as f32);
        let (canvas, _) = ui.allocate_exact_size(egui::vec2(width as f32, height as f32) * scale, egui::Sense::hover());
        let to_screen = |[x, y]: [i32; 2]| {
            canvas.min + egui::vec2((x - work[0]) as f32, (y - work[1]) as f32) * scale
        };
        let clip = ui.clip_rect().intersect(canvas);
        let painter = ui.painter().with_clip_rect(clip);
        painter.rect_filled(canvas, 7.0, INK);
        for ((window, &[mut x, mut y, cell_width, cell_height]), &[width, height]) in windows.iter().zip(&cells).zip(tiles.iter().flatten()) {
            if self.quarters {
                x += (cell_width - width) / 2;
                y += (cell_height - height) / 2;
            }
            let rect = egui::Rect::from_min_size(to_screen([x, y]), egui::vec2(width as f32, height as f32) * scale);
            let active = window.bound_to.as_ref().is_some_and(|name| states.get(name).copied().unwrap_or(0) != 0);
            let fill = if active { ACCENT } else { Color32::from_rgb(47, 60, 75) };
            painter.rect(rect, 4.0, fill, egui::Stroke::new(1.0_f32, Color32::from_rgb(122, 146, 163)));
            let label = if window.bound_to.is_some() { window.label().to_owned() } else { format!("HWND {:X}", window.hwnd) };
            painter.with_clip_rect(rect.intersect(clip)).text(rect.min + egui::vec2(7.0, 5.0),
                egui::Align2::LEFT_TOP, label, egui::FontId::proportional(12.0), PANEL);
            if rect.height() > 32.0 {
                let [frame_width, frame_height] = window.frame;
                painter.with_clip_rect(rect.intersect(clip)).text(rect.min + egui::vec2(7.0, 19.0),
                    egui::Align2::LEFT_TOP, format!("{}×{}", width - frame_width, height - frame_height),
                    egui::FontId::proportional(11.0), PANEL);
            }
        }
        if tiles.is_none() {
            let message = if self.quarters { "当前显示器工作区太小。" } else { "网格太小，请减少每行窗口数、间距或留白。" };
            ui.colored_label(DANGER, message);
        }
        let can_arrange = if self.quarters { windows.len() == 4 } else { !windows.is_empty() };
        if self.quarters && !can_arrange {
            ui.small("请勾选 4 个窗口参与四分屏。");
        }
        let apply_label = if self.quarters { "应用四分屏" } else { "应用排列" };
        if ui.add_enabled(editable && can_arrange && tiles.is_some(), primary_button(apply_label)).clicked() {
            let positions: Vec<_> = windows.iter().zip(&cells).map(|(window, cell)| {
                json!({"target": window.target, "cell": cell})
            }).collect();
            return Some(json!({"command": "arrange_windows", "device": self.device, "positions": positions, "quarters": self.quarters}));
        }
        ui.separator();
        if let Some(sync) = sync.as_deref_mut() {
            let running = states.values().any(|state| *state != 0);
            if let Some(request) = sync.controls(ui, &snapshot.windows, editable, sync_active, running) {
                return Some(request);
            }
            ui.separator();
        }
        if snapshot.windows.is_empty() {
            ui.small("打开游戏窗口后刷新列表。");
        } else {
            let close_clicked = ui.horizontal_wrapped(|ui| {
                ui.strong(format!("参与排列 · {} / {}", windows.len(), snapshot.windows.len()));
                let count = self.close_targets.len();
                let label = if count == 0 { "关闭窗口".into() } else { format!("关闭窗口 ({count})") };
                ui.add_enabled(editable && count > 0, egui::Button::new(RichText::new(label).color(DANGER)))
                    .on_disabled_hover_text("勾选要关闭的窗口")
                    .on_hover_text("同时关闭勾选的窗口，并停止这些窗口正在运行的配置。")
                    .clicked()
            }).inner;
            if close_clicked {
                let targets: Vec<_> = snapshot.windows.iter().filter(|window| self.close_targets.contains(&window.target))
                    .map(|window| window.target.as_str()).collect();
                return Some(json!({"command": "close_windows", "targets": targets}));
            }
        }
        for window in &snapshot.windows {
            let unavailable = window.unavailable();
            let mut included = unavailable.is_none() && !self.excluded.contains(&window.target);
            egui::Frame::none().fill(SURFACE).rounding(5.0).inner_margin(5.0).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(unavailable.is_none(), egui::Checkbox::new(&mut included, "排列")).changed() {
                        if included {
                            self.excluded.remove(&window.target);
                        } else {
                            self.excluded.insert(window.target.clone());
                        }
                    }
                    ui.label(window.label());
                    ui.small(format!("HWND {:#X}", window.hwnd));
                    if let Some(message) = unavailable {
                        ui.colored_label(DANGER, message);
                    } else if window.bound_to.as_ref().is_some_and(|name| states.get(name).copied().unwrap_or(0) != 0) {
                        ui.colored_label(SUCCESS, "运行中");
                    } else if window.bound_to.is_none() {
                        ui.label(RichText::new("未绑定").small().color(MUTED));
                    }
                    if let Some(sync) = sync.as_deref_mut() {
                        sync.window_controls(ui, window, editable && !sync_active);
                    }
                    let mut close = self.close_targets.contains(&window.target);
                    if ui.add_enabled(editable, egui::Checkbox::new(&mut close, "关闭")).changed() {
                        if close {
                            self.close_targets.insert(window.target.clone());
                        } else {
                            self.close_targets.remove(&window.target);
                        }
                    }
                });
            });
        }
        None
    }
}

impl Desktop {
    pub(super) fn arrangement_panel(&mut self, ui: &mut egui::Ui, editable: bool) -> Option<Value> {
        let sync_active = self.mouse_sync_active();
        #[cfg(windows)]
        let sync = Some(&mut self.mouse_sync_selection);
        #[cfg(not(windows))]
        let sync = None;
        self.arrangement.show(ui, editable, &self.states, sync, sync_active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarters_cover_the_entire_work_area_with_odd_dimensions() {
        assert_eq!(quarter_cells([-1921, -80, 0, 1001]), [
            [-1921, -80, 960, 540], [-961, -80, 961, 540],
            [-1921, 460, 960, 541], [-961, 460, 961, 541],
        ]);
    }

    #[test]
    fn three_columns_resize_windows_even_when_the_last_row_is_incomplete() {
        let window = Window {
            target: "a".into(), title: "Game".into(), hwnd: 1, bound_to: None,
            frame: [0, 0], minimized: false, maximized: false, fixed_position: false,
        };
        let work = [-1920, 0, 0, 1080];
        let cells = grid_cells(work, 3, 0, 0, &[&window; 4]);
        assert_eq!(cells, [
            [-1920, 0, 640, 360], [-1280, 0, 640, 360],
            [-640, 0, 640, 360], [-1920, 360, 640, 360],
        ]);
        assert_eq!(grid_cells(work, 3, 0, 0, &[&window]), [cells[0]]);
        assert_eq!(fit_window(cells[0], [0, 0]), Some([640, 360]));
        assert_eq!(fit_window(cells[0], [10, 30]), Some([596, 360]));
        let cells = grid_cells([-1920, 0, 0, 700], 3, 10, 20, &[&window; 4]);
        let [_, y, _, height] = cells[3];
        assert!(y + height <= 680);
    }
}
