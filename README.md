# Vigil · local object detection

Vigil runs YOLOv8n pretrained on Open Images V7 on live 720p webcam frames. Rust owns the GUI, inference, tracking, overlays, queues and recorder timing. FFmpeg handles device I/O and H.264 encoding. Windows x64 is the tested platform.

The new vocabulary includes broad and specific labels that can overlap. Coverage and confidence vary by subject. Previous 80-category preferences reset on upgrade. Keep the executable and its matching model together.

## Mac installation

Build this edition with `bash macos/build.sh` on macOS 13.3 or later. See [macOS installation, build and verification](MACOS.md) for camera permissions, Core ML and the Mac build scripts.

## Run the Windows portable build

1. Extract the **whole** ZIP to a writable folder. Keep `Vigil.exe` beside `runtime`. The included release needs no Python, Rust, network connection, administrator access or model download.
2. Launch `Vigil.exe`. Choose the camera and press **Start camera**. Windows must allow desktop apps to access the camera. No camera opens until you start it.
3. Start with **Speed** and **CPU only**, the defaults. Select **Auto** to opt into DirectML on a stable graphics driver. Auto starts on CPU while DirectML prepares the graph. The preview displays the active provider. Preparation took up to about 32 seconds here. The app keeps one idle GPU session for reuse. CPU fallback also handles GPU inference errors.
4. Use **Pause** to freeze the view and suspend inference. The camera stays open, incoming frames are discarded and an active recording finishes. **Stop** releases the camera and resets tracking. Stop before changing device, preset or provider. F11 toggles fullscreen and Escape exits fullscreen.
5. **Screenshot** writes an annotated PNG. **Record** writes an annotated H.264 MP4 without audio. Press **End recording** and wait for the save message. Closing the app also finalizes video. Open **Captures** for the files.

The application does not send frames or detections to a server. Recording and snapshots are explicit actions. The app saves settings on normal exit. On Windows the data folder is `%LOCALAPPDATA%\Vigil\Vigil\data`. It contains `settings-v1.json`, `vigil.log` and `Captures\`. The log is recreated on launch. The diagnostic command also writes to this log.

## Camera workspace

The top bar contains the camera menu, refresh, performance, settings and fullscreen controls. Stop capture before changing camera, model resolution or provider. The lower controls operate the camera, pause, detection, tracking, screenshot, recording and additional options in that order. Hover for labels. The last menu opens category filters and the Captures folder. Move the pointer to restore hidden controls. Escape closes open panels before leaving fullscreen.

Settings include System, Light and Dark appearances, reduced motion, transparency, annotation preferences and recording options. Turning detection off leaves the camera running. Annotations can lag when the model cannot keep up. Avoid depending on detections for safety decisions.

**Windows stability note.** The experimental custom glass renderer stalled during a live run on the development PC and Windows restarted. The cause is unresolved. Windows therefore defaults to Reduce transparency and the standard egui texture path. Keep this setting on for drivers with stability issues. Use `Vigil.exe --safe` to start with standard textures and CPU inference. This still requires a working OpenGL driver. Enabling the optional glass renderer can require restarting Vigil.

See [the performance audit](PERFORMANCE.md) for measurements and limitations.

## Tuning

| Preset | Model input | Suggested use |
| --- | ---: | --- |
| Turbo | 256 � 160 | Lowest latency, less small-object detail |
| Speed | 320 � 192 | Default for CPU or limited power |
| Balanced | 416 � 256 | More detail for integrated graphics |
| Detail | 512 � 288 | More pixels for smaller objects |
| Precision | 640 � 384 | Highest input resolution, heaviest load |

The preview and saved media remain at 1280 × 720 in every preset. Capture negotiates 720p60 when requested, then 720p30 and finally the device default. Windows tries NV12 first at each explicit rate. Other aspect ratios are padded. A camera can supply fewer frames than requested.

- Confidence starts at 20%. Increase it to suppress low-scoring predictions. Scores are model estimates.
- IoU starts at 45%. Lower it to merge more overlapping predictions of the same class. When two person labels or two common road vehicle labels overlap above 85% IoU, Vigil keeps the higher score. **Categories** searches and toggles [601 Open Images categories](src/classes.rs), including headphones, guitars, helmets and tools. A hidden top prediction is discarded. Changes take effect on the next processed frame.
- The optional overlay reports capture, inference and UI rates independently, plus the most recent ONNX run time, backend and object count. Click the overlay to collapse it. The Advanced section plots recent inference speed, latency and object count. All views run locally.
- Tracking uses a class-aware greedy match, velocity prediction and overlap. IDs can survive eight missed detections. They may change at occlusions, class changes or crossings. IDs are local to one run. The detector keeps at most 100 objects per frame.
- Recording uses a 30 FPS timeline. It repeats previous frames across gaps and skips excess frames in the same slot. A bounded queue drops inputs under encoder overload. Disk usage grows throughout a recording.

## Build or repair on Windows

Install stable 64-bit Rust using [rustup](https://rustup.rs/). On Windows the MSVC toolchain needs the Visual Studio C++ build tools and Windows SDK. The verified GNU build used stable Rust 1.101.0, the x86_64-pc-windows-gnu host, and 64-bit MinGW-w64 GCC 16.2 with its bin directory on PATH, including as, dlltool and gcc. Use a recent stable Rust with 2024 edition support. For an 8 GB development machine, set `$env:CARGO_BUILD_JOBS = '2'`.

From the project directory in PowerShell, close Vigil and run

```powershell
.\build.ps1
```

The script checks for assets, runs release tests, builds with Cargo.lock and places Vigil.exe next to runtime. The first source build requires internet for dependencies. To install only the model and native dependencies, run `.\setup.ps1`. To verify or restore assets and rebuild, use `.\build.ps1 -RefreshAssets`. The setup script uses curl.exe, validates pinned SHA-256 digests and extracts selected files from NuGet and the imageio-ffmpeg Windows wheel. It does not install Python packages. Download archives remain in .cache and may be removed after setup.

```powershell
cargo fmt --check
cargo clippy --locked --release --all-targets --all-features -- -D warnings
cargo test --locked --release
cargo build --locked --release
```

The normal tests use no camera. See [PERFORMANCE.md](PERFORMANCE.md) for current measurements and opt-in device tests. BENCHMARKS.md records earlier versions. The Rust ort binding is pinned to 2.0.0-rc.12, a prerelease binding tested here with ONNX Runtime 1.22.0. Upgrade them together and rerun the model and camera checks. The GUI uses eframe 0.31.1 with the glow renderer.

## Layout

| Module | Responsibility |
| --- | --- |
| main | Runtime loading, logs, diagnostics dispatch |
| media | DirectShow, AVFoundation or V4L2 capture, timeout supervisor, buffer pool, PNG and MP4 |
| pipeline | Asynchronous inference, pause and cancellation, latest-frame mailboxes |
| vision | Reusable CHW input, bilinear resize, letterbox mapping, ONNX sessions, class-aware NMS |
| track / overlay | ID assignment and annotation shared by display and exports |
| ui | egui controls, metrics, settings and background saves |
| diagnostics / profile | Repeatable photo, camera and UI measurements |
| glass / glass.frag | OpenGL preview and optional glass controls |
| controls | Vector icons and animated switches |

The capture and preview queues each hold one pending frame. Stale work is replaced. The encoder receives raw frames and annotations through a three-frame queue and draws its own overlay. Frame storage is recycled when the last consumer releases it. The CPU session uses up to four intra-op threads. The GUI stays independent of model execution and video encoding.

Linux support is experimental. Provide FFmpeg with V4L2 and libx264 on PATH, a compatible CPU `runtime/libonnxruntime.so` and the same `runtime/yolo.onnx`. Install native GUI build prerequisites and build with Cargo. Device enumeration checks /dev/video0 through /dev/video31 and can list non-capture nodes. The Windows setup script, portable binary and DirectML path target Windows x64 only. The macOS app uses AVFoundation, Core ML and CPU inference.

## Troubleshooting

- **No camera or disconnected** — Close competing camera apps, check Windows Settings → Privacy & security → Camera and desktop app access, reconnect, refresh the camera list and start again. The stream supervisor stops a stalled source after six seconds, with fallback attempts on startup. Check the log for driver messages.
- **Slow preview** — Compare the metrics with the tests below. Try Speed, improve lighting, stop recording, close other GPU-heavy apps or select CPU only. Some devices reduce frame rate under low light. Camera exposure is left to the driver.
- **Missing DLL, model or FFmpeg** — Extract the whole package again or run setup.ps1. Check the Microsoft Visual C++ 2015–2022 x64 runtime if ORT fails to load. Use a current graphics driver for DirectML and OpenGL.
- **No detections** — Reset detection settings, check categories and confirm the subject is an Open Images category. Small or partially hidden objects may need a larger preset.
- **Cannot save** — Check free space and write access to the data folder. Use Stop before unplugging the device. Inspect vigil.log after an encoder failure.
- **Reset preferences** — Close Vigil and rename settings-v1.json. Invalid settings are ignored.

## Components and licensing

The source is provided under AGPL-3.0-only in [LICENSE](LICENSE), matching the licensing choice for this YOLO-based project. The bundled [Ultralytics Open Images V7 model](https://docs.ultralytics.com/datasets/detect/open-images-v7/) was exported from [official weights](https://github.com/ultralytics/assets/releases/download/v8.4.0/yolov8n-oiv7.pt) using Ultralytics 8.4.40 with dynamic shapes, FP32, opset 17 and simplification disabled. It expects a float32 RGB input and emits one [1, 605, anchors] detection tensor. Do not substitute a model with different class order or output layout.

The bundled [ONNX Runtime DirectML package](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.DirectML/1.22.0), [DirectML 1.15.4](https://www.nuget.org/packages/Microsoft.AI.DirectML/1.15.4), fonts and Rust crates have their own notices in runtime. [FFmpeg 7.1](https://github.com/FFmpeg/FFmpeg/tree/n7.1) is an external GPLv3-or-later executable from the [imageio-ffmpeg 0.6.0 wheel](https://pypi.org/project/imageio-ffmpeg/0.6.0/). Run `runtime\ffmpeg.exe -buildconf` for its build configuration. Review these terms and corresponding-source requirements before redistribution. The Windows build is unsigned. The macOS test bundle is ad hoc signed.

