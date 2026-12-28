#!/bin/bash
# Build and ad hoc sign a native app on the current Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo "Run this script on macOS." >&2; exit 1; }
export MACOSX_DEPLOYMENT_TARGET=13.3
export CARGO_TARGET_DIR="$PWD/target"
mkdir -p .cache runtime dist
cache="$PWD/.cache"
fetch() {
  local path="$cache/$1" url="$2" expected="$3"
  if [[ ! -f "$path" ]] || [[ "$(shasum -a 256 "$path" | cut -d' ' -f1)" != "$expected" ]]; then
    curl -fLsS --retry 3 "$url" -o "$path.part"
    [[ "$(shasum -a 256 "$path.part" | cut -d' ' -f1)" == "$expected" ]] || { echo "Invalid checksum for $1" >&2; exit 1; }
    mv "$path.part" "$path"
  fi
}
echo "05c7d0598f735fb9b74c0ac0074cf0142347448949209358a520cfd94ad73a54  yolov8n-oiv7.onnx" | shasum -a 256 -c -
cp yolov8n-oiv7.onnx runtime/yolo.onnx
# 1.22.0 aborts during logger teardown on macOS (microsoft/onnxruntime#24579).
version=1.23.2
ort=onnxruntime-osx-universal2-$version
fetch ort.tgz "https://github.com/microsoft/onnxruntime/releases/download/v$version/$ort.tgz" 49ae8e3a66ccb18d98ad3fe7f5906b6d7887df8a5edd40f49eb2b14e20885809
tar -xOf "$cache/ort.tgz" "./$ort/lib/libonnxruntime.$version.dylib" > runtime/libonnxruntime.dylib
case "$(uname -m)" in
  arm64)
    arch=aarch64
    fetch arm.whl https://files.pythonhosted.org/packages/40/5c/f3d8a657d362cc93b81aab8feda487317da5b5d31c0e1fdfd5e986e55d17/imageio_ffmpeg-0.6.0-py3-none-macosx_11_0_arm64.whl b1ae3173414b5fc5f538a726c4e48ea97edc0d2cdc11f103afee655c463fa742
    wheel=arm.whl ;;
  x86_64)
    arch=x86_64
    fetch intel.whl https://files.pythonhosted.org/packages/da/58/87ef68ac83f4c7690961bce288fd8e382bc5f1513860fc7f90a9c1c1c6bf/imageio_ffmpeg-0.6.0-py3-none-macosx_10_9_intel.macosx_10_9_x86_64.whl 9d2baaf867088508d4a3458e61eeb30e945c4ad8016025545f66c4b5aaef0a61
    wheel=intel.whl ;;
  *) echo "Unsupported architecture" >&2; exit 1 ;;
esac
unzip -p "$cache/$wheel" "imageio_ffmpeg/binaries/ffmpeg-macos-$arch-v7.1" > runtime/ffmpeg
chmod 755 runtime/ffmpeg
cargo test --locked --release
cargo build --locked --release
stage="$(mktemp -d "$PWD/target/macos.XXXXXX")"
app="$stage/Vigil.app"
c="$app/Contents"
mkdir -p "$c"/{MacOS,Frameworks,Helpers,Resources}
cp macos/Info.plist "$c/"
cp macos/Vigil.icns runtime/yolo.onnx LICENSE "$c/Resources/"
cp target/release/vigil "$c/MacOS/Vigil"
cp runtime/libonnxruntime.dylib "$c/Frameworks/"
cp runtime/ffmpeg "$c/Helpers/"
tar -xOf "$cache/ort.tgz" "./$ort/LICENSE" > "$c/Resources/ORT-LICENSE.txt"
tar -xOf "$cache/ort.tgz" "./$ort/ThirdPartyNotices.txt" > "$c/Resources/ORT-Notices.txt"
for f in runtime/*.txt; do
  case "$f" in *DirectML*|*ORT-*) continue ;; esac
  if [[ -f "$f" ]]; then cp "$f" "$c/Resources/"; fi
done
codesign --force --sign - "$c/Helpers/ffmpeg"
codesign --force --sign - "$c/Frameworks/libonnxruntime.dylib"
codesign --force --sign - "$app"
bash macos/check.sh "$app"
ditto -c -k --keepParent "$app" "dist/Vigil-$arch.zip"
echo "Built $app and $PWD/dist/Vigil-$arch.zip"

