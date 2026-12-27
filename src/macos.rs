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

use eframe::egui::Context;
use objc2::{
    declare::ClassBuilder,
    runtime::{AnyClass, Sel},
    sel,
};
use std::{ffi::CString, sync::OnceLock};
static MENU: OnceLock<(
    Context,
    crossbeam_channel::Sender<isize>,
    crossbeam_channel::Receiver<isize>,
)> = OnceLock::new();
extern "C" fn select(_: &AnyClass, _: Sel, item: *mut AnyObject) {
    // AppKit only invokes this action with our own NSMenuItem.
    let tag: isize = unsafe { msg_send![item, tag] };
    if let Some((ctx, tx, _)) = MENU.get() {
        let _ = tx.try_send(tag);
        ctx.request_repaint();
    }
}
type Obj = *mut AnyObject;
fn string(s: &str) -> Obj {
    let c = CString::new(s).unwrap();
    unsafe { msg_send![class!(NSString),stringWithUTF8String:c.as_ptr()] }
}
pub fn commands(ctx: &Context) -> crossbeam_channel::TryIter<'static, isize> {
    let (_,_,rx)=MENU.get_or_init(||{
        let (tx,rx)=crossbeam_channel::bounded(16);
        // Called on the AppKit main thread from the first eframe update.
        // The registered class is an immortal action target. AppKit retains
        // the status item and menu tree for the application's lifetime.
        unsafe{
            let mut builder=ClassBuilder::new("VigilMenuActions",class!(NSObject)).unwrap();
            builder.add_class_method(sel!(vigilAction:),select as extern "C" fn(&'static AnyClass,Sel,Obj));
            let target=builder.register();
            let bar:Obj=msg_send![class!(NSStatusBar),systemStatusBar];
            let status:Obj=msg_send![bar,statusItemWithLength:-1.0f64];
            let _:Obj=msg_send![status,retain];
            let button:Obj=msg_send![status,button];
            let _:()=msg_send![button,setTitle:string("Vigil")];
            let app:Obj=msg_send![class!(NSApplication),sharedApplication];
            let mut main:Obj=msg_send![app,mainMenu];if main.is_null(){main=msg_send![class!(NSMenu),new];let _:()=msg_send![app,setMainMenu:main];let _:()=msg_send![main,release];}
            for system in [false,true]{
                let menu:Obj=msg_send![class!(NSMenu),new];
                let _:()=msg_send![menu,setTitle:string("Camera")];
                for (i,(name,key)) in [
                    ("Show Vigil",""),("Start or Stop Camera","k"),("Pause or Resume","p"),
                    ("Toggle Detection","d"),("Toggle Tracking","t"),("Save Screenshot","s"),
                    ("Start or Stop Recording","r"),("Open Captures","o"),("Performance Overlay","i"),
                    ("Settings…",","),("Toggle Fullscreen",""),("Quit Vigil","")
                ].iter().enumerate(){
                    if i==11 && !system{continue;}
                    if [1,5,8,11].contains(&i){
                        let sep:Obj=msg_send![class!(NSMenuItem),separatorItem];
                        let _:()=msg_send![menu,addItem:sep];
                    }
                    let item:Obj=msg_send![menu,addItemWithTitle:string(name) action:sel!(vigilAction:) keyEquivalent:string(if system{""}else{key})];
                    let _:()=msg_send![item,setTag:i as isize];
                    let _:()=msg_send![item,setTarget:target];
                }
                if system{let _:()=msg_send![status,setMenu:menu];}
                else if !main.is_null(){
                    let root:Obj=msg_send![class!(NSMenuItem),new];
                    let _:()=msg_send![root,setTitle:string("Camera")];
                    let _:()=msg_send![root,setSubmenu:menu];
                    let _:()=msg_send![main,addItem:root];
                    let _:()=msg_send![root,release];
                }
                if std::env::args().any(|a|a=="--check-menu"){
                    TEST_MENUS.with(|m|m.borrow_mut().push(menu));
                }
                let _:()=msg_send![menu,release];
            }
        }
        (ctx.clone(),tx,rx)
    });
    rx.try_iter()
}

thread_local! {static TEST_MENUS:std::cell::RefCell<Vec<Obj>>=const {std::cell::RefCell::new(Vec::new())};}
pub fn check_menu() -> Result<()> {
    autoreleasepool(|_| unsafe {
        let _: Obj = msg_send![class!(NSApplication), sharedApplication];
        let ctx = Context::default();
        drop(commands(&ctx));
        let menus = TEST_MENUS.with(|m| m.take());
        ensure!(menus.len() == 2, "Missing native menu");
        for menu in menus {
            for tag in [3isize, 4, 8, 9] {
                let index: isize = msg_send![menu,indexOfItemWithTag:tag];
                ensure!(index >= 0, "Missing item {tag}");
                let _: () = msg_send![menu,performActionForItemAtIndex:index];
                ensure!(commands(&ctx).next() == Some(tag), "Wrong event for {tag}");
            }
        }
        println!("AppKit dispatched eight actions across two menus");
        Ok(())
    })
}
