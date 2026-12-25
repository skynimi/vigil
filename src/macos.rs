//! Request camera access in the parent application, before FFmpeg starts.
//! The prompt is asynchronous and the worker can be stopped while it is open.
use anyhow::{Result, ensure};
use block2::RcBlock;
use objc2::{
    class, msg_send,
    rc::autoreleasepool,
    runtime::{AnyObject, Bool},
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeVideo: *const AnyObject;
}

pub fn authorize(stop: &AtomicBool) -> Result<()> {
    let granted = autoreleasepool(|_| {
        // AVMediaTypeVideo is a static NSString. The Objective-C completion
        // handler owns its sender, even if the user stops during the prompt.
        unsafe {
            let device = class!(AVCaptureDevice);
            let status: isize =
                msg_send![device, authorizationStatusForMediaType: AVMediaTypeVideo];
            if status != 0 {
                return status == 3;
            }
            let (tx, rx) = crossbeam_channel::bounded(1);
            let callback = RcBlock::new(move |result: Bool| {
                let _ = tx.try_send(result.as_bool());
            });
            let _: () = msg_send![device, requestAccessForMediaType: AVMediaTypeVideo, completionHandler: &*callback];
            while !stop.load(Ordering::Acquire) {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(answer) => return answer,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    Err(_) => {}
                }
            }
            false
        }
    });
    ensure!(
        granted || stop.load(Ordering::Acquire),
        "Enable Vigil in System Settings → Privacy & Security → Camera, then start again."
    );
    Ok(())
}
