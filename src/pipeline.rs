use crate::{
    media::{self, Camera, Feed, Pixels},
    track::{Detection, Tracker},
    vision::{Detector, Input, Options},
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
pub struct Rate {
    since: Instant,
    count: u32,
    fps: f32,
}
impl Default for Rate {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            count: 0,
            fps: 0.,
        }
    }
}
impl Rate {
    pub fn tick(&mut self) -> f32 {
        self.count += 1;
        let seconds = self.since.elapsed().as_secs_f32();
        if seconds >= 1. {
            self.fps = self.count as f32 / seconds;
            self.count = 0;
            self.since = Instant::now();
        }
        self.fps
    }
}
pub struct Frame {
    pub pixels: Arc<Pixels>,
    pub objects: Arc<[Detection]>,
    pub capture: f32,
    pub age: f32,
    pub completed: u64,
    pub latency: f32,
    pub fps: f32,
    pub accelerated: bool,
}
pub struct Pipeline {
    pub frames: Receiver<Frame>,
    pub errors: Receiver<String>,
    pub options: Arc<Mutex<Arc<Options>>>,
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
        let options = Arc::new(Mutex::new(Arc::new(opts.clone())));
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let recorder = Arc::new(Mutex::new(std::sync::Weak::<media::Sink>::new()));
        let writer = recorder.clone();
        let (cancel, pause, settings) = (stop.clone(), paused.clone(), options.clone());
        let worker = thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> Result<()> {
                    thread::scope(|scope| -> Result<()> {
                        let n = opts.size;
                        let (jobs, work) = bounded::<(Input, Instant, Arc<Options>, u64)>(1);
                        let pending = work.clone();
                        let (back, free) = bounded(3);
                        for _ in 0..3 {
                            back.send(Input::new(n)).unwrap();
                        }
                        let (pred, results) = bounded(1);
                        let (done, updates) = bounded(1);
                        let stale = updates.clone();
                        let reclaim = back.clone();
                        let inference = scope.spawn(move || -> Result<()> {
                            let mut detector = Detector::interactive(&opts)?;
                            let mut rate = Rate::default();
                            let mut completed = 0;
                            while let Ok((mut input, time, cfg, generation)) = work.recv() {
                                detector.exchange(&mut input);
                                let _ = back.try_send(input);
                                let (objects, ms) = detector.infer(&cfg)?;
                                let fps = rate.tick();
                                completed += 1;
                                if pred
                                    .send((
                                        objects,
                                        time,
                                        cfg,
                                        generation,
                                        ms,
                                        fps,
                                        detector.accelerated,
                                        completed,
                                    ))
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            detector.recycle();
                            Ok(())
                        });
                        scope.spawn(move || {
                            let mut tracker = Tracker::default();
                            let mut epoch = 0;
                            for (
                                mut objects,
                                time,
                                cfg,
                                generation,
                                ms,
                                fps,
                                accelerated,
                                completed,
                            ) in results
                            {
                                if epoch != generation {
                                    tracker = Tracker::default();
                                    epoch = generation;
                                }
                                if cfg.track {
                                    tracker.update(&mut objects);
                                }
                                media::replace(
                                    &done,
                                    &stale,
                                    (
                                        Arc::<[Detection]>::from(objects),
                                        time,
                                        generation,
                                        ms,
                                        fps,
                                        accelerated,
                                        completed,
                                    ),
                                );
                            }
                        });
                        let feed = Feed::with_rate(camera, settings.lock().unwrap().fast_camera);
                        let mut state = (false, false);
                        let mut epoch = 0;
                        let mut latest = None;
                        let mut preview: Option<Arc<Pixels>> = None;
                        let empty: Arc<[Detection]> = Arc::from([]);

                        while !cancel.load(Ordering::Acquire) {
                            if inference.is_finished() {
                                return inference
                                    .join()
                                    .map_err(|_| anyhow::anyhow!("Inference stopped"))?;
                            }
                            if let Ok(e) = feed.failure.try_recv() {
                                bail!("{e}")
                            }
                            // A new result can update an already displayed texture. Only
                            // a camera event can launch inference or submit an encoder frame.
                            let fresh = crossbeam_channel::select! {
                                recv(feed.frames)->item=>{
                                    preview=Some(Arc::new(item.map_err(|_|anyhow::anyhow!("{}",feed.failure.try_recv().unwrap_or_else(|_|"Camera disconnected. Refresh and start again.".into())))?));
                                    true
                                }
                                recv(updates)->result=>{
                                    let Ok(result)=result else{continue};
                                    if result.2!=epoch{continue;}
                                    latest=Some(result);
                                    false
                                }
                                default(Duration::from_millis(100))=>continue
                            };
                            let Some(pixels) = preview.clone() else {
                                continue;
                            };
                            let capture = pixels.capture_fps;
                            if pause.load(Ordering::Acquire) {
                                latest = None;
                                state = (false, false);
                                continue;
                            }
                            let cfg = settings.lock().unwrap().clone();
                            if (cfg.detect, cfg.track) != state {
                                state = (cfg.detect, cfg.track);
                                epoch += 1;
                                latest = None;
                            }
                            if let Ok(result) = updates.try_recv()
                                && result.2 == epoch
                            {
                                latest = Some(result);
                            }
                            if fresh
                                && cfg.detect
                                && let Ok(mut input) = free.try_recv()
                            {
                                input.prepare(&pixels.rgb);
                                let job = (input, pixels.time, cfg.clone(), epoch);
                                if let Err(e) = jobs.try_send(job) {
                                    if let Ok((old, _, _, _)) = pending.try_recv() {
                                        let _ = reclaim.try_send(old);
                                    }
                                    let _ = jobs.try_send(e.into_inner());
                                }
                            }
                            let (objects, latency, fps, accelerated, age, completed) = match &latest
                            {
                                Some((objects, time, _, ms, fps, gpu, completed))
                                    if time.elapsed().as_millis() < 250 =>
                                {
                                    (
                                        objects.clone(),
                                        *ms,
                                        *fps,
                                        *gpu,
                                        time.elapsed().as_secs_f32() * 1000.,
                                        *completed,
                                    )
                                }
                                _ => (empty.clone(), 0., 0., false, 0., 0),
                            };
                            if fresh && let Some(sink) = writer.lock().unwrap().upgrade() {
                                sink.push_annotated(pixels.clone(), objects.clone(), cfg.clone());
                            }
                            media::replace(
                                &tx,
                                &rx,
                                Frame {
                                    pixels,
                                    objects,
                                    latency,
                                    fps,
                                    capture,
                                    age,
                                    completed,
                                    accelerated,
                                },
                            );
                            ctx.request_repaint();
                        }
                        Ok(())
                    })
                },
            ));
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
        let synthetic = std::env::var_os("VIGIL_TEST_PATTERN").is_some();
        let camera = if synthetic {
            Camera {
                name: "test-pattern".into(),
                index: 0,
            }
        } else {
            media::cameras()?.into_iter().next().expect("No webcam")
        };
        let opts = Options {
            cpu: std::env::var_os("VIGIL_TEST_DML").is_none(),
            ..Default::default()
        };
        let cpu = opts.cpu;
        let mut pipe = Pipeline::start(eframe::egui::Context::default(), camera, opts);
        let first = crossbeam_channel::select! {
            recv(pipe.frames)->f=>f?,
            recv(pipe.errors)->e=>bail!("{}",e?),
            default(Duration::from_secs(90))=>bail!("No camera frame after all format attempts"),
        };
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
            if f.completed > 0 && (cpu || f.accelerated || start.elapsed().as_secs() >= 60) {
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
        let start_frame = pipe.frames.recv_timeout(Duration::from_secs(8))?;
        let timer = Instant::now();
        let mut last = start_frame.pixels.time;
        let mut preview = 0;
        let mut count = 0;
        let mut intervals = Vec::new();
        let mut delays = Vec::new();
        let mut completions = Vec::new();
        let mut prev = Instant::now();
        while preview < 600 {
            let f = pipe.frames.recv_timeout(Duration::from_secs(8))?;
            if f.completed > count {
                count = f.completed;
                completions.push(f.age);
            }
            if last == f.pixels.time {
                continue;
            }
            last = f.pixels.time;
            intervals.push(prev.elapsed().as_secs_f64() * 1000.);
            prev = Instant::now();
            delays.push(last.elapsed().as_secs_f64() * 1000.);
            preview += 1;
        }
        let seconds = timer.elapsed().as_secs_f64();
        intervals.sort_by(f64::total_cmp);
        delays.sort_by(f64::total_cmp);
        completions.sort_by(f32::total_cmp);
        println!(
            "Unique preview {:.2} FPS | inference {:.2} FPS | interval ms p50 {:.2} p95 {:.2} p99 {:.2} | 1% low {:.2} FPS | delivery p95 {:.2} ms | result p95 {:.2} ms",
            600. / seconds,
            (count - start_frame.completed) as f64 / seconds,
            intervals[299],
            intervals[569],
            intervals[593],
            6000. / intervals[594..].iter().sum::<f64>(),
            delays[569],
            completions[completions.len() * 95 / 100]
        );
        {
            let mut cfg = pipe.options.lock().unwrap();
            Arc::make_mut(&mut cfg).detect = false;
        }
        for _ in 0..6 {
            let _ = pipe.frames.recv_timeout(Duration::from_secs(8))?;
        }
        let off = pipe.frames.recv_timeout(Duration::from_secs(8))?;
        assert!(off.objects.is_empty() && off.latency == 0. && off.fps == 0.);
        {
            let mut cfg = pipe.options.lock().unwrap();
            Arc::make_mut(&mut cfg).detect = true;
        }
        assert!((0..60).any(|_| {
            pipe.frames
                .recv_timeout(Duration::from_secs(2))
                .is_ok_and(|f| f.completed > count)
        }));
        if synthetic {
            let error = pipe.errors.recv_timeout(Duration::from_secs(10))?;
            assert!(error.contains("disconnected"));
            drop(pipe);
            let mut second = Pipeline::start(
                eframe::egui::Context::default(),
                Camera {
                    name: "test-pattern".into(),
                    index: 0,
                },
                Options::default(),
            );
            second.frames.recv_timeout(Duration::from_secs(3))?;
            second.cancel();
            println!("Simulated disconnect and restart passed");
            return Ok(());
        }
        pipe.cancel();
        drop(pipe);
        Ok(())
    }
}
