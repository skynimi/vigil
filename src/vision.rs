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

pub const CLASSES: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];
pub const SIZES: [usize; 4] = [320, 416, 512, 640];
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    pub size: usize,
    pub cpu: bool,
    pub confidence: f32,
    pub iou: f32,
    pub enabled: Vec<bool>,
    pub camera: String,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            size: 320,
            cpu: true,
            confidence: 0.4,
            iou: 0.45,
            enabled: vec![true; 80],
            camera: String::new(),
        }
    }
}
impl Options {
    pub fn valid(&self) -> bool {
        SIZES.contains(&self.size)
            && self.enabled.len() == 80
            && (0.05..=0.95).contains(&self.confidence)
            && (0.05..=0.95).contains(&self.iou)
    }
}

// All camera sources are normalized to 16:9 before this step. Precompute
// horizontal bilinear sample positions once and retain the padding between frames.
struct Input {
    n: usize,
    top: usize,
    map: Vec<(usize, f32)>,
    data: Vec<f32>,
}
impl Input {
    fn new(n: usize) -> Self {
        let map = (0..n)
            .map(|x| {
                let p = (x as f32 + 0.5) * W as f32 / n as f32 - 0.5;
                (p as usize * 3, p.fract())
            })
            .collect();
        Self {
            n,
            top: (n - n * H / W) / 2,
            map,
            data: vec![114. / 255.; 3 * n * n],
        }
    }
    fn prepare(&mut self, pixels: &[u8]) {
        let n = self.n;
        let (red, gb) = self.data.split_at_mut(n * n);
        let (green, blue) = gb.split_at_mut(n * n);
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
        &self,
        data: &[f32],
        opts: &Options,
        candidates: &mut Vec<Detection>,
    ) -> Vec<Detection> {
        let count = data.len() / 84;
        let scale = W as f32 / self.n as f32;
        candidates.clear();
        for i in 0..count {
            let (mut class, mut score) = (0, 0.);
            for c in 0..80 {
                let v = data[(4 + c) * count + i];
                if v > score {
                    class = c;
                    score = v;
                }
            }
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
            if !keep
                .iter()
                .any(|k| k.class == d.class && iou(k.bbox, d.bbox) > opts.iou)
            {
                keep.push(d.clone());
                if keep.len() == 100 {
                    break;
                }
            }
        }
        keep
    }
}

fn session(n: usize, accelerated: bool) -> Result<Session> {
    let threads = std::thread::available_parallelism().map_or(2, |v| v.get().min(4));
    let mut b = Session::builder()?
        .with_intra_threads(threads)?
        .with_parallel_execution(false)?
        .with_dimension_override("batch", 1)?
        .with_dimension_override("width", n as i64)?
        .with_dimension_override("height", n as i64)?;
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
    model: Session,
    input: Input,
    candidates: Vec<Detection>,
    tracker: Tracker,
    pub accelerated: bool,
    upgrade: Option<crossbeam_channel::Receiver<Session>>,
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
                if let Err(e) = tx.send(model) {
                    *cache = Some((n, e.0));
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
            model,
            upgrade: None,
            accelerated,
            input: Input::new(n),
            candidates: vec![],
            tracker: Tracker::default(),
        })
    }
    fn run(&mut self, opts: &Options) -> Result<(Vec<Detection>, f32)> {
        let n = self.input.n;
        let tensor = TensorRef::from_array_view(([1usize, 3, n, n], self.input.data.as_slice()))?;
        let start = Instant::now();
        let out = self.model.run(ort::inputs![tensor])?;
        let ms = start.elapsed().as_secs_f32() * 1000.;
        ensure!(out.len() > 0, "Missing YOLO output");
        let (shape, data) = out[0].try_extract_tensor::<f32>()?;
        ensure!(
            shape.len() == 3 && shape[0] == 1 && shape[1] == 84 && shape[2] > 0,
            "Unexpected YOLO output {shape:?}"
        );
        let mut objects = self.input.decode(data, opts, &mut self.candidates);
        self.tracker.update(&mut objects);
        Ok((objects, ms))
    }
    pub fn detect(&mut self, rgb: &[u8], opts: &Options) -> Result<(Vec<Detection>, f32)> {
        ensure!(rgb.len() == W * H * 3, "Incomplete RGB frame");
        self.input.prepare(rgb);
        if let Some(rx) = &self.upgrade {
            match rx.try_recv() {
                Ok(model) => {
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
    fn input_layout() {
        for n in SIZES {
            let mut input = Input::new(n);
            input.prepare(&[255, 0, 0].repeat(W * H));
            assert_eq!(input.data[0], 114. / 255.);
            assert!((input.data[n * n / 2] - 1.).abs() < 1e-5);
            assert_eq!(input.data[n * n * 3 / 2], 0.);
        }
    }
    #[test]
    fn mapping_nms_and_filter() {
        let mut opts = Options::default();
        let mut data = vec![0.; 84 * 3];
        for (i, v) in [160., 160., 320., 180.].iter().enumerate() {
            data[i * 3..i * 3 + 3].fill(*v)
        }
        data[12] = 0.8;
        data[13] = 0.9;
        data[17] = 0.7;
        let run = |o: &Options| Input::new(320).decode(&data, o, &mut vec![]);
        let d = run(&opts);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].score, 0.9);
        assert_eq!(d[0].bbox, [0., 0., 1280., 720.]);
        opts.enabled[0] = false;
        assert_eq!(run(&opts).len(), 1);
        opts.confidence = 0.75;
        assert!(run(&opts).is_empty());
    }
}
