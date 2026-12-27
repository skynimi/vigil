#![cfg_attr(windows, windows_subsystem = "windows")]
mod controls;
mod diagnostics;
mod glass;
#[cfg(target_os = "macos")]
mod macos;
mod media;
mod overlay;
mod pipeline;
mod profile;
mod track;
mod ui;
mod vision;
use anyhow::{Context, Result};
use std::path::PathBuf;
const W: usize = 1280;
const H: usize = 720;
fn bundle() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    (dir.ends_with("Contents/MacOS")).then(|| dir.parent().unwrap().to_owned())
}
fn runtime() -> PathBuf {
    if let Some(contents) = bundle() {
        return contents.join("Resources");
    }
    let local = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("runtime");
    if local.is_dir() {
        local
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("runtime")
    }
}
fn data() -> PathBuf {
    directories::ProjectDirs::from("", "Vigil", "Vigil")
        .map(|p| p.data_local_dir().to_owned())
        .unwrap_or_else(std::env::temp_dir)
}
fn init() -> Result<()> {
    #[cfg(windows)]
    {
        // Preload the pinned app-local DML dependency before loading ORT.
        let path = runtime().join("DirectML.dll");
        if path.is_file() {
            unsafe {
                match libloading::Library::new(path) {
                    Ok(dll) => std::mem::forget(dll),
                    Err(e) => log::warn!("DirectML preload failed: {e}"),
                }
            }
        }
    }
    let file = if cfg!(windows) {
        runtime().join("onnxruntime.dll")
    } else if cfg!(target_os = "macos") {
        bundle()
            .map(|c| c.join("Frameworks"))
            .unwrap_or_else(runtime)
            .join("libonnxruntime.dylib")
    } else {
        runtime().join("libonnxruntime.so")
    };
    anyhow::ensure!(
        file.is_file(),
        "Missing {}. Reinstall the complete Vigil package.",
        file.display()
    );
    ort::init_from(file.to_string_lossy())
        .commit()
        .context("ONNX Runtime initialization")?;
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    #[cfg(target_os = "macos")]
    if args.first().is_some_and(|a| a == "--check-menu") {
        return macos::check_menu();
    }
    let dir = data();
    std::fs::create_dir_all(&dir)?;
    let file = std::fs::File::create(dir.join("vigil.log"))?;
    simplelog::WriteLogger::init(log::LevelFilter::Info, simplelog::Config::default(), file)?;
    std::panic::set_hook(Box::new(|p| log::error!("{p}")));
    let result = if args.first().is_some_and(|s| s == "--bench") {
        init().and_then(|_| diagnostics::run(&args))
    } else {
        std::fs::create_dir_all(dir.join("Captures"))?;
        let problem = std::panic::catch_unwind(init)
            .map_err(|_| anyhow::anyhow!("ONNX Runtime failed to load. Reinstall Vigil."))
            .and_then(|r| r)
            .err()
            .map(|e| format!("{e:#}"));
        ui::launch(problem)
    };
    if let Err(e) = &result {
        log::error!("{e:#}");
    }
    result
}
