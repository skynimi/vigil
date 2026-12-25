# Verification report

## Version 1.1 cross-platform update

Eight hardware-free release tests passed on Windows, including the new test for AVFoundation camera indexes, screen exclusion and audio exclusion. The opt-in webcam test was skipped for this update. The application, ONNX Runtime and FFmpeg have both arm64 and x86_64 slices in the Mac bundle. The Mac build is cross-compiled and has no native Mac performance measurements. See [MACOS.md](MACOS.md) for test instructions and signature limitations.

## Version 1.0 Windows measurements

Measurements on the Windows x64 development computer used its Integrated Webcam and Intel Arc Graphics. All measurements used release optimization, YOLOv8n and ONNX Runtime 1.22.0. This is a single system, with no control over other applications, lighting or thermal state.

## Camera results

The camera was asked for 1280 × 720 at 30 FPS. The diagnostics command ran five inference warm-ups and discarded 60 initial camera frames. Opening the camera and receiving those frames took 4.20–4.21 seconds. Each row below measures the following 100 processed frames. FPS includes waiting on the camera, preprocessing, detection, tracking and drawing. Latencies cover only ONNX Session.run. These are headless measurements and exclude GUI presentation and video encoding.

| Input | Provider | FPS | Mean inference | Median | p95 |
| --- | --- | ---: | ---: | ---: | ---: |
| 320 | CPU | 19.74 | 15.97 ms | 15.42 ms | 22.25 ms |
| 416 | DirectML | 19.84 | 7.00 ms | 6.95 ms | 7.68 ms |

**The 30 FPS live target was not reached here.** A separate FFmpeg DirectShow NV12 test with raw stream copy to a null sink took 10.609 seconds for 210 frames, about 19.8 FPS even without inference. This points to capture as a limiting factor in these conditions. The camera advertises 30 FPS. The cause of the lower delivery rate was not established.

The separate pipeline test started on CPU, paused, checked that no frames arrived, resumed, observed DirectML after 29.0 seconds, received 100 more frames at 20.02 FPS and shut down successfully. DirectML startup varied widely between runs, from a fraction of a second to around 32 seconds. The GUI compiles DirectML in the background and continues inference on CPU during startup. No webcam images, class logs or recordings were retained.

## Repeatable image workload

The public [Ultralytics bus example](https://github.com/ultralytics/ultralytics/blob/main/ultralytics/assets/bus.jpg) was fitted into a black 1280 × 720 canvas with aspect ratio preserved. Its SHA-256 was `C02019C4979C191EB739DDD944445EF408DAD5679ACAB6FD520EF9D434BFBC63`. After five warm-ups, each iteration copied this same image, resized it, ran inference, filtered, tracked and annotated it. No camera, texture upload, file decoding or video encoding was timed in the loop. These throughputs indicate available processing capacity, not live FPS.

| Input | Provider | Frames | FPS | Mean inference | Median | p95 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 320 | CPU | 100 | 46.40 | 19.80 ms | 21.77 ms | 26.53 ms |
| 416 | DirectML | 100 | 100.81 | 7.57 ms | 7.10 ms | 11.42 ms |
| 512 | CPU | 100 | 18.29 | 51.46 ms | 51.62 ms | 63.55 ms |
| 640 | CPU | 100 | 12.09 | 78.37 ms | 77.72 ms | 98.85 ms |

The 320 and 416 image rows used the release build before the change to startup defaults. The camera and larger CPU samples were taken during development before the last label-placement adjustment. The 416 DirectML test identified one bus and three people. The annotated PNG was visually inspected. The MP4 test sent 30 copies of that annotated image at approximately 33 ms intervals and reported zero encoder queue drops. FFmpeg decoded 31 H.264 frames at 720p over 1.03 seconds. Timeline resampling explains the extra frame.

## Test coverage

- Seven hardware-free release tests passed. They check bounding-box IoU, assignment and expiry, class filtering and suppression, input padding and channels at all four sizes, duplicate camera names, latest-frame replacement and adjacent label placement.
- A separate opt-in camera lifecycle test passed. The restricted environment also exercised the camera-open failure path. No physical unplug test was performed.
- The standby GUI rendered in a native window and the screenshot test exited successfully. Manual coverage of every control, live recording during movement, prolonged operation, a forced GPU driver failure, memory pressure on an 8 GB machine and Linux have not been verified. The application is unsigned.
- Cargo fmt, Clippy with warnings denied, offline release tests, the PowerShell build script and release linking passed. Runtime archives were verified by SHA-256. An explicit CPU run exercised the CPU execution path.

## Reproduce

Use a new output filename for each run. The executable is a Windows GUI program. Use Start-Process with -Wait to collect CLI results, then read the report file. Commands below assume a PowerShell prompt in the Vigil directory. Put the test image in this directory first.

```powershell
Start-Process .\Vigil.exe -Wait -ArgumentList '--bench bus.jpg 416 cpu image-test.txt export'
Get-Content .\image-test.txt
.\runtime\ffmpeg.exe -v error -i image-test.mp4 -f null -
```

Use 320, 416, 512 or 640 and either cpu or auto. Optional export writes PNG and MP4 files only in photo mode. The following commands activate the first enumerated webcam. Close other camera apps before running them.

```powershell
Start-Process .\Vigil.exe -Wait -ArgumentList '--bench camera 320 cpu live-test.txt'
Get-Content .\live-test.txt
cargo test --release --locked camera_lifecycle -- --ignored --nocapture
```

To render the idle UI for a regression check without opening the camera, run

```powershell
$env:VIGIL_SMOKE_PNG = "$PWD\standby.png"
cargo run --locked --release --features ui-smoke
Remove-Item Env:VIGIL_SMOKE_PNG
```


## Repeat run

A repeat of the lifecycle test in Auto mode timed out waiting for the first frame during a period when even ordinary shell commands stalled. The initial passing test and the two warmed-up camera runs are reported above. The cause of this intermittent timeout remains unresolved. Windows subsequently logged an unexpected shutdown (events 41 and 6008, bug-check code 0). These events do not identify a cause. The release now defaults to Speed at 320 px and CPU only. The optional Auto provider retains DirectML with CPU fallback. If startup stalls, stop and restart the camera and inspect vigil.log.

**Final CPU retest** — After the restart the release camera lifecycle test passed with the new CPU-only default. It exercised the first frame, pause, resume, delivery of 100 additional frames at 24.33 FPS and shutdown. This is a pipeline measurement without GUI presentation, export or a 60-frame camera warm-up. It does not replace the steady-state table above. The hardware test uses CPU unless the VIGIL_TEST_DML environment variable is set.


