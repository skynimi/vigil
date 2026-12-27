use crate::{H, W, runtime};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

fn ffmpeg() -> Command {
    let mut cmd = Command::new(if cfg!(windows) {
        runtime().join("ffmpeg.exe")
    } else if cfg!(target_os = "macos") {
        crate::bundle()
            .map(|c| c.join("Helpers"))
            .unwrap_or_else(runtime)
            .join("ffmpeg")
    } else {
        "ffmpeg".into()
    });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-hide_banner", "-nostats", "-nostdin"]);
    cmd
}
#[derive(Clone, Debug)]
pub struct Camera {
    pub name: String,
    pub index: usize,
}
fn parse_devices(list: &str) -> Vec<Camera> {
    let mut cameras = vec![];
    for line in list
        .lines()
        .filter(|l| l.contains("(video)") || l.contains("(none)"))
    {
        if let Some(name) = line.split('"').nth(1) {
            let index = cameras.iter().filter(|c: &&Camera| c.name == name).count();
            cameras.push(Camera {
                name: name.into(),
                index,
            });
        }
    }
    cameras
}
// AVFoundation numbers cameras and desktop capture sources in one list,
// then starts numbering microphones again from zero.
fn apple_devices(list: &str) -> Result<Vec<Camera>> {
    let (_, section) = list
        .split_once("AVFoundation video devices:")
        .context("FFmpeg could not enumerate AVFoundation cameras")?;
    let video = section
        .split("AVFoundation audio devices:")
        .next()
        .unwrap_or_default();
    Ok(video
        .lines()
        .filter_map(|line| {
            let item = line.split_once("] ").map_or(line, |(_, s)| s).trim();
            let (number, name) = item.strip_prefix('[')?.split_once("] ")?;
            let name = name.trim();
            if name.is_empty() || name.starts_with("Capture screen ") {
                return None;
            }
            Some(Camera {
                name: name.into(),
                index: number.parse().ok()?,
            })
        })
        .collect())
}
// Skip unsupported modes only when DirectShow lists an explicit 720p limit.
// Unknown or ranged descriptors must still get a chance to negotiate.
fn may_support_60(list: &str) -> bool {
    let mut known = false;
    for line in list.lines() {
        if !line.contains("s=1280x720 ") {
            continue;
        }
        if !line.contains("min s=1280x720 ") || !line.contains("max s=1280x720 ") {
            return true;
        }
        let Some(max) = line
            .rsplit_once("fps=")
            .and_then(|(_, v)| v.trim().parse::<f32>().ok())
        else {
            return true;
        };
        if max >= 59.9 {
            return true;
        }
        known = true;
    }
    !known
}
fn probe_rate(camera: &Camera) -> bool {
    if !cfg!(windows) {
        return true;
    }
    ffmpeg()
        .args([
            "-list_options",
            "true",
            "-f",
            "dshow",
            "-video_device_number",
            &camera.index.to_string(),
            "-i",
            &format!("video={}", camera.name),
        ])
        .output()
        .map(|o| may_support_60(&String::from_utf8_lossy(&o.stderr)))
        .unwrap_or(true)
}
pub fn cameras() -> Result<Vec<Camera>> {
    if cfg!(windows) {
        let out = ffmpeg()
            .args(["-list_devices", "true", "-f", "dshow", "-i", "dummy"])
            .output()
            .context("Camera discovery failed. Check FFmpeg installation")?;
        Ok(parse_devices(&String::from_utf8_lossy(&out.stderr)))
    } else if cfg!(target_os = "macos") {
        let output = ffmpeg()
            .args(["-f", "avfoundation", "-list_devices", "true", "-i", ""])
            .output()
            .context("Cannot run the bundled camera helper. Reinstall Vigil.app")?;
        apple_devices(&String::from_utf8_lossy(&output.stderr))
    } else if cfg!(target_os = "linux") {
        Ok((0..32)
            .map(|i| format!("/dev/video{i}"))
            .filter(|p| Path::new(p).exists())
            .map(|name| Camera { name, index: 0 })
            .collect())
    } else {
        bail!("Camera capture requires Windows, macOS or Linux")
    }
}

// A recycled buffer only returns to the pool after the UI and encoder let go.
pub struct Pixels {
    pub rgb: Vec<u8>,
    pub time: Instant,
    pub capture_fps: f32,
    pool: Sender<Vec<u8>>,
}
impl Drop for Pixels {
    fn drop(&mut self) {
        let _ = self.pool.try_send(std::mem::take(&mut self.rgb));
    }
}

pub fn replace<T>(tx: &Sender<T>, rx: &Receiver<T>, item: T) {
    if let Err(e) = tx.try_send(item) {
        let _ = rx.try_recv();
        let _ = tx.try_send(e.into_inner());
    }
}

pub struct Feed {
    pub frames: Receiver<Pixels>,
    pub failure: Receiver<String>,
    quit: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
impl Feed {
    pub fn open(camera: Camera) -> Self {
        Self::with_rate(camera, false)
    }
    pub fn with_rate(camera: Camera, fast: bool) -> Self {
        let (tx, frames) = bounded(1);
        let rx = frames.clone();
        let (err, failure) = bounded(1);
        let quit = Arc::new(AtomicBool::new(false));
        let stop = quit.clone();
        let handle = thread::spawn(move || {
            #[cfg(test)]
            if camera.name == "test-pattern" {
                let (pool, free) = bounded(8);
                let mut rate = crate::pipeline::Rate::default();
                let mut next = Instant::now();
                for _ in 0..900 {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let rgb = free.try_recv().unwrap_or_else(|_| vec![96u8; W * H * 3]);
                    replace(
                        &tx,
                        &rx,
                        Pixels {
                            rgb,
                            pool: pool.clone(),
                            time: Instant::now(),
                            capture_fps: rate.tick(),
                        },
                    );
                    next += Duration::from_nanos(16_666_667);
                    thread::sleep(next.saturating_duration_since(Instant::now()));
                }
                let _ = err.send("Test source disconnected".into());
                return;
            }
            #[cfg(target_os = "macos")]
            if let Err(e) = crate::macos::authorize(&stop) {
                let _ = err.send(e.to_string());
                return;
            }
            let fast = fast && probe_rate(&camera);
            // Prefer lower-bandwidth NV12, then negotiate 720p, then device defaults.
            for (rate, nv12) in [(60, true), (60, false), (30, true), (30, false), (0, false)] {
                if rate == 60 && !fast {
                    continue;
                }
                let exact = rate != 0;
                if nv12 && !cfg!(windows) {
                    continue;
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let mut active = false;
                let result = capture(&camera, (rate, nv12), &tx, &rx, &stop, &mut active);
                if let Err(e) = result {
                    log::warn!("Camera: {e:#}");
                    if active || !exact {
                        let _ = err.send(format!("{e:#}"));
                        break;
                    }
                } else {
                    break;
                }
            }
        });
        Self {
            frames,
            failure,
            quit,
            handle: Some(handle),
        }
    }
}
fn capture(
    cam: &Camera,
    (rate, nv12): (u32, bool),
    tx: &Sender<Pixels>,
    rx: &Receiver<Pixels>,
    stop: &AtomicBool,
    active: &mut bool,
) -> Result<()> {
    let exact = rate != 0;
    let mut cmd = ffmpeg();
    cmd.args(["-loglevel", "error", "-rtbufsize", "12M"]);
    if cfg!(windows) {
        cmd.args([
            "-f",
            "dshow",
            "-video_device_number",
            &cam.index.to_string(),
        ]);
    } else if cfg!(target_os = "macos") {
        ensure!(
            cameras()?
                .iter()
                .any(|d| d.index == cam.index && d.name == cam.name),
            "Camera list changed. Refresh the video source and select the camera again."
        );
        cmd.args(["-f", "avfoundation", "-pixel_format", "nv12"]);
        if !exact {
            cmd.args(["-framerate", "30"]);
        }
    } else {
        cmd.args(["-f", "v4l2"]);
    }
    if nv12 {
        cmd.args(["-pixel_format", "nv12"]);
    }
    if exact {
        cmd.args(["-video_size", "1280x720", "-framerate", &rate.to_string()]);
    }
    let source = if cfg!(windows) {
        format!("video={}", cam.name)
    } else if cfg!(target_os = "macos") {
        format!("{}:none", cam.index)
    } else {
        cam.name.clone()
    };
    // Raw RGB carries no timestamps. Number packets to tolerate duplicate driver PTS.
    // Passthrough retains one output per captured frame, with no pacing or duplication.
    let mut child=cmd.args(["-i",&source,"-an","-vf","scale=1280:720:force_original_aspect_ratio=decrease:flags=fast_bilinear,pad=1280:720:(ow-iw)/2:(oh-ih)/2,settb=1/60,setpts=N","-pix_fmt","rgb24","-fps_mode","passthrough","-threads","2","-f","rawvideo","pipe:1"])
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("Cannot launch FFmpeg")?;
    let mut pipe = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let report = thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        for line in BufReader::new(stderr)
            .lines()
            .map_while(Result::ok)
            .take(20)
        {
            log::warn!("Camera driver: {line}")
        }
    });
    let (pulse, beat) = bounded(1);
    let tx = tx.clone();
    let rx = rx.clone();
    let reader = thread::spawn(move || {
        let (pool, free) = bounded(12);
        let mut rate = crate::pipeline::Rate::default();
        loop {
            let mut rgb = free.try_recv().unwrap_or_else(|_| vec![0u8; W * H * 3]);
            if pipe.read_exact(&mut rgb).is_err() {
                break;
            }
            replace(
                &tx,
                &rx,
                Pixels {
                    rgb,
                    time: Instant::now(),
                    capture_fps: rate.tick(),
                    pool: pool.clone(),
                },
            );
            let _ = pulse.try_send(());
        }
    });
    let mut last = Instant::now();
    while !stop.load(Ordering::Acquire) {
        match beat.recv_timeout(Duration::from_millis(60)) {
            Ok(()) => {
                last = Instant::now();
                *active = true;
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            Err(_) if last.elapsed() > Duration::from_secs(if *active { 6 } else { 25 }) => break,
            _ => {}
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    let _ = report.join();
    ensure!(
        stop.load(Ordering::Acquire),
        "Camera unavailable or disconnected. Check privacy permissions, close other camera apps and retry."
    );
    Ok(())
}

pub fn screenshot(rgb: &[u8], path: &Path) -> Result<()> {
    image::save_buffer(path, rgb, W as u32, H as u32, image::ColorType::Rgb8)?;
    Ok(())
}

// Timestamp slots maintain real duration through irregular inference intervals.
// The encoder never holds more than the previous frame and a small bounded queue.
type Annotation = (Arc<[crate::track::Detection]>, Arc<crate::vision::Options>);
type Packet = (Arc<Pixels>, Option<Annotation>);
pub struct Sink {
    tx: Sender<Packet>,
    dropped: Arc<AtomicUsize>,
}
impl Sink {
    pub fn push_annotated(
        &self,
        pixels: Arc<Pixels>,
        objects: Arc<[crate::track::Detection]>,
        opts: Arc<crate::vision::Options>,
    ) {
        if self.tx.try_send((pixels, Some((objects, opts)))).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn push(&self, pixels: Arc<Pixels>) {
        if self.tx.try_send((pixels, None)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
pub struct Recorder {
    sink: Option<Arc<Sink>>,
    thread: Option<thread::JoinHandle<Result<()>>>,
    pub start: Instant,
    pub dropped: Arc<AtomicUsize>,
}
impl Recorder {
    pub fn begin(path: &Path) -> Result<Self> {
        let mut child = ffmpeg()
            .args([
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-s",
                "1280x720",
                "-framerate",
                "30",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "libx264",
                "-threads",
                "2",
                "-preset",
                "ultrafast",
                "-crf",
                "21",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+frag_keyframe+empty_moov",
                "-g",
                "30",
                "-n",
            ])
            .arg(path)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot start encoder")?;
        let mut stdin = child.stdin.take().unwrap();
        let (tx, rx) = bounded::<Packet>(3);
        let start = Instant::now();
        let thread = thread::spawn(move || {
            let mut count = 0u64;
            let mut scratch = Vec::new();
            let write = (|| -> Result<()> {
                let paint = crate::overlay::Overlay::new();
                for (pixels, annotation) in rx {
                    let slot = (pixels.time.saturating_duration_since(start).as_secs_f64() * 30.)
                        .round() as u64;
                    if slot < count {
                        continue;
                    }
                    if count != 0 {
                        while count < slot {
                            stdin.write_all(&scratch)?;
                            count += 1;
                        }
                    }
                    scratch.clone_from(&pixels.rgb);
                    if let Some((objects, opts)) = annotation
                        && opts.annotate
                    {
                        paint.paint(&mut scratch, &objects, &opts);
                    }
                    stdin.write_all(&scratch)?;
                    count = slot + 1;
                }
                if count > 0 {
                    let end = (start.elapsed().as_secs_f64() * 30.).round() as u64;
                    while count < end {
                        stdin.write_all(&scratch)?;
                        count += 1;
                    }
                }
                Ok(())
            })();
            drop(stdin);
            let result = child.wait_with_output()?;
            ensure!(
                result.status.success(),
                "Encoder failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            write?;
            ensure!(count > 0, "No frames recorded");
            Ok(())
        });
        let dropped = Arc::new(AtomicUsize::new(0));
        Ok(Self {
            sink: Some(Arc::new(Sink {
                tx,
                dropped: dropped.clone(),
            })),
            thread: Some(thread),
            start,
            dropped,
        })
    }
    pub fn push(&mut self, pixels: Arc<Pixels>) {
        self.sink.as_ref().unwrap().push(pixels);
    }
    pub fn sink(&self) -> std::sync::Weak<Sink> {
        Arc::downgrade(self.sink.as_ref().unwrap())
    }
    pub fn failed(&self) -> bool {
        self.thread.as_ref().unwrap().is_finished()
    }
    pub fn finish(&mut self) -> Result<()> {
        self.sink.take();
        if let Some(h) = self.thread.take() {
            h.join()
                .map_err(|_| anyhow::anyhow!("Encoder stopped unexpectedly"))??
        }
        Ok(())
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
pub fn sample(rgb: Vec<u8>) -> Arc<Pixels> {
    Arc::new(Pixels {
        rgb,
        time: Instant::now(),
        capture_fps: 0.,
        pool: bounded(1).0,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apple_capture_is_camera_only() {
        let list = "[AVFoundation indev @ 0x12] AVFoundation video devices:\n[AVFoundation indev @ 0x12] [0] FaceTime HD Camera\n[AVFoundation indev @ 0x12] [3] USB [HD]\n[AVFoundation indev @ 0x12] [4] Capture screen 0\n[AVFoundation indev @ 0x12] AVFoundation audio devices:\n[AVFoundation indev @ 0x12] [0] MacBook Mic";
        let result = apple_devices(list).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!((result[1].name.as_str(), result[1].index), ("USB [HD]", 3));
        assert!(apple_devices("Unknown input format").is_err());
    }
    #[test]
    fn negotiated_rates() {
        let slow = "pixel_format=nv12 min s=1280x720 fps=30 max s=1280x720 fps=30";
        assert!(!may_support_60(slow));
        assert!(may_support_60("unknown"));
        assert!(may_support_60(&format!(
            "{slow}\nmin s=1280x720 fps=30 max s=1280x720 fps=60"
        )));
    }
    #[test]
    fn discovery() {
        let found = parse_devices(
            "\"USB\" (video)\n\"USB\" (video)\n\"Mic\" (audio)\n\"Integrated Webcam\" (none)",
        );
        assert_eq!(found.len(), 3);
        assert_eq!(found[1].index, 1);
    }
    #[test]
    fn latest_frame_wins() {
        let (tx, rx) = bounded(1);
        replace(&tx, &rx, 1);
        replace(&tx, &rx, 2);
        assert_eq!(rx.recv().unwrap(), 2);
    }
}
