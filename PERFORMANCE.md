# Vigil performance audit

## Reading the results

Vigil uses the original 601-category FP32 Open Images V7 model. The default input stays at 320 × 192 and the camera canvas at 1280 × 720. Turbo uses 256 × 160 and can miss small subjects. No resolution or precision reduction occurs automatically.

Capture counts completed RGB frames read from the FFmpeg pipe. Inference counts successful model and decode completions. Render FPS counts egui update passes excluding discarded passes. A new result, mouse event or animation may redraw an existing texture. The live pipeline test counts a new preview only when the capture timestamp changes. The recorder resamples to a 30 FPS timeline separately. None of these counters can measure physical screen refresh or sensor exposure.

## Results on the Windows test laptop

The 60 FPS live target was **not achieved**. The final headless lifecycle tests used optimized Rust builds with LTO off. Preview counts distinct input timestamps handed to the receiving thread. A synthetic 60 Hz test pattern uses identical gray pixels and a fresh timestamp at each tick. Its reported rate slightly above 60 reflects scheduling and measurement jitter. It tests the pipeline without a camera or GUI and is not a model-accuracy workload.

| Source | Unique preview FPS | Inferences/s | Slowest 1% FPS | Interval p50 / p95 / p99 ms | Pipe to preview p95 | Pipe to detection result p95 |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| Integrated webcam, 600 frames | 19.83 | 19.83 | 12.30 | 51.76 / 66.16 / 77.08 | 1.80 ms | 21.83 ms |
| Synthetic 60 Hz, 600 frames | 60.08 | 52.07 | 39.85 | 16.62 / 18.40 / 23.70 | 3.24 ms | 40.19 ms |

The physical camera passed start, pause, resume, detection off/on and shutdown after extending the initial timeout. A standalone FFmpeg three-frame probe took 13.47 seconds including launch. The former six-second watchdog could terminate a cold camera before its first frame. The revised startup allows up to 25 seconds per attempt. An active stream still times out after six seconds. DirectShow mode probing skips unsupported 60 Hz requests. Test input exhaustion and a subsequent restart exercised disconnection handling. Physical unplugging remains untested.

### Identical sequential diagnostic, webcam, 320 � 192 CPU

This diagnostic serializes acquisition, inference, tracking and CPU annotation, excluding the display. The first run used the original code with timing probes. A Windows restart separated the runs. A repeat of the original later timed out during camera startup. The table shows actual observations under differing camera delivery conditions. It cannot attribute the change in FPS to the implementation.

| Metric | Before | Revised |
| --- | ---: | ---: |
| Average FPS | 28.99 | 19.82 |
| Slowest 1% FPS | 13.34 | 11.54 |
| Frame p50 / p95 / p99, ms | 31.74 / 60.87 / 71.68 | 51.57 / 74.62 / 81.36 |
| Inference mean / p95, ms | 13.44 / 18.49 | 14.58 / 20.64 |
| Frame wait and handoff, ms | 19.50 | 34.25 |
| Resize and normalization, ms | 0.812 | 0.966 |
| Class reduction, decoding and NMS, ms | 0.528 | 0.368 |
| Tracking, ms | 0.0010 | 0.0013 |
| CPU annotation, ms | 0.188 | 0.241 |
| Mean pipe arrival to annotated result, ms | 15.24 | 16.25 |
| Process CPU seconds / elapsed seconds | 71.11 / 26.68 | 99.88 / 40.76 |
| Average CPU core equivalents | 2.67 | 2.45 |
| Sampled peak working set | 83.8 MiB | 80.0 MiB |
| GPU utilization and sensor-to-display latency | Unmeasured | Unmeasured |

### Controlled image workload

Alternating old and new release binaries on the same photograph, four runs per cell, 100 iterations each following five warmups. Numbers are medians of run summaries. Slowest 1% FPS is the reciprocal of mean frame time in the slowest one percent. This serial workload includes one frame copy and export-style CPU annotation per iteration. It measures repeated inference capacity, never live capture. ORT inference dominated elapsed compute. The faster score reduction did not translate to a measured total throughput improvement.

| Preset | Build | FPS | 1% low FPS | p50 / p95 / p99 frame ms | Mean inference ms | Decode and NMS ms |
| --- | --- | ---: | ---: | --- | ---: | ---: |
| Speed | Original | 59.56 | 39.04 | 16.73 / 22.78 / 24.73 | 14.91 | 0.655 |
| Speed | Revised | 56.81 | 34.68 | 17.59 / 24.76 / 25.48 | 15.82 | 0.484 |
| Turbo | Original | 79.55 | 42.84 | 11.58 / 18.95 / 21.00 | 11.26 | 0.414 |
| Turbo | Revised | 79.12 | 39.79 | 12.13 / 18.83 / 22.87 | 11.46 | 0.301 |

Across all five input sizes, the sample produced matching class names, rounded scores and IDs between builds. Maximum observed coordinate change was below 0.001 pixel. This single-image check does not estimate mAP. The MP4 test reported zero queue drops and decoded successfully. The screenshot examples come from the sample image feature test during development, before the final settings header alignment and Windows default change. They show no private camera content.

## Architecture and tradeoffs

- Capture previously requested 30 FPS and the preview waited for detection and CPU drawing. The new capture worker tries 60 on request and retains the 30 and device-default fallbacks. The tested Windows webcam advertises 1280 × 720 at 30 FPS in both NV12 and YUY2. Faster inference cannot supply missing exposures. Camera conversion and scaling happen in the external FFmpeg process.
- Capture buffers return to a bounded pool on last use. Preprocessing takes the latest frame and bilinearly samples directly into reusable RGB planes, normalized by 255. Most letterbox rows are avoided through stride-aligned rectangles. A one-slot mailbox discards outdated input and recycles the displaced tensor. The ONNX worker borrows the contiguous float buffer.
- ORT uses its existing level 3 optimization default. CPU sessions use at most four intra-op threads. Auto benchmarks the installed platform accelerator with seven runs, ignores two warmups and compares the median to the running CPU estimate. This heuristic uses a neutral accelerator input and live CPU data. It measures provider execution only. The Windows runtime includes DirectML and the macOS runtime uses Core ML. CUDA and OpenVINO require different runtime distributions. CPU-only remains the default. GPU warmup runs outside the UI.
- The decoder scans contiguous groups of 16 confidence values. A group can skip winner updates only if every value is below threshold. Tests cover partial groups, ties and high category indices. Class filtering, class-aware NMS, related-label suppression, box coordinates and model thresholds are unchanged. The tracker runs separately. It damps differences below three pixels, preserves velocity-based assignment and resets identities on toggle. New results can update the current image before another exposure arrives. Late results expire after 250 ms. Moving objects can be offset during overload.
- The UI uses egui and OpenGL. The optional shader reuses one RGB texture, a vertex array and one program. Only new camera timestamps trigger texture uploads. The fragment shader samples nine nearby texels within each toolbar, applies edge displacement, tint and highlights, and leaves the rest of the frame sharp. Solid mode uses a reusable egui texture with partial updates. A CPU frame-time heuristic temporarily reduces effects under load. No synchronous GPU readback is needed for live rendering. CPU RGB to RGBA conversion remains in the standard texture path.
- Detection rectangles and labels use batched egui shapes. PNG and MP4 exports use a separate CPU overlay. Their captions and box widths follow the chosen settings, but exported styling differs from the preview. The recorder holds at most three queued inputs, reuses its last RGB buffer and processes off the UI thread. Overload can drop video inputs. Saving a screenshot copies one frame in a worker. Settings snapshots use shared ownership and are replaced only after a change.
- Thin LTO is enabled for Cargo release builds. The verified dependency lock is retained. The project uses the existing eframe re-export of glow. A framework change would add migration risk without removing the camera limit. I/O binding would still need CPU-accessible scores for decoding. A future GPU reduction kernel could transfer only winners. FP16 and INT8 exports were deferred because the test environment lacks an independent 601-category validation set. No claim of unchanged end-to-end accuracy or measured mAP is made.

## Reproduction

Run from a complete build directory. Use a new filename for each report. The image workload uses the public Ultralytics bus photo from the historical benchmark. The camera commands open the first enumerated device. They do not save frames. Close other camera apps first.

```powershell
cargo fmt --check
cargo clippy --release --locked --all-targets --all-features -- -D warnings
cargo test --release --locked
cargo test --release --locked camera_lifecycle -- --ignored --nocapture
Start-Process .\Vigil.exe -Wait -ArgumentList '--bench camera 320 cpu camera.txt'
Start-Process .\Vigil.exe -Wait -ArgumentList '--bench bus.jpg 320 cpu photo.txt export'
Start-Process .\Vigil.exe -Wait -ArgumentList '--profile-camera solid solid.csv 600'
```

For a stable test host only, replace solid with glass and use a new CSV path. Do not retry on a machine showing graphics resets. The profiler skips the first 60 inference completions and records distinct preview timestamps. Count completed models by the cumulative model_count delta. The sampled latency column can repeat between detections. The GL upload and draw fields refer to the custom callback only. A zero in these columns in compatibility mode means unavailable. Upload time measures the CPU submission call. The UI field measures widget construction. Neither field includes scanout. No camera images or predicted labels enter the CSV.

## Limitations and next checks

On the Windows test system, a live glass session stalled and the PC subsequently restarted. The cause has not been isolated. Last recorded UI interval was 17,658 ms. Across 157 logged samples, CPU-side RGB upload submission averaged 0.43 ms, widget construction 0.11 ms and eframe CPU time 0.57 ms. These partial samples cannot establish stable rendering throughput. The solid comparison, 30-minute soak, GPU utilization and DirectML profiling were stopped for stability. Use the Windows default or --safe. The standard renderer still requires OpenGL.

Physical sensor-to-screen latency needs external instrumentation. The pipe clock starts after camera read, conversion and transfer. No GPU timer queries, FFmpeg-only per-stage color timings, allocator traces or scheduler contention counters were collected. Process CPU estimates exclude FFmpeg and include initialization. Peak working set is sampled, not a leak test. No zero-freeze or zero-leak guarantee is made. Verify driver stability on a separate 60 FPS source, validate GPU providers against labeled images, test physical unplug and reconnect, and repeat with power, temperature and scene lighting controlled before deployment.
