# Vigil 1.3.0 for Mac

The original 1.2.0 universal ZIP includes ONNX Runtime 1.22.0, which can [abort at shutdown on macOS](https://github.com/microsoft/onnxruntime/issues/24579). Vigil 1.3.0 includes ONNX Runtime 1.23.2 and the corrected five-preset menu. The native build targets macOS 13.3 or later and includes the model and FFmpeg 7.1. No Homebrew, Rust installation or network connection is required to run the packaged app.

## Install and use

1. Double-click the Mac ZIP in Finder. Drag the complete **Vigil.app** to Applications and open it.
2. The build is ad hoc signed and has no Apple Developer ID or notarization. If macOS displays an unidentified-developer warning, follow [Apple’s instructions for opening a trusted app](https://support.apple.com/en-us/102445). If in doubt, build locally from the source package.
3. Select a camera and click **Start camera**. Allow access when prompted. If you previously declined, enable Vigil in [System Settings → Privacy & Security → Camera](https://support.apple.com/guide/mac-help/control-access-to-your-camera-mchlf6d108da/mac). Relaunch and refresh the camera list after a permissions change.
4. CPU only and Speed are the defaults. To try hardware acceleration, stop capture and choose **Auto**. The app continues on CPU while Core ML initializes. The Core ML label indicates the active execution provider. Actual CPU, GPU and Neural Engine placement is decided by Core ML and can vary by operation. If initialization or inference fails, Vigil falls back to CPU.
5. Use Screenshot or Record to save the annotated preview. **Captures** opens Finder. Pause freezes the preview and ends any recording while keeping the camera open. Stop releases it. Use the Fullscreen button or F11, which may require Fn. Escape leaves fullscreen.

Settings, captures and the latest log are in `~/Library/Application Support/Vigil.Vigil/`. Use Finder → Go → Go to Folder to visit it. Logs are replaced on launch. The camera helper uses a video-only source. Audio and screen capture are excluded from the camera picker. The app requests 720p at 30 FPS and retries without an explicit size when necessary. The available frame rate depends on the device and lighting.

## Build on a Mac

Install Xcode Command Line Tools with `xcode-select --install` and a current stable [Rust toolchain](https://rustup.rs/). Run these commands from the source folder in Terminal.

```bash
bash macos/build.sh
```

The script verifies the bundled model and downloads and verifies dependencies by SHA-256, runs tests, compiles an optimized executable for the current architecture, assembles a fresh bundle, signs it locally and asks Apple’s codesign to verify it. The script prints the app path and creates a ZIP in `dist/`. Building under Rosetta targets Intel. For Apple silicon, use a native terminal and a matching Rust toolchain. The Windows build script is separate.

## Verify on macOS

The build runs this check before packaging. To repeat it on an installed bundle without activating the camera, run the following from the source directory.

```bash
bash macos/check.sh /Applications/Vigil.app
```

It verifies the code signature and Info.plist, synthesizes a test frame, runs the bundled model on CPU and checks image export and video decoding. The test uses temporary files. The application log is recreated. For a live check, use the GUI to test camera permission, switching devices, overlays, pause and resume, then start a short recording and inspect it in QuickTime Player.

## Verification limits

The native Apple silicon build passed signature verification, CPU inference, PNG export, MP4 decoding and clean shutdown on an M2 MacBook Air running macOS 27.0.1. These tests do not establish Intel compatibility, Gatekeeper acceptance or performance on other Macs. The Windows results in BENCHMARKS.md describe a different platform.

The [AVFoundation input](https://ffmpeg.org/ffmpeg-devices.html#avfoundation) and [ONNX Runtime Core ML provider](https://onnxruntime.ai/docs/execution-providers/CoreML-ExecutionProvider.html) are platform-specific. The tracker, filters, model, overlay logic and recording timeline are shared with Windows. Licensing and model attribution are in README.md and the bundle’s Contents/Resources folder.


## Native menus

While Vigil runs, use the Vigil item in the system menu bar or the Camera menu in the app. Show Vigil restores a minimized window. Closing the window quits the app. Commands that need a camera require a selected device and camera permission.

| Command | Shortcut |
| --- | --- |
| Start or stop camera | Command-K |
| Pause or resume | Command-P |
| Toggle detection | Command-D |
| Toggle tracking | Command-T |
| Screenshot | Command-S |
| Start or finish recording | Command-R |
| Open Captures | Command-O |
| Performance overlay | Command-I |
| Settings | Command-comma |

Both menus also offer fullscreen. Quit Vigil in the status menu exits through normal recording finalization. The macOS CI check runs the executable with `--check-menu` to dispatch non-camera commands on both AppKit menus.
