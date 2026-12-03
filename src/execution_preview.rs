use crate::{native, runtime::Worker};
use eframe::egui;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 24);
const WINDOW_RETRY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Preview {
    target: Option<(String, bool)>,
    id: u64,
    invalidated: bool,
    error: Option<String>,
    frame: Option<egui::TextureHandle>,
    window: Option<Window>,
    next_frame: Option<Instant>,
    next_lookup: Option<Instant>,
}

#[derive(PartialEq, Eq)]
struct Window {
    hwnd: usize,
    pid: u32,
    title: String,
}

impl Preview {
    pub fn select(&mut self, worker: &Worker, config: &str, online: bool, running: bool, visible: bool) {
        let target = (online && visible && !config.is_empty()).then_some((config, running));
        if !self.invalidated
            && self.target.as_ref().map(|(name, running)| (name.as_str(), *running)) == target
        {
            return;
        }
        let was_live = self.target.as_ref().is_some_and(|(_, running)| *running);
        self.target = target.map(|(name, running)| (name.to_owned(), running));
        self.reset_target();
        self.invalidated = false;
        match target {
            Some((name, true)) => self.request(worker, name, "live"),
            Some((_, false)) => self.next_lookup = Some(Instant::now()),
            None if online && was_live => self.request(worker, "", "off"),
            None => {}
        }
    }

    pub fn reset_target(&mut self) {
        native::release_preview_capture();
        self.id += 1;
        self.invalidated = true;
        self.error = None;
        self.frame = None;
        self.window = None;
        self.next_frame = None;
        self.next_lookup = None;
    }

    fn request(&self, worker: &Worker, config: &str, mode: &str) {
        worker.request(json!({"command":"preview", "config":config, "mode":mode, "id":self.id}));
    }

    pub fn receive(&mut self, event: &Value) {
        let Some((_, running)) = self.target else { return };
        if self.invalidated || event["id"].as_u64() != Some(self.id) {
            return;
        }
        if event["event"] == "response" && event["ok"] == true && running {
            return;
        }
        let data = &event["data"];
        let window = data["hwnd"].as_u64()
            .zip(data["pid"].as_u64())
            .and_then(|(hwnd, pid)| Some(Window {
                hwnd: hwnd.try_into().ok()?,
                pid: pid.try_into().ok()?,
                title: data["title"].as_str().unwrap_or_default().to_owned(),
            }));
        if self.window != window {
            native::release_preview_capture();
            self.window = window;
            self.next_frame = None;
            self.frame = None;
        }
        self.error = event["error"].as_str().or_else(|| data["error"].as_str()).map(str::to_owned);
        if !running && self.window.is_none() {
            self.next_lookup = Some(Instant::now() + WINDOW_RETRY);
        }
    }

    fn refresh(&mut self, ctx: &egui::Context, worker: &Worker) {
        let Some((name, running)) = &self.target else { return };
        let now = Instant::now();
        let Some(window) = &self.window else {
            if let Some(due) = self.next_lookup {
                if now >= due {
                    self.next_lookup = None;
                    self.request(worker, name, "idle");
                } else {
                    ctx.request_repaint_after(due - now);
                }
            }
            return;
        };
        let due = self.next_frame.unwrap_or(now);
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }

        match native::capture_preview(window.hwnd, window.pid) {
            Ok((width, height, rgb)) => {
                self.error = None;
                let pixels = egui::ColorImage::from_rgb([width, height], &rgb);
                if let Some(image) = &mut self.frame {
                    image.set(pixels, egui::TextureOptions::LINEAR);
                } else {
                    self.frame = Some(ctx.load_texture("execution_preview", pixels, egui::TextureOptions::LINEAR));
                }
            }
            Err(error) => {
                native::release_preview_capture();
                self.frame = None;
                self.error = Some(error);
                let retry = Instant::now() + WINDOW_RETRY;
                if *running {
                    self.next_frame = Some(retry);
                } else {
                    self.window = None;
                    self.next_frame = None;
                    self.next_lookup = Some(retry);
                }
                ctx.request_repaint_after(WINDOW_RETRY);
                return;
            }
        }

        let next = due + FRAME_INTERVAL;
        let next = if next > now { next } else { now + FRAME_INTERVAL };
        self.next_frame = Some(next);
        ctx.request_repaint_after(next.saturating_duration_since(Instant::now()));
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        worker: &Worker,
        running: bool,
        dirty: bool,
    ) {
        self.refresh(ui.ctx(), worker);
        let width = ui.available_width();
        let height = (width * 9.0 / 16.0).min(304.0);
        let (stage, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        if let Some(image) = &self.frame {
            ui.painter().rect_filled(stage, 6.0, egui::Color32::from_rgb(26, 38, 52));
            let size = image.size_vec2();
            let scale = (width / size.x).min(height / size.y);
            let image_rect = egui::Rect::from_center_size(stage.center(), size * scale);
            egui::Image::new((image.id(), size * scale)).rounding(6.0).paint_at(ui, image_rect);
            if let Some(window) = &self.window {
                let title = if window.title.is_empty() { "无标题" } else { &window.title };
                ui.add(egui::Label::new(egui::RichText::new(title).small()).truncate())
                    .on_hover_text(format!("{title}\nHWND {:#X} · PID {}", window.hwnd, window.pid));
            }
        } else {
            ui.painter().rect_filled(stage, 6.0, egui::Color32::from_rgb(239, 243, 247));
            let message = self.error.as_deref().unwrap_or(if running {
                "等待任务绑定窗口…"
            } else if self.target.is_some() {
                "正在查找配置的目标窗口…"
            } else {
                "等待运行环境连接…"
            });
            let label = egui::Label::new(message).wrap().halign(egui::Align::Center);
            let mut placeholder = ui.new_child(egui::UiBuilder::new()
                .max_rect(stage.shrink(12.0))
                .layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
            placeholder.set_clip_rect(ui.clip_rect().intersect(stage));
            placeholder.add(label);
            if self.error.is_some() {
                response.on_hover_text(message);
            }
        }
        if dirty && !running {
            ui.small("预览使用已保存的配置。");
        }
    }
}
