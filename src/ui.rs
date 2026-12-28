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
    path::PathBuf,
    sync::Arc,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    controls::{Icon, switch, tool},
    glass::{Backdrop, Renderer, Surface},
    overlay,
    pipeline::Rate,
};
const MINT: Color32 = Color32::from_rgb(48, 209, 88);
const RED: Color32 = Color32::from_rgb(255, 69, 58);
fn rule(ui: &mut Ui) {
    ui.separator();
}
fn fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    for (name, family, files) in [
        (
            "system",
            FontFamily::Proportional,
            [
                "/Library/Fonts/SF-Pro-Text-Regular.otf",
                "C:/Windows/Fonts/segoeui.ttf",
            ],
        ),
        (
            "code",
            FontFamily::Monospace,
            [
                "/Library/Fonts/SF-Mono-Regular.otf",
                "C:/Windows/Fonts/consola.ttf",
            ],
        ),
        (
            "display",
            FontFamily::Name("display".into()),
            [
                "/Library/Fonts/SF-Pro-Display-Semibold.otf",
                "C:/Windows/Fonts/seguisb.ttf",
            ],
        ),
    ] {
        if let Some(bytes) = files.iter().find_map(|f| std::fs::read(f).ok()) {
            fonts
                .font_data
                .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, name.into());
        } else if name == "display" {
            fonts
                .families
                .insert(family, fonts.families[&FontFamily::Proportional].clone());
        }
    }
    ctx.set_fonts(fonts);
}
fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}
fn theme(ctx: &Context, dark: bool, reduced: bool) {
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.override_text_color = Some(if dark {
        Color32::from_rgb(245, 245, 247)
    } else {
        Color32::from_rgb(29, 29, 31)
    });
    v.panel_fill = if dark {
        Color32::from_gray(10)
    } else {
        Color32::from_rgb(245, 245, 247)
    };
    v.window_fill = if dark {
        Color32::from_rgb(28, 28, 30)
    } else {
        Color32::WHITE
    };
    v.hyperlink_color = if dark {
        Color32::from_rgb(10, 132, 255)
    } else {
        Color32::from_rgb(0, 122, 255)
    };
    v.selection.bg_fill = v.hyperlink_color.gamma_multiply(0.25);
    v.selection.stroke = Stroke::new(1.5_f32, v.hyperlink_color);
    v.window_corner_radius = 18.into();
    v.widgets.inactive.corner_radius = 8.into();
    v.widgets.hovered.corner_radius = 8.into();
    v.widgets.active.corner_radius = 8.into();
    v.widgets.noninteractive.fg_stroke.color = v.text_color();
    v.widgets.inactive.bg_fill = if dark {
        Color32::from_rgb(44, 44, 46)
    } else {
        Color32::from_gray(235)
    };
    ctx.style_mut(|s| {
        s.visuals = v;
        s.animation_time = if reduced { 0. } else { 0.15 };
        s.spacing.item_spacing = vec2(8., 8.);
        s.spacing.button_padding = vec2(12., 6.);
        for style in [TextStyle::Body, TextStyle::Button] {
            s.text_styles.insert(style, FontId::proportional(14.));
        }
        s.text_styles.insert(TextStyle::Heading, display(18.));
    });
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
    Encoder(anyhow::Result<Recorder>),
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
    surface: Option<Surface>,
    texture: Option<TextureHandle>,
    settings: bool,
    more: bool,
    compact: bool,
    style: Option<(bool, bool)>,
    profile: Option<crate::profile::Profile>,
    history: std::collections::VecDeque<[f32; 3]>,
    last_sample: Instant,
    render: Rate,
    render_fps: f32,
    activity: Instant,
    slow: u32,
    lite: bool,
    #[cfg(feature = "ui-smoke")]
    smoke: u32,
    rec: Option<Recorder>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    notice: Option<(String, Color32, Instant)>,
    filters: bool,
    query: String,

    problem: Option<String>,
    opening: bool,
    saving: Option<thread::JoinHandle<()>>,
    snapshot: Option<thread::JoinHandle<()>>,
}
impl Studio {
    pub fn new(ctx: &Context, problem: Option<String>) -> Self {
        fonts(ctx);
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
            surface: None,
            settings: false,
            more: false,
            compact: false,
            style: None,
            profile: crate::profile::Profile::requested(),
            history: std::collections::VecDeque::with_capacity(60),
            last_sample: Instant::now(),
            render: Rate::default(),
            render_fps: 0.,
            activity: Instant::now(),
            slow: 0,
            lite: false,
            #[cfg(feature = "ui-smoke")]
            smoke: 0,

            problem,
            opening: false,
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
        self.activity = Instant::now();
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
        self.history.clear();
        self.video = None;
        self.texture = None;
        self.paused = false;
        self.activity = Instant::now();
    }
    fn record(&mut self) {
        if self.rec.is_some() {
            self.finish();
            return;
        }
        if self.video.is_some() && !self.opening {
            self.opening = true;
            let tx = self.tx.clone();
            thread::spawn(move || {
                let _ = tx.send(Event::Encoder(Recorder::begin(&destination("mp4"))));
            });
        }
    }
    fn snap(&mut self) {
        if let Some(frame) = &self.video {
            let p = frame.pixels.clone();
            let objects = frame.objects.clone();
            let opts = self.opts.clone();
            let tx = self.tx.clone();
            self.snapshot = Some(thread::spawn(move || {
                let file = destination("png");
                let mut rgb = p.rgb.clone();
                if opts.annotate {
                    overlay::Overlay::new().paint(&mut rgb, &objects, &opts);
                }
                let _ = tx.send(Event::Notice(
                    media::screenshot(&rgb, &file).map(|_| "Screenshot saved to Captures".into()),
                ));
            }));
        }
    }
    fn poll(&mut self, ctx: &Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Encoder(result) => {
                    self.opening = false;
                    match result {
                        Ok(r)
                            if !self.paused
                                && !self.stopping
                                && self.video.is_some()
                                && self.pipe.is_some() =>
                        {
                            if let Some(p) = &self.pipe {
                                *p.recorder.lock().unwrap() = r.sink();
                            }
                            self.rec = Some(r);
                        }
                        Ok(r) => {
                            thread::spawn(move || drop(r));
                        }
                        Err(e) => self.tell(Err(e)),
                    }
                }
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
                if (self.surface.is_none() || self.opts.solid || self.lite)
                    && (self.texture.is_none()
                        || self
                            .video
                            .as_ref()
                            .is_none_or(|old| old.pixels.time != frame.pixels.time))
                {
                    let img = ColorImage::from_rgb([W, H], &frame.pixels.rgb);
                    match &mut self.texture {
                        Some(tex) => tex.set_partial([0, 0], img, TextureOptions::LINEAR),
                        None => {
                            self.texture =
                                Some(ctx.load_texture("camera", img, TextureOptions::LINEAR))
                        }
                    }
                }
                if self.last_sample.elapsed() >= Duration::from_millis(200) {
                    if self.history.len() == 60 {
                        self.history.pop_front();
                    }
                    self.history
                        .push_back([frame.fps, frame.latency, frame.objects.len() as f32]);
                    self.last_sample = Instant::now();
                }
                self.video = Some(frame);
            }
        }
        if self.stopping
            || self.scanning
            || self.opening
            || self.saving.is_some()
            || self.snapshot.is_some()
            || self
                .notice
                .as_ref()
                .is_some_and(|(_, _, t)| t.elapsed().as_secs() < 7)
        {
            ctx.request_repaint_after(Duration::from_millis(100));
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
                                ui.label("No matching categories");
                            }
                        });
                });
            });
    }

    #[cfg(feature = "ui-smoke")]
    fn smoke_test(&mut self, ctx: &Context) {
        let Some(path) = std::env::var_os("VIGIL_SMOKE_PNG") else {
            return;
        };
        ctx.request_repaint();
        if self.scanning {
            return;
        }
        self.smoke += 1;
        if self.smoke == 1 {
            self.opts = Options::default();
            let mode = std::env::var("VIGIL_MODE").unwrap_or_default();
            self.opts.appearance = if mode.contains("light") { 1 } else { 2 };
            self.opts.stats = false;
            self.opts.hide = false;
            self.opts.solid = mode.contains("solid");
            self.settings = mode.contains("settings");
            if mode.contains("full") {
                self.fullscreen(ctx);
            }
            if mode.contains("scale") {
                ctx.set_zoom_factor(1.25);
            }
            if let Ok(file) = std::env::var("VIGIL_FIXTURE") {
                let mut canvas = image::RgbImage::new(W as u32, H as u32);
                let photo = image::open(file)
                    .unwrap()
                    .thumbnail(W as u32, H as u32)
                    .into_rgb8();
                image::imageops::replace(
                    &mut canvas,
                    &photo,
                    ((W as u32 - photo.width()) / 2) as i64,
                    ((H as u32 - photo.height()) / 2) as i64,
                );
                let pixels = media::sample(canvas.into_raw());
                let mut detector = crate::vision::Detector::new(&self.opts).unwrap();
                let (objects, latency) = detector.detect(&pixels.rgb, &self.opts).unwrap();
                self.video = Some(Video {
                    pixels,
                    objects: objects.into(),
                    latency,
                    fps: 0.,
                    capture: 0.,
                    age: 0.,
                    completed: 0,
                    accelerated: false,
                });
            }
        }
        if self.smoke == 45 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let saved = ctx.input(|i| {
            i.events.iter().any(|event| {
                if let eframe::egui::Event::Screenshot { image, .. } = event {
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                    image::save_buffer(
                        &path,
                        &bytes,
                        image.width() as u32,
                        image.height() as u32,
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                    true
                } else {
                    false
                }
            })
        });
        if saved || self.smoke > 160 {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
    fn fullscreen(&mut self, ctx: &Context) {
        self.full = !self.full;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.full));
    }
    fn folder(&mut self) {
        if let Err(e) = std::process::Command::new(if cfg!(windows) {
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
    }
    fn options(&mut self, ui: &mut Ui) {
        let idle = self.pipe.is_none();

        ui.separator();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.strong("General");
                switch(ui, "Hide controls when idle", &mut self.opts.hide);
                switch(ui, "Performance overlay", &mut self.opts.stats);
                rule(ui);
                ui.strong("Camera");
                ui.add_enabled_ui(idle, |ui| {
                    switch(ui, "Try 60 FPS at 720p", &mut self.opts.fast_camera);
                    if ui
                        .add_enabled(!self.scanning, Button::new("Refresh cameras"))
                        .clicked()
                    {
                        self.scan();
                    }
                });
                if !idle {
                    ui.small("Stop the camera to change input or model.");
                }
                rule(ui);
                ui.strong("Detection");
                ui.spacing_mut().slider_width = 112.;
                ui.add(
                    Slider::new(&mut self.opts.confidence, 0.05..=0.95)
                        .fixed_decimals(2)
                        .text("Confidence"),
                );
                ui.add(
                    Slider::new(&mut self.opts.iou, 0.05..=0.95)
                        .fixed_decimals(2)
                        .text("IoU threshold"),
                );
                if ui
                    .button(format!(
                        "Categories    {} / {}",
                        self.opts.enabled.iter().filter(|&&x| x).count(),
                        CLASSES.len()
                    ))
                    .clicked()
                {
                    self.filters = true;
                }
                if ui.button("Reset detection settings").clicked() {
                    let d = Options::default();
                    self.opts.confidence = d.confidence;
                    self.opts.iou = d.iou;
                    self.opts.enabled.fill(true);
                }
                rule(ui);
                ui.strong("Model");
                ui.label("YOLOv8n  ·  Open Images V7  ·  FP32");
                ui.add_enabled_ui(idle, |ui| {
                    let names: [&str; SIZES.len()] =
                        ["Turbo", "Speed", "Balanced", "Detail", "Precision"];
                    let fmt = |n| {
                        format!(
                            "{}    {} × {}",
                            names[SIZES.iter().position(|&x| x == n).unwrap_or(1)],
                            n,
                            crate::vision::height(n)
                        )
                    };
                    ComboBox::from_id_salt("model")
                        .width(240.)
                        .selected_text(fmt(self.opts.size))
                        .show_ui(ui, |ui| {
                            for n in SIZES {
                                ui.selectable_value(&mut self.opts.size, n, fmt(n));
                            }
                        });
                });
                rule(ui);
                ui.strong("Performance");
                ui.add_enabled_ui(idle, |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.opts.cpu, true, "CPU only");
                        ui.selectable_value(&mut self.opts.cpu, false, "Auto");
                    });
                });
                ui.small("Auto compares the platform accelerator with CPU.");
                rule(ui);
                ui.strong("Appearance");
                ui.horizontal(|ui| {
                    for (i, name) in ["System", "Light", "Dark"].iter().enumerate() {
                        ui.selectable_value(&mut self.opts.appearance, i as u8, *name);
                    }
                });
                switch(ui, "Reduce transparency", &mut self.opts.solid);
                if !self.opts.solid && self.surface.is_none() {
                    ui.small("Restart to enable glass on supported graphics drivers.");
                }
                switch(ui, "Reduce motion", &mut self.opts.reduced);
                switch(ui, "Confidence percentages", &mut self.opts.scores);
                switch(ui, "Tracking IDs", &mut self.opts.ids);
                ui.add(Slider::new(&mut self.opts.opacity, 0.2..=1.).text("Opacity"));
                ui.add(Slider::new(&mut self.opts.width, 1.0..=4.).text("Line width"));
                rule(ui);
                ui.strong("Recording");
                switch(
                    ui,
                    "Include annotations in captures",
                    &mut self.opts.annotate,
                );
                ui.small("PNG photos and H.264 video at 720p, 30 FPS");
                if ui.button("Open Captures").clicked() {
                    self.folder();
                }
                rule(ui);
                ui.strong("Advanced");
                if self.history.len() >= 2 {
                    for (i, label) in ["Inference FPS", "Model time (ms)", "Objects"]
                        .iter()
                        .enumerate()
                    {
                        ui.horizontal(|u| {
                            u.small(*label);
                            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                                let (r, _) = u.allocate_exact_size(vec2(152., 24.), Sense::hover());
                                let max = self.history.iter().fold(1f32, |m, v| m.max(v[i]));
                                let points = self
                                    .history
                                    .iter()
                                    .rev()
                                    .enumerate()
                                    .map(|(j, v)| {
                                        r.right_bottom()
                                            - vec2(
                                                j as f32 * r.width() / 59.,
                                                v[i] * r.height() / max,
                                            )
                                    })
                                    .collect();
                                u.painter().add(Shape::line(
                                    points,
                                    Stroke::new(1.5_f32, u.visuals().hyperlink_color),
                                ));
                            });
                        });
                    }
                }
                ui.label(concat!(
                    "Vigil ",
                    env!("CARGO_PKG_VERSION"),
                    "   ·   ONNX Runtime"
                ));
                if let Some(gl) = &self.surface {
                    ui.monospace(format!(
                        "Upload submit  {:.2} ms",
                        gl.lock().unwrap().upload
                    ));
                }
                if let Some(v) = &self.video {
                    ui.monospace(format!("Result age  {:.1} ms", v.age));
                    ui.label("Detected objects");
                    for o in v.objects.iter() {
                        ui.label(overlay::caption(o, &self.opts));
                    }
                }
            });
    }
    fn backdrop(&self, p: &Painter, rect: Rect, image: Rect, r: u8) {
        if !self.opts.solid
            && !self.lite
            && let (Some(surface), Some(frame)) = (&self.surface, &self.video)
        {
            Backdrop {
                surface,
                pixels: &frame.pixels,
                image,
                dark: self.style.unwrap().0,
            }
            .draw(p, rect, r as f32);
        } else {
            p.rect_filled(rect, r, p.ctx().style().visuals.window_fill);
        }
        p.rect_stroke(
            rect,
            r,
            Stroke::new(
                1_f32,
                p.ctx().style().visuals.text_color().gamma_multiply(0.12),
            ),
            StrokeKind::Inside,
        );
    }
    fn preview(&self, ui: &Ui, image: Rect) {
        let p = ui.painter().with_clip_rect(image);
        let Some(frame) = &self.video else { return };
        if let Some(surface) = &self.surface
            && ((!self.opts.solid && !self.lite) || self.texture.is_none())
        {
            Backdrop {
                surface,
                pixels: &frame.pixels,
                image,
                dark: true,
            }
            .draw(&p, image, 0.);
        } else if let Some(t) = &self.texture {
            p.image(
                t.id(),
                image,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        if !self.opts.detect {
            return;
        }
        let mut taken: Vec<Rect> = Vec::with_capacity(frame.objects.len());
        for o in frame.objects.iter() {
            let [x, y, r, b] = o.bbox;
            let map = |x, y| {
                image.min + vec2(x * image.width() / W as f32, y * image.height() / H as f32)
            };
            let rect = Rect::from_min_max(map(x, y), map(r, b));
            let [red, g, blue] = color(o.class);
            let ink = Color32::from_rgb(red, g, blue).gamma_multiply(self.opts.opacity);
            p.rect_stroke(
                rect,
                5,
                Stroke::new(self.opts.width + 1.5, Color32::from_black_alpha(80)),
                StrokeKind::Middle,
            );
            p.rect_stroke(
                rect,
                5,
                Stroke::new(self.opts.width, ink),
                StrokeKind::Middle,
            );
            let text = p.layout_no_wrap(
                overlay::caption(o, &self.opts),
                FontId::proportional(13.),
                Color32::WHITE,
            );
            let size = text.size() + vec2(20., 8.);
            let left = rect.left().min(image.right() - size.x);
            let mut bounds = Rect::from_min_size(pos2(left, rect.top()), size);
            for y in [
                rect.top() - size.y - 4.,
                rect.bottom() + 4.,
                rect.top() + 4.,
                rect.bottom() - size.y - 4.,
            ] {
                let test = Rect::from_min_size(pos2(left, y), size);
                if image.contains_rect(test) && taken.iter().all(|t| !t.intersects(test)) {
                    bounds = test;
                    break;
                }
            }
            if taken.iter().any(|t| t.intersects(bounds)) || !image.contains_rect(bounds) {
                continue;
            }
            taken.push(bounds);
            p.rect_filled(bounds, 7, Color32::from_black_alpha(198));
            p.circle_filled(bounds.left_center() + vec2(7., 0.), 2.5, ink);
            p.galley(bounds.min + vec2(13., 4.), text, Color32::WHITE);
        }
    }
    fn meters(&mut self, ui: &mut Ui, image: Rect, area: Rect) {
        let Some(v) = &self.video else { return };
        let rect = Rect::from_min_size(
            area.min + vec2(20., 88.),
            vec2(178., if self.compact { 36. } else { 152. }),
        );
        let p = ui.painter();
        self.backdrop(p, rect, image, 16);
        let ink = ui.visuals().text_color();
        let accent = if v.accelerated {
            crate::vision::ACCELERATOR
        } else if v.latency == 0. {
            "Idle"
        } else {
            "CPU"
        };
        let rate = |x: f32| {
            if x > 0. && !self.paused {
                format!("{x:.1}")
            } else {
                "—".into()
            }
        };
        let rows = [
            ("Objects", v.objects.len().to_string()),
            ("Capture FPS", rate(v.capture)),
            ("Inference FPS", rate(v.fps)),
            ("Render FPS", rate(self.render_fps)),
            (
                "Inference",
                if v.latency > 0. {
                    format!("{:.1} ms", v.latency)
                } else {
                    "—".into()
                },
            ),
            ("Backend", accent.into()),
        ];
        for (i, (key, val)) in rows
            .iter()
            .take(if self.compact { 1 } else { 6 })
            .enumerate()
        {
            let at = rect.min + vec2(14., 18. + i as f32 * 23.);
            p.text(
                at,
                Align2::LEFT_CENTER,
                *key,
                FontId::proportional(13.),
                ink,
            );
            p.text(
                pos2(rect.right() - 14., at.y),
                Align2::RIGHT_CENTER,
                val,
                FontId::monospace(13.),
                ink,
            );
        }
        if ui
            .interact(rect, Id::new("stats"), Sense::click())
            .on_hover_text("Expand or collapse performance")
            .clicked()
        {
            self.compact = !self.compact;
        }
    }
    fn controls(&mut self, ui: &mut Ui, image: Rect, area: Rect) {
        let ctx = ui.ctx().clone();
        let running = self.pipe.is_some();
        let ready = self.video.is_some();
        let head = Rect::from_min_size(area.min + vec2(20., 16.), vec2(area.width() - 40., 56.));
        self.backdrop(ui.painter(), head, image, 22);
        let row = |ui: &mut Ui, r: Rect| {
            ui.new_child(
                UiBuilder::new()
                    .max_rect(r)
                    .layout(Layout::left_to_right(Align::Center)),
            )
        };
        let mut top = row(ui, head.shrink2(vec2(16., 8.)));
        top.label(RichText::new("Vigil").font(display(25.)));
        top.add_space(8.);
        let status = if ready && !running {
            "Sample image"
        } else if self.stopping {
            "Stopping"
        } else if self.paused {
            "Paused"
        } else if ready {
            if self.opts.detect {
                "Detecting"
            } else {
                "Live"
            }
        } else if running {
            "Starting"
        } else {
            "Standby"
        };
        let (dot, _) = top.allocate_exact_size(Vec2::splat(8.), Sense::hover());
        top.painter().circle_filled(
            dot.center(),
            4.,
            if self.paused {
                Color32::from_rgb(255, 214, 10)
            } else if ready {
                MINT
            } else {
                Color32::GRAY
            },
        );
        top.label(RichText::new(status).size(13.));
        top.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if tool(ui, Icon::Expand, "Fullscreen (F11)", self.full, true) {
                self.fullscreen(&ctx);
            }
            if tool(ui, Icon::Settings, "Settings", self.settings, true) {
                self.settings = !self.settings;
                self.more = false;
            }
            if tool(ui, Icon::Chart, "Performance", self.opts.stats, true) {
                self.opts.stats = !self.opts.stats;
            }
            if !running && tool(ui, Icon::Refresh, "Refresh cameras", false, !self.scanning) {
                self.scan();
            }
            ui.add_enabled_ui(!running && !self.scanning, |ui| {
                let title = if self.scanning {
                    "Finding cameras…"
                } else {
                    self.cameras
                        .get(self.selected)
                        .map_or("No camera", |c| c.name.as_str())
                };
                ComboBox::from_id_salt("camera")
                    .selected_text(title)
                    .truncate()
                    .width(176.)
                    .show_ui(ui, |ui| {
                        for (i, c) in self.cameras.iter().enumerate() {
                            ui.selectable_value(&mut self.selected, i, &c.name);
                        }
                    });
            });
        });
        let dock = Rect::from_center_size(area.center_bottom() - vec2(0., 56.), vec2(336., 64.));
        self.backdrop(ui.painter(), dock, image, 32);
        let mut bar = row(ui, dock.shrink2(vec2(18., 12.)));
        let u = &mut bar;
        let can_start = !self.cameras.is_empty() && !self.scanning && self.problem.is_none();
        if tool(
            u,
            if running { Icon::Stop } else { Icon::Camera },
            if running {
                "Stop camera"
            } else {
                "Start camera"
            },
            running,
            !self.stopping && (running || can_start),
        ) {
            if running {
                self.stop();
            } else {
                self.start(&ctx);
            }
        }
        if tool(
            u,
            if self.paused {
                Icon::Resume
            } else {
                Icon::Pause
            },
            if self.paused { "Resume" } else { "Pause" },
            self.paused,
            ready && !self.stopping,
        ) {
            self.paused = !self.paused;
            if self.paused {
                self.finish();
            }
            if let Some(p) = &self.pipe {
                p.paused.store(self.paused, Ordering::Release);
            }
        }
        if tool(u, Icon::Detect, "Object detection", self.opts.detect, true) {
            self.opts.detect = !self.opts.detect;
        }
        if tool(
            u,
            Icon::Track,
            "Track objects",
            self.opts.track && self.opts.detect,
            self.opts.detect,
        ) {
            self.opts.track = !self.opts.track;
        }
        if tool(
            u,
            Icon::Photo,
            "Save screenshot",
            false,
            ready && self.snapshot.is_none(),
        ) {
            self.snap();
        }
        let recording = self.rec.is_some();
        if tool(
            u,
            Icon::Record,
            if recording {
                "Finish recording"
            } else {
                "Record video"
            },
            recording,
            ready && !self.paused && !self.opening && self.saving.is_none(),
        ) {
            self.record();
        }
        if tool(u, Icon::More, "More options", self.more, true) {
            self.more = !self.more;
            self.settings = false;
        }
        if self.more {
            let r = Rect::from_center_size(dock.center() - vec2(0., 96.), vec2(232., 108.));
            self.backdrop(ui.painter(), r, image, 20);
            let mut menu = ui.new_child(UiBuilder::new().max_rect(r.shrink(14.)));
            if menu.button("Filter object categories").clicked() {
                self.filters = true;
                self.more = false;
            }
            menu.horizontal(|u| {
                if tool(u, Icon::Folder, "Open Captures", false, true)
                    || u.button("Open Captures").clicked()
                {
                    self.folder();
                    self.more = false;
                }
            });
        }
    }
}
impl eframe::App for Studio {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(surface), Some(gl)) = (&self.surface, gl) {
            surface.lock().unwrap().destroy(gl);
        }
    }
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let tick = Instant::now();
        self.poll(ctx);
        #[cfg(target_os = "macos")]
        for action in crate::macos::commands(ctx) {
            let live = self.video.is_some() && !self.stopping;
            match action {
                0 | 9 => {
                    if action == 9 {
                        self.settings = true;
                        self.more = false;
                    }
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                1 if self.pipe.is_some() && !self.stopping => self.stop(),
                1 if self.pipe.is_none()
                    && !self.scanning
                    && self.problem.is_none()
                    && !self.cameras.is_empty() =>
                {
                    self.start(ctx)
                }
                2 if live => {
                    self.paused = !self.paused;
                    if self.paused {
                        self.finish();
                    }
                    if let Some(p) = &self.pipe {
                        p.paused.store(self.paused, Ordering::Release);
                    }
                }
                3 => self.opts.detect = !self.opts.detect,
                4 if self.opts.detect => self.opts.track = !self.opts.track,
                5 if live && self.snapshot.is_none() => self.snap(),
                6 if live && !self.paused && self.saving.is_none() && !self.opening => {
                    self.record()
                }
                7 => self.folder(),
                8 => self.opts.stats = !self.opts.stats,
                10 => self.fullscreen(ctx),
                11 => ctx.send_viewport_cmd(ViewportCommand::Close),
                _ => self.tell(Err(anyhow::anyhow!(
                    "Command unavailable. Check camera and detection settings."
                ))),
            }
            self.activity = Instant::now();
        }

        if let Some(mut run) = self.profile.take() {
            ctx.request_repaint_after(Duration::from_secs(1));
            if !self.scanning && !run.started && !self.cameras.is_empty() {
                self.opts = Options {
                    solid: run.solid,
                    hide: false,
                    ..Default::default()
                };
                self.start(ctx);
                run.started = true;
            }
            if run.tick(
                self.video.as_ref(),
                self.surface.as_ref(),
                frame.info().cpu_usage,
                self.lite,
            ) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            self.profile = Some(run);
        }
        #[cfg(feature = "ui-smoke")]
        self.smoke_test(ctx);
        let dark = match self.opts.appearance {
            1 => false,
            2 => true,
            _ => ctx.system_theme() != Some(Theme::Light),
        };
        if self.style != Some((dark, self.opts.reduced)) {
            theme(ctx, dark, self.opts.reduced);
            self.style = Some((dark, self.opts.reduced));
        }
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            self.fullscreen(ctx);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.filters {
                self.filters = false;
            } else if self.settings || self.more {
                self.settings = false;
                self.more = false;
            } else if self.full {
                self.fullscreen(ctx);
            }
        }
        if ctx.input(|i| {
            i.pointer.delta() != Vec2::ZERO
                || i.pointer.any_down()
                || i.events
                    .iter()
                    .any(|e| matches!(e, eframe::egui::Event::Key { .. }))
        }) {
            self.activity = Instant::now();
        }
        let visible = !self.opts.hide
            || self.video.is_none()
            || self.paused
            || self.settings
            || self.filters
            || self.more
            || self.activity.elapsed().as_secs_f32() < 3.;
        let fade = ctx.animate_bool_with_time(
            Id::new("chrome"),
            visible,
            if self.opts.reduced { 0. } else { 0.22 },
        );
        if !ctx.will_discard() {
            self.render_fps = self.render.tick();
        }
        if self.video.is_some() && !self.paused {
            let load = frame.info().cpu_usage.unwrap_or(0.);
            self.slow = if load > 0.014 {
                (self.slow + 3).min(120)
            } else {
                self.slow.saturating_sub(1)
            };
            if self.slow > 60 {
                self.lite = true;
            } else if self.slow == 0 {
                self.lite = false;
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                let area = ui.max_rect();
                let image = Rect::from_center_size(
                    area.center(),
                    vec2(W as f32, H as f32)
                        * (area.width() / W as f32).min(area.height() / H as f32),
                );
                let ink = ui.visuals().text_color();
                if self.video.is_some() {
                    self.preview(ui, image);
                    if self.opts.stats {
                        self.meters(ui, image, area);
                    }
                } else {
                    let c = area.center();
                    let running = self.pipe.is_some();
                    let title = if self.stopping {
                        "Stopping camera"
                    } else if running {
                        "Opening camera"
                    } else if self.scanning {
                        "Finding cameras"
                    } else if self.cameras.is_empty() {
                        "No camera found"
                    } else {
                        "Camera is off"
                    };
                    ui.painter().text(
                        c - vec2(0., 48.),
                        Align2::CENTER_CENTER,
                        title,
                        display(22.),
                        ink,
                    );
                    ui.painter().text(
                        c - vec2(0., 12.),
                        Align2::CENTER_CENTER,
                        "Video and detections stay on this device",
                        FontId::proportional(14.),
                        ink.gamma_multiply(0.76),
                    );
                    if !running && !self.scanning {
                        let has = !self.cameras.is_empty();
                        let rect = Rect::from_center_size(c + vec2(0., 40.), vec2(156., 40.));
                        if ui
                            .put(
                                rect,
                                Button::new(
                                    RichText::new(if has {
                                        "Start camera"
                                    } else {
                                        "Refresh cameras"
                                    })
                                    .color(Color32::WHITE)
                                    .size(15.),
                                )
                                .fill(Color32::from_rgb(0, 104, 218))
                                .corner_radius(20),
                            )
                            .clicked()
                        {
                            if has && self.problem.is_none() {
                                self.start(ctx);
                            } else {
                                self.scan();
                            }
                        }
                    }
                }
                if fade > 0. {
                    let mut layer = ui.new_child(UiBuilder::new().max_rect(area));
                    layer.set_opacity(fade);
                    self.controls(&mut layer, image, area);
                }
                if let Some(r) = &self.rec {
                    let s = r.start.elapsed().as_secs();
                    let rect =
                        Rect::from_center_size(area.center_top() + vec2(0., 100.), vec2(104., 32.));
                    ui.painter()
                        .rect_filled(rect, 16, Color32::from_black_alpha(212));
                    ui.painter()
                        .circle_filled(rect.left_center() + vec2(16., 0.), 5., RED);
                    ui.painter().text(
                        rect.center() + vec2(8., 0.),
                        Align2::CENTER_CENTER,
                        format!("{:02}:{:02}", s / 60, s % 60),
                        FontId::monospace(14.),
                        Color32::WHITE,
                    );
                }
                if let Some((msg, c)) = self.problem.as_ref().map(|s| (s, RED)).or_else(|| {
                    self.notice
                        .as_ref()
                        .filter(|(_, c, t)| *c == RED || t.elapsed().as_secs() < 6)
                        .map(|(s, c, _)| (s, *c))
                }) {
                    let text = ui.painter().layout(
                        msg.clone(),
                        FontId::proportional(14.),
                        Color32::WHITE,
                        area.width().min(520.) - 48.,
                    );
                    let r = Rect::from_center_size(
                        area.center_bottom() - vec2(0., 132.),
                        text.size() + vec2(44., 20.),
                    );
                    ui.painter().rect_filled(r, 14, Color32::from_gray(28));
                    ui.painter()
                        .circle_filled(r.left_center() + vec2(14., 0.), 4., c);
                    ui.painter()
                        .galley(r.min + vec2(28., 10.), text, Color32::WHITE);
                }
            });
        let a = ctx.animate_bool_with_time_and_easing(
            Id::new("preferences"),
            self.settings,
            if self.opts.reduced { 0. } else { 0.24 },
            |x| (1. - (1. + 7. * x) * (-7. * x).exp()) / (1. - 8. * (-7f32).exp()),
        );
        if a > 0. {
            Area::new(Id::new("settings"))
                .order(Order::Middle)
                .anchor(Align2::RIGHT_TOP, vec2(-20. + (1. - a) * 32., 84.))
                .show(ctx, |ui| {
                    ui.set_opacity(a);
                    Frame::window(ui.style()).inner_margin(16).show(ui, |ui| {
                        ui.set_width(296.);
                        ui.set_max_height(ctx.screen_rect().height() - 144.);
                        ui.horizontal(|ui| {
                            ui.heading("Settings");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if tool(ui, Icon::Close, "Close settings", false, true) {
                                    self.settings = false;
                                }
                            });
                        });
                        self.options(ui);
                    });
                });
        }
        self.categories(ctx);
        if let Some(prof) = &mut self.profile {
            prof.ui = tick.elapsed().as_secs_f64() * 1000.;
        }
        if let Some(p) = &self.pipe
            && let Ok(mut cfg) = p.options.try_lock()
            && **cfg != self.opts
        {
            *cfg = Arc::new(self.opts.clone());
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
        if self.profile.is_some() {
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
        .with_inner_size([1184., 720.])
        .with_min_inner_size([640., 420.]);
    eframe::run_native(
        "Vigil  |  Object detection",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| {
            let mut app = Studio::new(&cc.egui_ctx, problem);
            if std::env::args().any(|s| s == "--safe") {
                app.opts.solid = true;
                app.opts.cpu = true;
            } else if !app.opts.solid
                || app.profile.as_ref().is_some_and(|p| !p.solid)
                || cfg!(feature = "ui-smoke")
            {
                app.surface = cc.gl.as_ref().and_then(|g| {
                    Renderer::create(g)
                        .map_err(|e| log::warn!("Glass unavailable: {e}"))
                        .ok()
                });
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
