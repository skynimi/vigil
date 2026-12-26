use crate::{
    H, W, data,
    media::{self, Camera, Recorder},
    overlay::color,
    pipeline::{Frame as Video, Pipeline},
    vision::{CLASSES, Options, SIZES},
};
use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::*;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const BG: Color32 = Color32::from_rgb(12, 15, 20);
const PANEL: Color32 = Color32::from_rgb(21, 25, 33);
const BORDER: Color32 = Color32::from_rgb(43, 50, 62);
const FIELD: Color32 = Color32::from_rgb(33, 40, 51);
const MUTED: Color32 = Color32::from_rgb(152, 165, 183);
const WHITE: Color32 = Color32::from_rgb(235, 241, 248);
const MINT: Color32 = Color32::from_rgb(77, 232, 184);
const BLUE: Color32 = Color32::from_rgb(123, 182, 255);
const VIOLET: Color32 = Color32::from_rgb(194, 157, 255);
const RED: Color32 = Color32::from_rgb(255, 115, 130);
fn txt(s: impl Into<String>, size: f32, c: Color32) -> RichText {
    RichText::new(s).size(size).color(c)
}
fn card(pad: i8) -> Frame {
    Frame::new()
        .inner_margin(pad)
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(12)
}
fn btn(s: &str, w: f32, c: Color32) -> Button<'_> {
    Button::new(txt(s, 14., if c == MINT { BG } else { WHITE }).strong())
        .fill(c)
        .stroke(Stroke::NONE)
        .min_size(vec2(w, 34.))
        .corner_radius(7)
}
fn label(ui: &mut Ui, s: &str) {
    ui.label(txt(s, 13., MUTED));
}
fn heading(ui: &mut Ui, s: &str) {
    ui.label(txt(s, 17., WHITE).strong());
}
fn rule(ui: &mut Ui) {
    ui.add_space(5.);
    ui.separator();
    ui.add_space(5.);
}
fn slider(ui: &mut Ui, title: &str, x: &mut f32, tip: &str) {
    ui.horizontal(|ui| {
        ui.label(txt(title, 14., WHITE)).on_hover_text(tip);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(txt(format!("{:.0}%", *x * 100.), 14., MINT).monospace());
        });
    });
    ui.spacing_mut().slider_width = ui.available_width() - 2.;
    ui.add(
        Slider::new(x, 0.05..=0.95)
            .step_by(0.01)
            .show_value(false)
            .trailing_fill(true),
    )
    .on_hover_text(tip);
}
fn focus(p: &Painter, c: Pos2, s: f32, ink: Color32) {
    for i in [-1., 1.] {
        for j in [-1., 1.] {
            let tip = c + vec2(i, j) * s;
            p.line_segment(
                [tip, tip - vec2(i * s * 0.52, 0.)],
                Stroke::new(2.5_f32, ink),
            );
            p.line_segment(
                [tip, tip - vec2(0., j * s * 0.52)],
                Stroke::new(2.5_f32, ink),
            );
        }
    }
    p.circle_filled(c, s * 0.32, ink);
}
fn captures() -> PathBuf {
    data().join("Captures")
}
fn destination(ext: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    captures().join(format!("Vigil-{ts}.{ext}"))
}
enum Event {
    Devices(anyhow::Result<Vec<Camera>>),
    Notice(anyhow::Result<String>),
    Finalized(anyhow::Result<String>),
}
pub struct Studio {
    opts: Options,
    cameras: Vec<Camera>,
    selected: usize,
    scanning: bool,
    paused: bool,
    stopping: bool,
    full: bool,
    pipe: Option<Pipeline>,
    video: Option<Video>,
    texture: Option<TextureHandle>,
    rec: Option<Recorder>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    notice: Option<(String, Color32, Instant)>,
    filters: bool,
    query: String,
    history: VecDeque<[f32; 3]>,
    last: Instant,
    problem: Option<String>,
    saving: Option<thread::JoinHandle<()>>,
    snapshot: Option<thread::JoinHandle<()>>,
}
impl Studio {
    pub fn new(ctx: &Context, problem: Option<String>) -> Self {
        let mut style = (*ctx.style()).clone();
        style.visuals = Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = PANEL;
        style.visuals.faint_bg_color = FIELD;
        style.visuals.extreme_bg_color = BG;
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        style.visuals.widgets.inactive.weak_bg_fill = FIELD;
        style.visuals.widgets.inactive.bg_fill = FIELD;
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 59, 72);
        style.visuals.selection.bg_fill = Color32::from_rgb(31, 99, 86);
        style.visuals.selection.stroke = Stroke::new(1.0_f32, MINT);
        style.visuals.override_text_color = Some(WHITE);
        style.spacing.item_spacing = vec2(8., 7.);
        style.spacing.button_padding = vec2(10., 7.);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        ctx.set_style(style);
        let opts = std::fs::read(data().join("settings-v1.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Options>(&b).ok())
            .filter(Options::valid)
            .unwrap_or_default();
        let (tx, rx) = unbounded();
        let mut app = Self {
            opts,
            cameras: vec![],
            selected: 0,
            scanning: false,
            paused: false,
            stopping: false,
            full: false,
            pipe: None,
            video: None,
            texture: None,
            rec: None,
            tx,
            rx,
            notice: None,
            filters: false,
            query: String::new(),
            history: VecDeque::new(),
            last: Instant::now(),
            problem,
            saving: None,
            snapshot: None,
        };
        app.scan();
        app
    }
    fn scan(&mut self) {
        self.scanning = true;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Event::Devices(media::cameras()));
        });
    }
    fn tell(&mut self, result: anyhow::Result<String>) {
        let (text, ink) = match result {
            Ok(s) => (s, MINT),
            Err(e) => {
                log::error!("{e:#}");
                (format!("{e:#}"), RED)
            }
        };
        self.notice = Some((text, ink, Instant::now()));
    }
    fn start(&mut self, ctx: &Context) {
        let Some(cam) = self.cameras.get(self.selected).cloned() else {
            return;
        };
        self.opts.camera = cam.name.clone();
        self.notice = None;
        self.history.clear();
        self.paused = false;
        self.pipe = Some(Pipeline::start(ctx.clone(), cam, self.opts.clone()));
    }
    fn finish(&mut self) {
        if let Some(mut rec) = self.rec.take() {
            let tx = self.tx.clone();
            self.saving = Some(thread::spawn(move || {
                let r = rec.finish().map(|_| {
                    format!(
                        "Video saved to Captures  ·  {} queue drops",
                        rec.dropped.load(Ordering::Relaxed)
                    )
                });
                let _ = tx.send(Event::Finalized(r));
            }));
        }
    }
    fn stop(&mut self) {
        self.finish();
        if let Some(pipe) = &mut self.pipe {
            pipe.cancel();
            self.stopping = true;
        }
        self.video = None;
        self.texture = None;
        self.paused = false;
        self.history.clear();
    }
    fn record(&mut self) {
        if self.rec.is_some() {
            self.finish();
            return;
        }
        if let Some(frame) = &self.video {
            match Recorder::begin(&destination("mp4")) {
                Ok(mut r) => {
                    r.push(frame.pixels.clone());
                    if let Some(p) = &self.pipe {
                        *p.recorder.lock().unwrap() = r.sink();
                    }
                    self.rec = Some(r);
                }
                Err(e) => self.tell(Err(e)),
            }
        }
    }
    fn snap(&mut self) {
        if let Some(frame) = &self.video {
            let p = frame.pixels.clone();
            let tx = self.tx.clone();
            self.snapshot = Some(thread::spawn(move || {
                let file = destination("png");
                let _ = tx.send(Event::Notice(
                    media::screenshot(&p.rgb, &file).map(|_| "Screenshot saved to Captures".into()),
                ));
            }));
        }
    }
    fn poll(&mut self, ctx: &Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Devices(list) => {
                    self.scanning = false;
                    self.cameras = list.unwrap_or_else(|e| {
                        self.tell(Err(e));
                        vec![]
                    });
                    self.selected = self
                        .cameras
                        .iter()
                        .position(|c| c.name == self.opts.camera)
                        .unwrap_or(0);
                }
                Event::Notice(msg) => {
                    self.snapshot.take();
                    self.tell(msg);
                }
                Event::Finalized(msg) => {
                    self.saving.take();
                    self.tell(msg);
                }
            }
        }
        if self.rec.as_ref().is_some_and(Recorder::failed) {
            self.finish();
        }
        if let Some(p) = &self.pipe {
            if let Ok(e) = p.errors.try_recv() {
                self.tell(Err(anyhow::anyhow!(e)));
                self.stop();
            } else if p.finished() {
                if let Ok(e) = p.errors.try_recv() {
                    self.tell(Err(anyhow::anyhow!(e)));
                }
                self.stop();
                self.pipe = None;
                self.stopping = false;
            } else if !self.stopping
                && !self.paused
                && let Ok(frame) = p.frames.try_recv()
            {
                let img = ColorImage::from_rgb([W, H], &frame.pixels.rgb);
                match &mut self.texture {
                    Some(tex) => tex.set(img, TextureOptions::LINEAR),
                    None => {
                        self.texture = Some(ctx.load_texture("camera", img, TextureOptions::LINEAR))
                    }
                }
                if self.last.elapsed() >= Duration::from_millis(200) {
                    if self.history.len() == 60 {
                        self.history.pop_front();
                    }
                    self.history
                        .push_back([frame.fps, frame.latency, frame.objects.len() as f32]);
                    self.last = Instant::now();
                }
                self.video = Some(frame);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(if self.stopping || self.scanning {
            100
        } else {
            400
        }));
    }
    fn sidebar(&mut self, ui: &mut Ui) {
        let idle = self.pipe.is_none();
        heading(ui, "Video source");
        ui.add_enabled_ui(idle, |ui| {
            let name = if self.scanning {
                "Scanning…".into()
            } else {
                self.cameras
                    .get(self.selected)
                    .map_or("No camera found".into(), |cam| cam.name.clone())
            };
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("camera")
                    .width(ui.available_width() - 50.)
                    .selected_text(name)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (i, c) in self.cameras.iter().enumerate() {
                            let title = if c.index == 0 && !cfg!(target_os = "macos") {
                                c.name.clone()
                            } else {
                                format!("{} ({})", c.name, c.index + 1)
                            };
                            if ui.selectable_value(&mut self.selected, i, title).clicked() {
                                self.opts.camera = c.name.clone();
                            }
                        }
                    });
                if ui
                    .add_enabled(!self.scanning, btn("↻", 40., FIELD))
                    .on_hover_text("Refresh cameras")
                    .clicked()
                {
                    self.scan();
                }
            });
        });
        rule(ui);
        heading(ui, "Inference");
        ui.add_enabled_ui(idle, |ui| {
            label(ui, "Performance preset");
            let selected = SIZES.iter().position(|n| *n == self.opts.size).unwrap_or(1);
            let names = [
                #[cfg(target_os = "macos")]
                "Turbo   ·   256 px",
                "Speed   ·   320 px",
                "Balanced   ·   416 px",
                "Detail   ·   512 px",
                "Precision   ·   640 px",
            ];
            #[cfg(target_os = "macos")]
            let names: [&str; SIZES.len()] = names;
            ComboBox::from_id_salt("size")
                .selected_text(names[selected])
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (i, &n) in SIZES.iter().enumerate() {
                        ui.selectable_value(&mut self.opts.size, n, names[i]);
                    }
                });
            label(ui, "Execution provider");
            let auto = if cfg!(windows) {
                "Auto   ·   DirectML / CPU"
            } else if cfg!(target_os = "macos") {
                "Auto   ·   Core ML / CPU"
            } else {
                "Auto   ·   CPU"
            };
            ComboBox::from_id_salt("provider")
                .selected_text(if self.opts.cpu { "CPU only" } else { auto })
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.opts.cpu, false, auto);
                    ui.selectable_value(&mut self.opts.cpu, true, "CPU only");
                });
        });
        if !idle {
            label(ui, "Stop to change source or preset.");
        }
        rule(ui);
        heading(ui, "Detection");
        slider(
            ui,
            "Confidence",
            &mut self.opts.confidence,
            "Ignore class predictions below this score",
        );
        slider(
            ui,
            "IoU threshold",
            &mut self.opts.iou,
            "Lower values suppress more overlapping boxes within a class",
        );
        rule(ui);
        let enabled = self.opts.enabled.iter().filter(|v| **v).count();
        if ui
            .add(btn(
                &format!("Categories    {enabled} / {}     ›", CLASSES.len()),
                ui.available_width(),
                FIELD,
            ))
            .clicked()
        {
            self.filters = true;
        }
        if enabled == 0 {
            ui.label(txt("All categories hidden", 13., RED));
        }
        ui.add_space(4.);
        if ui.small_button("Reset detection settings").clicked() {
            self.opts.confidence = Options::default().confidence;
            self.opts.iou = 0.45;
            self.opts.enabled.fill(true);
        }
    }
    fn categories(&mut self, ctx: &Context) {
        Window::new("Object categories")
            .open(&mut self.filters)
            .collapsible(false)
            .resizable(false)
            .default_width(460.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.query)
                            .hint_text("Search categories")
                            .desired_width(245.),
                    );
                    if ui.button("All").clicked() {
                        self.opts.enabled.fill(true)
                    }
                    if ui.button("None").clicked() {
                        self.opts.enabled.fill(false)
                    }
                });
                rule(ui);
                ScrollArea::vertical().max_height(340.).show(ui, |ui| {
                    Grid::new("classes")
                        .num_columns(2)
                        .min_col_width(206.)
                        .spacing([8., 9.])
                        .show(ui, |ui| {
                            let mut j = 0;
                            let q = self.query.trim().to_lowercase();
                            for (i, &name) in CLASSES
                                .iter()
                                .enumerate()
                                .filter(|(_, name)| name.contains(&q))
                            {
                                ui.checkbox(&mut self.opts.enabled[i], name);
                                j += 1;
                                if j % 2 == 0 {
                                    ui.end_row();
                                }
                            }
                            if j == 0 {
                                label(ui, "No matching categories");
                            }
                        });
                });
            });
    }

    fn dashboard(&self, ui: &mut Ui) {
        let vals = self.video.as_ref().map(|v| {
            [
                if self.paused {
                    "Paused".into()
                } else if v.fps == 0. {
                    "…".into()
                } else {
                    format!("{:.1}", v.fps)
                },
                format!("{:.1} ms", v.latency),
                v.objects.len().to_string(),
            ]
        });
        ui.columns(3, |cols| {
            for (i, col) in cols.iter_mut().enumerate() {
                card(12).show(col, |ui| {
                    ui.set_min_width(ui.available_width());
                    let ink = [MINT, BLUE, VIOLET][i];
                    ui.label(txt(
                        ["Frame rate  /  FPS", "Inference", "Objects"][i],
                        13.,
                        MUTED,
                    ));
                    ui.label(
                        txt(vals.as_ref().map_or("—", |v| v[i].as_str()), 23., WHITE).strong(),
                    );
                    let bounds = ui.min_rect();
                    let span = bounds.width() * 0.38;
                    let end = bounds.right_bottom() - vec2(0., 4.);
                    let max = self
                        .history
                        .iter()
                        .map(|p| p[i])
                        .fold([30., 30., 4.][i], f32::max);
                    let plot: Vec<_> = self
                        .history
                        .iter()
                        .enumerate()
                        .map(|(j, p)| {
                            end - vec2(
                                span * (self.history.len() - 1 - j) as f32 / 59.,
                                p[i] / max * 23.,
                            )
                        })
                        .collect();
                    ui.painter()
                        .line_segment([end - vec2(span, 0.), end], Stroke::new(1.0_f32, BORDER));
                    if plot.len() > 1 {
                        ui.painter()
                            .add(Shape::line(plot, Stroke::new(1.8_f32, ink)));
                    }
                });
            }
        });
    }
    fn preview(&mut self, ui: &mut Ui, ctx: &Context) {
        let running = self.pipe.is_some();
        let status = if self.stopping {
            "Stopping"
        } else if self.paused {
            "Paused"
        } else if self.video.is_some() {
            "Live"
        } else if running {
            "Starting"
        } else {
            "Standby"
        };
        ui.horizontal(|ui| {
            heading(ui, "Camera preview");
            ui.label(txt(
                format!("  •  {status}"),
                13.,
                if self.video.is_some() && !self.paused {
                    MINT
                } else {
                    MUTED
                },
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(rec) = &self.rec {
                    let s = rec.start.elapsed().as_secs();
                    ui.label(
                        txt(format!("•  REC  {:02}:{:02}", s / 60, s % 60), 14., RED).monospace(),
                    );
                } else {
                    let backend = self.video.as_ref().map_or("", |v| {
                        if v.accelerated {
                            if cfg!(target_os = "macos") {
                                "   /   Core ML"
                            } else {
                                "   /   DirectML"
                            }
                        } else {
                            "   /   CPU"
                        }
                    });
                    label(ui, &format!("1280 × 720{backend}"));
                }
            });
        });
        ui.add_space(4.);
        let w = ui.available_width();
        let h = (w * 9. / 16.).min((ctx.screen_rect().height() - 370.).max(270.));
        let (area, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 9, Color32::from_rgb(8, 11, 15));
        let c = area.center();
        if let Some(tex) = &self.texture {
            let image = Rect::from_center_size(c, vec2(16., 9.) * (w / 16.).min(h / 9.));
            painter.image(
                tex.id(),
                image,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            if self.paused {
                painter.rect_filled(
                    Rect::from_center_size(c, vec2(116., 40.)),
                    9,
                    Color32::from_black_alpha(210),
                );
                painter.text(
                    c,
                    Align2::CENTER_CENTER,
                    "Paused",
                    FontId::proportional(16.),
                    WHITE,
                );
            }
        } else {
            for x in -24..=24 {
                for y in -16..=16 {
                    let delta = vec2(x as f32, y as f32) * 28.;
                    if delta.length() > 110. {
                        painter.circle_filled(c + delta, 1., Color32::from_rgb(33, 41, 51));
                    }
                }
            }
            let icon = c - vec2(0., 37.);
            painter.circle_filled(icon, 36., Color32::from_rgb(14, 37, 36));
            focus(&painter, icon, 16., MINT);
            let (title, desc) = if self.stopping {
                ("Stopping camera", "Releasing the video source…")
            } else if running {
                ("Starting detection", "Preparing the model and camera…")
            } else if self.scanning {
                ("Finding cameras", "Checking local video devices…")
            } else if self.cameras.is_empty() {
                (
                    "No camera found",
                    "Connect a camera and refresh the video source.",
                )
            } else {
                (
                    "Ready to detect",
                    "Start the camera to see tracked objects here.",
                )
            };
            painter.text(
                c + vec2(0., 26.),
                Align2::CENTER_CENTER,
                title,
                FontId::proportional(21.),
                WHITE,
            );
            painter.text(
                c + vec2(0., 53.),
                Align2::CENTER_CENTER,
                desc,
                FontId::proportional(14.),
                MUTED,
            );
        }
        ui.add_space(5.);
        ui.horizontal(|ui| {
            if !running {
                if ui
                    .add_enabled(
                        !self.scanning && !self.cameras.is_empty() && self.problem.is_none(),
                        btn("▶   Start camera", 138., MINT),
                    )
                    .clicked()
                {
                    self.start(ctx)
                }
            } else if ui
                .add_enabled(
                    !self.stopping && self.video.is_some(),
                    btn(if self.paused { "▶  Resume" } else { "Pause" }, 112., MINT),
                )
                .clicked()
            {
                self.paused = !self.paused;
                if self.paused {
                    self.finish();
                }
                if let Some(p) = &self.pipe {
                    p.paused.store(self.paused, Ordering::Release);
                }
            }
            if ui
                .add_enabled(running && !self.stopping, btn("■   Stop", 81., FIELD))
                .clicked()
            {
                self.stop();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let rec = self.rec.is_some();
                if ui
                    .add_enabled(
                        self.video.is_some() && !self.paused && self.saving.is_none(),
                        btn(
                            if rec {
                                "End recording"
                            } else if self.saving.is_some() {
                                "Saving…"
                            } else {
                                "•   Record"
                            },
                            105.,
                            if rec {
                                Color32::from_rgb(140, 40, 60)
                            } else {
                                FIELD
                            },
                        ),
                    )
                    .clicked()
                {
                    self.record();
                }
                if ui
                    .add_enabled(
                        self.video.is_some() && self.snapshot.is_none(),
                        btn("Screenshot", 103., FIELD),
                    )
                    .clicked()
                {
                    self.snap();
                }
            });
        });
    }
    fn fullscreen(&mut self, ctx: &Context) {
        self.full = !self.full;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.full));
    }
}
impl eframe::App for Studio {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        #[cfg(feature = "ui-smoke")]
        if let Some(path) = std::env::var_os("VIGIL_SMOKE_PNG")
            && !self.scanning
        {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            let saved = ctx.input(|i| {
                for event in &i.events {
                    if let eframe::egui::Event::Screenshot { image, .. } = event {
                        let pixels: Vec<u8> =
                            image.pixels.iter().flat_map(|c| c.to_array()).collect();
                        image::save_buffer(
                            &path,
                            &pixels,
                            image.width() as u32,
                            image.height() as u32,
                            image::ColorType::Rgba8,
                        )
                        .unwrap();
                        return true;
                    }
                }
                false
            });
            if saved {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::F11) || (self.full && i.key_pressed(Key::Escape))) {
            self.fullscreen(ctx);
        }
        TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(22, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                    focus(ui.painter(), rect.center(), 12., MINT);
                    ui.label(txt("Vigil", 23., WHITE).strong());
                    ui.add_space(8.);
                    ui.separator();
                    ui.add_space(8.);
                    label(ui, "Object detection");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(btn(
                                if self.full {
                                    "Exit fullscreen"
                                } else {
                                    "Fullscreen"
                                },
                                104.,
                                FIELD,
                            ))
                            .on_hover_text("F11")
                            .clicked()
                        {
                            self.fullscreen(ctx);
                        }
                        if ui
                            .add(btn("Captures", 88., FIELD))
                            .on_hover_text(captures().display().to_string())
                            .clicked()
                            && let Err(e) = std::process::Command::new(if cfg!(windows) {
                                "explorer.exe"
                            } else if cfg!(target_os = "macos") {
                                "/usr/bin/open"
                            } else {
                                "xdg-open"
                            })
                            .arg(captures())
                            .spawn()
                        {
                            self.tell(Err(e.into()));
                        }
                        ui.add_space(10.);
                        ui.label(txt("•  Local processing", 13., MINT));
                    });
                });
            });
        TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(22, 8)),
            )
            .show(ctx, |ui| {
                if let Some(msg) = &self.problem {
                    ui.label(txt(msg, 13., RED));
                } else if let Some((s, c, t)) = &self.notice
                    && (t.elapsed().as_secs() < 6 || *c == RED)
                {
                    ui.label(txt(s, 13., *c));
                } else {
                    ui.horizontal(|ui| {
                        label(
                            ui,
                            &format!(
                                "YOLOv8n OIV7     /     {} × {}     /     ONNX Runtime",
                                self.opts.size,
                                crate::vision::height(self.opts.size)
                            ),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            label(ui, concat!("Vigil   ", env!("CARGO_PKG_VERSION")));
                        });
                    });
                }
            });
        SidePanel::right("settings")
            .resizable(false)
            .exact_width(282.)
            .frame(
                Frame::new()
                    .inner_margin(Margin {
                        left: 0,
                        right: 18,
                        top: 18,
                        bottom: 16,
                    })
                    .fill(BG),
            )
            .show(ctx, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    card(16).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.sidebar(ui);
                    });
                });
            });
        CentralPanel::default()
            .frame(Frame::new().inner_margin(18).fill(BG))
            .show(ctx, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    card(15).show(ui, |ui| {
                        self.preview(ui, ctx);
                    });
                    ui.add_space(6.);
                    self.dashboard(ui);
                    ui.add_space(8.);
                    ui.horizontal_wrapped(|ui| {
                        label(ui, "Tracked objects");
                        if let Some(v) = &self.video {
                            if v.objects.is_empty() {
                                label(ui, "None in frame");
                            }
                            for o in &v.objects {
                                let [r, g, b] = color(o.class);
                                Frame::new()
                                    .fill(PANEL)
                                    .corner_radius(6)
                                    .inner_margin(Margin::symmetric(8, 4))
                                    .show(ui, |ui| {
                                        ui.label(txt(
                                            format!(
                                                "{}  #{}   {:.0}%",
                                                CLASSES[o.class],
                                                o.id,
                                                o.score * 100.
                                            ),
                                            13.,
                                            Color32::from_rgb(r, g, b),
                                        ));
                                    });
                            }
                        } else {
                            label(ui, "—");
                        }
                    });
                });
            });
        self.categories(ctx);
        if let Some(p) = &self.pipe
            && let Ok(mut o) = p.options.lock()
        {
            o.confidence = self.opts.confidence;
            o.iou = self.opts.iou;
            o.enabled.clone_from(&self.opts.enabled);
        }
    }
}
impl Drop for Studio {
    fn drop(&mut self) {
        self.finish();
        self.pipe.take();
        for h in [self.saving.take(), self.snapshot.take()]
            .into_iter()
            .flatten()
        {
            let _ = h.join();
        }
        #[cfg(feature = "ui-smoke")]
        if std::env::var_os("VIGIL_SMOKE_PNG").is_some() {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.opts)
            && let Err(e) = std::fs::write(data().join("settings-v1.json"), bytes)
        {
            log::warn!("Save preferences: {e}");
        }
    }
}
pub fn launch(problem: Option<String>) -> anyhow::Result<()> {
    let viewport = ViewportBuilder::default()
        .with_inner_size([1180., 790.])
        .with_min_inner_size([940., 600.]);
    eframe::run_native(
        "Vigil  |  Object detection",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(Studio::new(&cc.egui_ctx, problem)))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
