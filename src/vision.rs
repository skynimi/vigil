use crate::{
    H, W, runtime,
    track::{Detection, Tracker, iou},
};
use anyhow::{Context, Result, ensure};
use ort::{session::Session, value::TensorRef};
pub const ACCELERATOR: &str = if cfg!(target_os = "macos") {
    "Core ML"
} else {
    "DirectML"
};
const HAS_ACCELERATOR: bool = cfg!(any(windows, target_os = "macos"));
use std::time::Instant;

include!("classes.rs");
const CHANNELS: usize = CLASSES.len() + 4;
pub const SIZES: [usize; 5] = [256, 320, 416, 512, 640];
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    pub size: usize,
    pub cpu: bool,
    pub confidence: f32,
    pub iou: f32,
    pub enabled: Vec<bool>,
    pub camera: String,
    pub detect: bool,
    pub track: bool,
    pub ids: bool,
    pub scores: bool,
    pub opacity: f32,
    pub width: f32,
    pub appearance: u8,
    pub solid: bool,
    pub reduced: bool,
    pub stats: bool,
    pub hide: bool,
    pub fast_camera: bool,
    pub annotate: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            size: 320,
            cpu: true,
            confidence: 0.20,
            iou: 0.45,
            enabled: vec![true; CLASSES.len()],
            camera: String::new(),
            detect: true,
            track: true,
            ids: true,
            scores: true,
            opacity: 0.94,
            width: 1.6,
            appearance: 0,
            solid: cfg!(windows),
            reduced: false,
            stats: true,
            hide: true,
            fast_camera: true,
            annotate: true,
        }
    }
}
impl Options {
    pub fn valid(&self) -> bool {
        (0.2..=1.).contains(&self.opacity)
            && (1.0..=4.).contains(&self.width)
            && self.appearance <= 2
            && SIZES.contains(&self.size)
            && self.enabled.len() == CLASSES.len()
            && (0.05..=0.95).contains(&self.confidence)
            && (0.05..=0.95).contains(&self.iou)
    }
}

// Preserve the full 16:9 image and pad only to the network stride.
pub fn height(n: usize) -> usize {
    (n * H / W).next_multiple_of(32)
}

// All camera sources are normalized to 16:9 before this step. Precompute
// horizontal bilinear sample positions once and retain the padding between frames.
pub struct Input {
    n: usize,
    top: usize,
    map: Vec<(usize, f32)>,
    data: Vec<f32>,
    best: Vec<(usize, f32)>,
}
impl Input {
    pub fn new(n: usize) -> Self {
        let map = (0..n)
            .map(|x| {
                let p = (x as f32 + 0.5) * W as f32 / n as f32 - 0.5;
                (p as usize * 3, p.fract())
            })
            .collect();
        Self {
            n,
            top: (height(n) - n * H / W) / 2,
            map,
            best: Vec::new(),
            data: vec![114. / 255.; 3 * n * height(n)],
        }
    }
    pub fn prepare(&mut self, pixels: &[u8]) {
        let n = self.n;
        let (red, gb) = self.data.split_at_mut(n * height(n));
        let (green, blue) = gb.split_at_mut(n * height(n));
        for y in 0..n * H / W {
            let py = (y as f32 + 0.5) * W as f32 / n as f32 - 0.5;
            let row = py as usize * W * 3;
            let v = py.fract();
            let base = (self.top + y) * n;
            for (x, &(i, u)) in self.map.iter().enumerate() {
                let sample = |c: usize| {
                    let p = row + i + c;
                    let mix = |k: usize| pixels[k] as f32 * (1. - u) + pixels[k + 3] as f32 * u;
                    (mix(p) * (1. - v) + mix(p + W * 3) * v) * (1. / 255.)
                };
                red[base + x] = sample(0);
                green[base + x] = sample(1);
                blue[base + x] = sample(2);
            }
        }
    }
    fn decode(
        &mut self,
        data: &[f32],
        opts: &Options,
        candidates: &mut Vec<Detection>,
    ) -> Vec<Detection> {
        let count = data.len() / CHANNELS;
        let scale = W as f32 / self.n as f32;
        candidates.clear();
        // Scan contiguous class planes, retaining winners in reusable storage.
        self.best.resize(count, (0, 0.));
        self.best.fill((0, 0.));
        for (c, plane) in data[4 * count..].chunks_exact(count).enumerate() {
            // Skip entire low-confidence groups before accessing the winner table.
            for (group, values) in self.best.chunks_mut(16).zip(plane.chunks(16)) {
                if values
                    .iter()
                    .fold(false, |any, &v| any | (v >= opts.confidence))
                {
                    for (winner, &v) in group.iter_mut().zip(values) {
                        if v > winner.1 {
                            *winner = (c, v);
                        }
                    }
                }
            }
        }
        for (i, &(class, score)) in self.best.iter().enumerate() {
            if score < opts.confidence || !opts.enabled[class] || score > 1. {
                continue;
            }
            let x = data[i];
            let y = data[count + i] - self.top as f32;
            let w = data[count * 2 + i] * 0.5;
            let h = data[count * 3 + i] * 0.5;
            let bbox = [
                ((x - w) * scale).max(0.),
                ((y - h) * scale).max(0.),
                ((x + w) * scale).min(W as f32),
                ((y + h) * scale).min(H as f32),
            ];
            if bbox[2] > bbox[0] + 1. && bbox[3] > bbox[1] + 1. {
                candidates.push(Detection {
                    bbox,
                    class,
                    score,
                    id: 0,
                });
            }
        }
        candidates.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
        let mut keep: Vec<Detection> = Vec::with_capacity(16);
        for d in candidates.iter().take(3000) {
            if !keep.iter().any(|k| {
                let overlap = iou(k.bbox, d.bbox);
                if k.class == d.class {
                    overlap > opts.iou
                } else {
                    overlap > 0.85 && related(CLASSES[k.class], CLASSES[d.class])
                }
            }) {
                keep.push(d.clone());
                if keep.len() == 100 {
                    break;
                }
            }
        }
        keep
    }
}

fn related(a: &str, b: &str) -> bool {
    let group = |name: &str| match name {
        "person" | "boy" | "girl" | "man" | "woman" => 1,
        "vehicle" | "land vehicle" | "van" | "car" | "bus" | "truck" | "taxi" => 2,
        _ => 0,
    };
    group(a) != 0 && group(a) == group(b)
}

fn session(n: usize, accelerated: bool) -> Result<Session> {
    let threads = std::thread::available_parallelism().map_or(2, |v| v.get().min(4));
    let mut b = Session::builder()?
        .with_intra_threads(threads)?
        .with_parallel_execution(false)?
        .with_dimension_override("batch", 1)?
        .with_dimension_override("width", n as i64)?
        .with_dimension_override("height", height(n) as i64)?;
    if accelerated {
        #[cfg(target_os = "macos")]
        {
            use ort::execution_providers::coreml::{
                CoreMLComputeUnits, CoreMLExecutionProvider, CoreMLModelFormat,
            };
            let provider = CoreMLExecutionProvider::default()
                .with_model_format(CoreMLModelFormat::MLProgram)
                .with_compute_units(CoreMLComputeUnits::All)
                .with_static_input_shapes(true)
                .build()
                .error_on_failure();
            b = b.with_execution_providers([provider])?;
        }
        #[cfg(not(target_os = "macos"))]
        {
            let provider = ort::execution_providers::DirectMLExecutionProvider::default()
                .build()
                .error_on_failure();
            b = b
                .with_memory_pattern(false)?
                .with_execution_providers([provider])?;
        }
    }
    b.commit_from_file(runtime().join("yolo.onnx"))
        .context("Could not load the YOLO model. Reinstall the complete Vigil package.")
}
pub struct Detector {
    pub timings: [f32; 3],
    model: Session,
    input: Input,
    candidates: Vec<Detection>,
    tracker: Tracker,
    pub accelerated: bool,
    upgrade: Option<crossbeam_channel::Receiver<(Session, f32)>>,
    cpu_ms: f32,
}
// Serialize costly GPU graph compilation across stop/start cycles. Keep at
// most one idle session, and never reuse a tracker's state across streams.
static GPU: std::sync::Mutex<Option<(usize, Session)>> = std::sync::Mutex::new(None);
impl Detector {
    pub fn interactive(opts: &Options) -> Result<Self> {
        let mut cpu_opts = opts.clone();
        cpu_opts.cpu = true;
        let mut detector = Self::new(&cpu_opts)?;
        if HAS_ACCELERATOR && !opts.cpu {
            let n = opts.size;
            let (tx, rx) = crossbeam_channel::bounded(1);
            detector.upgrade = Some(rx);
            std::thread::spawn(move || {
                let mut cache = GPU.lock().unwrap_or_else(|p| p.into_inner());
                let model = match cache.take() {
                    Some((size, m)) if size == n => m,
                    _ => match session(n, true) {
                        Ok(m) => m,
                        Err(e) => {
                            log::warn!("{ACCELERATOR} unavailable: {e:#}. Staying on CPU");
                            return;
                        }
                    },
                };
                // Compare warmed-up provider execution at the requested shape.
                let mut model = model;
                let input = Input::new(n);
                let mut samples = [0f32; 7];
                for ms in &mut samples {
                    let Ok(tensor) = TensorRef::from_array_view((
                        [1usize, 3, height(n), n],
                        input.data.as_slice(),
                    )) else {
                        return;
                    };
                    let start = Instant::now();
                    if model.run(ort::inputs![tensor]).is_err() {
                        return;
                    }
                    *ms = start.elapsed().as_secs_f32() * 1000.;
                }
                samples[2..].sort_unstable_by(f32::total_cmp);
                if let Err(e) = tx.send((model, samples[4])) {
                    *cache = Some((n, e.0.0));
                }
            });
        }
        Ok(detector)
    }
    pub fn recycle(self) {
        if self.accelerated
            && let Ok(mut slot) = GPU.try_lock()
        {
            *slot = Some((self.input.n, self.model));
        }
    }
    pub fn new(opts: &Options) -> Result<Self> {
        ensure!(opts.valid(), "Invalid detector settings");
        let n = opts.size;
        let mut accelerated = HAS_ACCELERATOR && !opts.cpu;
        let model = match session(n, accelerated) {
            Ok(m) => m,
            Err(e) if accelerated => {
                log::warn!("{ACCELERATOR} initialization failed: {e:#}. Using CPU");
                accelerated = false;
                session(n, false)?
            }
            Err(e) => return Err(e),
        };
        Ok(Self {
            timings: [0.; 3],
            model,
            upgrade: None,
            cpu_ms: 0.,
            accelerated,
            input: Input::new(n),
            candidates: vec![],
            tracker: Tracker::default(),
        })
    }
    fn run(&mut self, opts: &Options) -> Result<(Vec<Detection>, f32)> {
        let n = self.input.n;
        let tensor =
            TensorRef::from_array_view(([1usize, 3, height(n), n], self.input.data.as_slice()))?;
        let start = Instant::now();
        let out = self.model.run(ort::inputs![tensor])?;
        let ms = start.elapsed().as_secs_f32() * 1000.;
        if !self.accelerated {
            self.cpu_ms = if self.cpu_ms == 0. {
                ms
            } else {
                self.cpu_ms * 0.8 + ms * 0.2
            };
        }
        ensure!(out.len() > 0, "Missing YOLO output");
        let (shape, data) = out[0].try_extract_tensor::<f32>()?;
        ensure!(
            shape.len() == 3 && shape[0] == 1 && shape[1] == CHANNELS as i64 && shape[2] > 0,
            "Unexpected YOLO output {shape:?}"
        );
        let timer = Instant::now();
        let objects = self.input.decode(data, opts, &mut self.candidates);
        self.timings[1] = timer.elapsed().as_secs_f32() * 1000.;
        Ok((objects, ms))
    }
    pub fn detect(&mut self, rgb: &[u8], opts: &Options) -> Result<(Vec<Detection>, f32)> {
        ensure!(rgb.len() == W * H * 3, "Incomplete RGB frame");
        let timer = Instant::now();
        self.input.prepare(rgb);
        self.timings[0] = timer.elapsed().as_secs_f32() * 1000.;
        let (mut objects, ms) = self.infer(opts)?;
        let timer = Instant::now();
        if opts.track {
            self.tracker.update(&mut objects);
        }
        self.timings[2] = timer.elapsed().as_secs_f32() * 1000.;
        Ok((objects, ms))
    }
    pub fn exchange(&mut self, other: &mut Input) {
        std::mem::swap(&mut self.input, other);
    }
    pub fn infer(&mut self, opts: &Options) -> Result<(Vec<Detection>, f32)> {
        if self.cpu_ms > 0.
            && let Some(rx) = &self.upgrade
        {
            match rx.try_recv() {
                Ok((model, ms)) => {
                    log::info!(
                        "Provider comparison: CPU {:.2} ms, {ACCELERATOR} {ms:.2} ms",
                        self.cpu_ms
                    );
                    if self.cpu_ms > 0. && ms >= self.cpu_ms {
                        self.upgrade = None;
                        return self.run(opts);
                    }
                    self.model = model;
                    self.accelerated = true;
                    self.upgrade = None;
                    log::info!("Switched to {ACCELERATOR}");
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => self.upgrade = None,
                Err(_) => {}
            }
        }
        match self.run(opts) {
            Err(e) if self.accelerated => {
                log::warn!("{ACCELERATOR} inference failed: {e:#}. Retrying on CPU");
                self.model = session(self.input.n, false)?;
                self.accelerated = false;
                self.run(opts)
            }
            result => result,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_remain_compatible() {
        let prev: Options =
            serde_json::from_str(r#"{"size":416,"camera":"USB","confidence":0.34}"#).unwrap();
        assert!(prev.valid() && prev.detect && prev.track);
        assert_eq!(prev.camera, "USB");
        assert_eq!(prev.size, 416);
        let mut bad = prev;
        bad.enabled.pop();
        assert!(!bad.valid());
    }
    #[test]
    fn score_blocks_and_tail_match_scalar_reference() {
        let opts = Options::default();
        let mut input = Input::new(320);
        for n in [1, 15, 16, 17, 63, 64, 65] {
            let mut data = vec![0.; n * CHANNELS];
            for i in 0..n {
                for c in [0, 3, 129, 256, 600] {
                    data[(4 + c) * n + i] = ((i * 733 + c * 17) % 241) as f32 / 500.;
                }
            }
            input.decode(&data, &opts, &mut vec![]);
            for i in 0..n {
                let mut winner = (0, 0.);
                for c in 0..601 {
                    let x = data[(4 + c) * n + i];
                    if x > winner.1 {
                        winner = (c, x);
                    }
                }
                if winner.1 >= opts.confidence {
                    assert_eq!(input.best[i], winner);
                } else {
                    assert!(input.best[i].1 < opts.confidence);
                }
            }
        }
    }
    #[test]
    fn input_layout() {
        for n in SIZES {
            let mut input = Input::new(n);
            input.prepare(&[255, 0, 0].repeat(W * H));
            assert_eq!(input.data.len(), 3 * n * height(n));
            if input.top > 0 {
                assert_eq!(input.data[0], 114. / 255.);
            }
            assert!((input.data[n * height(n) / 2] - 1.).abs() < 1e-5);
            assert_eq!(input.data[n * height(n) * 3 / 2], 0.);
        }
    }
    #[test]
    fn overlapping_labels() {
        assert!(related("man", "person"));
        assert!(related("bus", "van"));
        assert!(!related("bus", "wheel"));
        assert!(!related("person", "car"));
    }
    #[test]
    fn mapping_nms_and_filter() {
        let mut opts = Options::default();
        let mut data = vec![0.; CHANNELS * 3];
        for (i, v) in [160., 96., 320., 180.].iter().enumerate() {
            data[i * 3..i * 3 + 3].fill(*v)
        }
        data[12] = 0.8;
        data[13] = 0.9;
        data[CHANNELS * 3 - 1] = 0.7;
        let run = |o: &Options| Input::new(320).decode(&data, o, &mut vec![]);
        let d = run(&opts);
        assert_eq!(d.len(), 2);
        assert_eq!(d[1].class, 600);
        assert_eq!(d[0].score, 0.9);
        assert_eq!(d[0].bbox, [0., 0., 1280., 720.]);
        opts.enabled[0] = false;
        assert_eq!(run(&opts).len(), 1);
        opts.confidence = 0.75;
        assert!(run(&opts).is_empty());
    }
}
