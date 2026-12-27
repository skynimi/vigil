//! Explicit live diagnostic. Retains only timings, never pixels or class names.
use crate::{glass::Surface, pipeline::Frame};
use std::{io::Write, time::Instant};
pub struct Profile {
    pub solid: bool,
    pub started: bool,
    pub ui: f64,
    file: std::fs::File,
    begin: Instant,
    prev: Instant,
    last: Option<Instant>,
    base: u64,
    left: usize,
    rendered: u64,
    done: bool,
}
impl Profile {
    pub fn requested() -> Option<Self> {
        let mut args = std::env::args().skip(1);
        if args.next()?.as_str() != "--profile-camera" {
            return None;
        }
        let solid = match args.next()?.as_str() {
            "solid" => true,
            "glass" => false,
            _ => return None,
        };
        let mut file = std::fs::File::create_new(args.next()?).ok()?;
        writeln!(file,"seconds,interval_ms,capture_fps,model_count,model_ms,pipe_ui_ms,result_age_ms,upload_submit_ms,ui_ms,eframe_cpu_ms,draw_count,lite").ok()?;
        let now = Instant::now();
        Some(Self {
            file,
            solid,
            started: false,
            ui: 0.,
            begin: now,
            prev: now,
            last: None,
            base: 0,
            left: args
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(600usize)
                .clamp(60, 216000),
            rendered: 0,
            done: false,
        })
    }
    pub fn tick(
        &mut self,
        v: Option<&Frame>,
        surface: Option<&Surface>,
        cpu: Option<f32>,
        lite: bool,
    ) -> bool {
        if self.done || self.prev.elapsed().as_secs() > 30 {
            return true;
        }
        let Some(v) = v else { return false };
        if self.last == Some(v.pixels.time) || v.completed == 0 {
            return false;
        }
        self.last = Some(v.pixels.time);
        let (draws, upload) = surface
            .map(|s| {
                let r = s.lock().unwrap();
                (r.draws, r.upload)
            })
            .unwrap_or_default();
        if self.base == 0 {
            if v.completed >= 60 {
                self.base = v.completed;
                self.rendered = draws;
                self.begin = Instant::now();
                self.prev = self.begin;
            }
            return false;
        }
        let now = Instant::now();
        let dt = (now - self.prev).as_secs_f64() * 1000.;
        self.prev = now;
        let result = writeln!(
            self.file,
            "{:.6},{:.4},{:.2},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{},{}",
            (now - self.begin).as_secs_f64(),
            dt,
            v.capture,
            v.completed.saturating_sub(self.base),
            v.latency,
            (now - v.pixels.time).as_secs_f64() * 1000.,
            v.age,
            upload,
            self.ui,
            cpu.unwrap_or_default() * 1000.,
            draws.saturating_sub(self.rendered),
            lite
        );
        self.left -= 1;
        self.done = result.is_err() || self.left == 0;
        self.done
    }
}
