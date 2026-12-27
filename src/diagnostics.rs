use crate::{
    H, W,
    media::{self, Feed},
    overlay::Overlay,
    vision::{CLASSES, Detector, Options},
};
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
pub fn run(args: &[String]) -> Result<()> {
    ensure!(
        args.len() >= 5,
        "Use --bench PHOTO|camera SIZE cpu|auto REPORT [export]"
    );
    ensure!(
        matches!(args[3].as_str(), "cpu" | "auto"),
        "Expected cpu or auto"
    );
    let opts = Options {
        size: args[2].parse()?,
        cpu: args[3] == "cpu",
        ..Default::default()
    };
    let mut report = std::fs::File::create_new(&args[4])?;
    let t = Instant::now();
    let mut detector = Detector::new(&opts)?;
    writeln!(
        report,
        "Session initialization: {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.
    )?;
    let camera = args[1] == "camera";
    let input = if camera {
        vec![0; W * H * 3]
    } else {
        let img = image::open(&args[1])?;
        let img = img.thumbnail(W as u32, H as u32).into_rgb8();
        let mut canvas = image::RgbImage::new(W as u32, H as u32);
        image::imageops::replace(
            &mut canvas,
            &img,
            ((W as u32 - img.width()) / 2) as i64,
            ((H as u32 - img.height()) / 2) as i64,
        );
        canvas.into_raw()
    };
    let paint = Overlay::new();
    let mut rgb = input.clone();
    for _ in 0..5 {
        detector.detect(&rgb, &opts)?;
    }
    let feed = if camera {
        Some(Feed::open(
            media::cameras()?.into_iter().next().context("No camera")?,
        ))
    } else {
        None
    };
    if let Some(feed) = &feed {
        let opening = Instant::now();
        for _ in 0..60 {
            feed.frames
                .recv_timeout(Duration::from_secs(35))
                .context("Camera warm-up failed")?;
        }
        writeln!(
            report,
            "Camera open + first 60 frames: {:.2} s",
            opening.elapsed().as_secs_f64()
        )?;
    }
    let frames: usize = if camera { 600 } else { 100 };
    let mut stages = [0f64; 6];
    let mut intervals = Vec::with_capacity(frames);
    let mut prev = Instant::now();
    let mut times = Vec::with_capacity(frames);
    let mut objects = vec![];
    let mut start = Instant::now();
    // Time live frames between completed inferences, excluding startup.
    for i in 0..frames + usize::from(camera) {
        let mut acquired = None;
        let wait = Instant::now();
        if let Some(feed) = &feed {
            let mut p = feed
                .frames
                .recv_timeout(Duration::from_secs(35))
                .context("No live camera frame")?;
            acquired = Some(p.time);
            std::mem::swap(&mut p.rgb, &mut rgb);
        } else {
            rgb.copy_from_slice(&input)
        }
        let waited = wait.elapsed();
        let (d, ms) = detector.detect(&rgb, &opts)?;
        let draw = Instant::now();
        paint.paint(&mut rgb, &d, &opts);
        objects = d;
        if camera && i == 0 {
            start = Instant::now();
            prev = start;
            continue;
        }
        let [prep, decode, track] = detector.timings;
        for (sum, value) in stages.iter_mut().zip([
            prep,
            decode,
            track,
            draw.elapsed().as_secs_f32() * 1000.,
            waited.as_secs_f32() * 1000.,
            acquired.map_or(0., |t| t.elapsed().as_secs_f32() * 1000.),
        ]) {
            *sum += value as f64;
        }
        intervals.push(prev.elapsed().as_secs_f64() * 1000.);
        prev = Instant::now();
        times.push(ms);
    }
    let seconds = start.elapsed().as_secs_f64();
    drop(feed);
    times.sort_by(f32::total_cmp);
    writeln!(
        report,
        "{} 1280x720 -> {} | {} | {frames} frames | {:.2} FPS | mean {:.2} ms | p50 {:.2} ms | p95 {:.2} ms",
        if camera { "Camera" } else { "Image" },
        opts.size,
        if detector.accelerated {
            crate::vision::ACCELERATOR
        } else {
            "CPU"
        },
        frames as f64 / seconds,
        times.iter().sum::<f32>() / frames as f32,
        times[frames / 2 - 1],
        times[frames * 95 / 100 - 1]
    )?;
    intervals.sort_by(f64::total_cmp);
    let slow = &intervals[frames - frames.div_ceil(100)..];
    writeln!(
        report,
        "Mean ms [preprocess, decode incl NMS, tracking, export overlay, wait/copy, camera pipe to overlay] {:.4?}",
        stages.map(|v| v / frames as f64)
    )?;
    writeln!(
        report,
        "Frame ms p50 {:.3} p95 {:.3} p99 {:.3} | slowest 1% {:.2} FPS",
        intervals[frames / 2 - 1],
        intervals[frames * 95 / 100 - 1],
        intervals[frames * 99 / 100 - 1],
        1000. * slow.len() as f64 / slow.iter().sum::<f64>()
    )?;
    if !camera {
        for d in objects {
            writeln!(
                report,
                "{} #{} {:.1}% {:?}",
                CLASSES[d.class],
                d.id,
                d.score * 100.,
                d.bbox
            )?;
        }
        if args.get(5).is_some_and(|a| a == "export") {
            let base = Path::new(&args[4]);
            media::screenshot(&rgb, &base.with_extension("png"))?;
            let mut rec = media::Recorder::begin(&base.with_extension("mp4"))?;
            for _ in 0..30 {
                rec.push(media::sample(rgb.clone()));
                std::thread::sleep(Duration::from_millis(33));
            }
            rec.finish()?;
            writeln!(
                report,
                "Encoder queue drops: {}",
                rec.dropped.load(std::sync::atomic::Ordering::Relaxed)
            )?;
        }
    }
    Ok(())
}
