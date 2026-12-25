use crate::{
    media::{self, Camera, Feed, Pixels},
    overlay::Overlay,
    track::Detection,
    vision::{Detector, Options},
};
use anyhow::{Result, bail};
use crossbeam_channel::{Receiver, bounded};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
pub struct Frame {
    pub pixels: Arc<Pixels>,
    pub objects: Vec<Detection>,
    pub latency: f32,
    pub fps: f32,
    pub accelerated: bool,
}
pub struct Pipeline {
    pub frames: Receiver<Frame>,
    pub errors: Receiver<String>,
    pub options: Arc<Mutex<Options>>,
    pub paused: Arc<AtomicBool>,
    pub recorder: Arc<Mutex<std::sync::Weak<media::Sink>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Pipeline {
    pub fn start(ctx: eframe::egui::Context, camera: Camera, opts: Options) -> Self {
        let (tx, frames) = bounded(1);
        let rx = frames.clone();
        let (err, errors) = bounded(1);
        let options = Arc::new(Mutex::new(opts.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let recorder = Arc::new(Mutex::new(std::sync::Weak::<media::Sink>::new()));
        let writer = recorder.clone();
        let (cancel, pause, settings) = (stop.clone(), paused.clone(), options.clone());
        let worker = thread::spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                    let mut detector = Detector::interactive(&opts)?;
                    if cancel.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let overlay = Overlay::new();
                    let feed = Feed::open(camera);
                    let mut start = Instant::now();
                    let mut count = 0;
                    let mut fps = 0.;
                    while !cancel.load(Ordering::Acquire) {
                        if let Ok(e) = feed.failure.try_recv() {
                            bail!("{e}")
                        }
                        let mut pixels = match feed.frames.recv_timeout(Duration::from_millis(100))
                        {
                            Ok(p) => p,
                            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                            Err(_) => bail!(
                                "{}",
                                feed.failure.try_recv().unwrap_or_else(|_| {
                                    "Camera stream ended. Reconnect and start again.".into()
                                })
                            ),
                        };
                        if pause.load(Ordering::Acquire) {
                            start = Instant::now();
                            count = 0;
                            continue;
                        }
                        let options = settings.lock().unwrap().clone();
                        let (objects, latency) = detector.detect(&pixels.rgb, &options)?;
                        overlay.paint(&mut pixels.rgb, &objects);
                        count += 1;
                        let elapsed = start.elapsed().as_secs_f32();
                        if elapsed >= 0.5 {
                            fps = count as f32 / elapsed;
                            count = 0;
                            start = Instant::now();
                        }
                        let pixels = Arc::new(pixels);
                        if let Some(sink) = writer.lock().unwrap().upgrade() {
                            sink.push(pixels.clone());
                        }
                        media::replace(
                            &tx,
                            &rx,
                            Frame {
                                pixels,
                                objects,
                                latency,
                                fps,
                                accelerated: detector.accelerated,
                            },
                        );
                        ctx.request_repaint();
                    }
                    detector.recycle();
                    Ok(())
                }));
            let msg = match result {
                Ok(Err(e)) => format!("{e:#}"),
                Err(_) => "Detection worker failed. Check vigil.log.".into(),
                _ => return,
            };
            log::error!("{msg}");
            let _ = err.send(msg);
            ctx.request_repaint();
        });
        Self {
            frames,
            errors,
            options,
            paused,
            recorder,
            stop,
            worker: Some(worker),
        }
    }
    pub fn cancel(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().unwrap().is_finished()
    }
}
impl Drop for Pipeline {
    fn drop(&mut self) {
        self.cancel();
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

// Opt-in hardware test. It never writes pixels or predicted classes.
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires camera consent and the installed runtime"]
    fn camera_lifecycle() -> Result<()> {
        crate::init()?;
        let camera = media::cameras()?.into_iter().next().expect("No webcam");
        let opts = Options {
            cpu: std::env::var_os("VIGIL_TEST_DML").is_none(),
            ..Default::default()
        };
        let cpu = opts.cpu;
        let mut pipe = Pipeline::start(eframe::egui::Context::default(), camera, opts);
        let first = pipe.frames.recv_timeout(Duration::from_secs(16))?;
        println!(
            "First frame on {}",
            if first.accelerated {
                crate::vision::ACCELERATOR
            } else {
                "CPU"
            }
        );
        pipe.paused.store(true, Ordering::Release);
        thread::sleep(Duration::from_millis(500));
        let _ = pipe.frames.try_recv();
        assert!(
            pipe.frames
                .recv_timeout(Duration::from_millis(300))
                .is_err()
        );
        pipe.paused.store(false, Ordering::Release);
        let start = Instant::now();
        loop {
            let f = pipe.frames.recv_timeout(Duration::from_secs(8))?;
            assert_eq!(f.pixels.rgb.len(), crate::W * crate::H * 3);
            if cpu || f.accelerated || start.elapsed().as_secs() >= 60 {
                println!(
                    "After {:.1}s, provider {}",
                    start.elapsed().as_secs_f32(),
                    if f.accelerated {
                        crate::vision::ACCELERATOR
                    } else {
                        "CPU"
                    }
                );
                break;
            }
        }
        let timer = Instant::now();
        for _ in 0..100 {
            pipe.frames.recv_timeout(Duration::from_secs(8))?;
        }
        println!(
            "Pipeline delivered {:.2} FPS",
            100. / timer.elapsed().as_secs_f64()
        );
        pipe.cancel();
        drop(pipe);
        Ok(())
    }
}
