//! egui-winit consumes Cmd-V even when its text clipboard is empty. Observe the
//! app-local key without consuming it, then read image bytes on our worker.
use crossbeam_channel::Receiver;
use eframe::egui;

pub(super) struct Paste {
    events: Receiver<()>,
    #[cfg(target_os = "macos")]
    monitor: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
}

impl Paste {
    pub fn new(ctx: egui::Context) -> Self {
        let (sender, events) = crossbeam_channel::unbounded();
        #[cfg(target_os = "macos")]
        {
            use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};
            assert!(objc2::MainThreadMarker::new().is_some());
            let block = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
                // AppKit supplies a valid event for the duration of this local callback.
                let e = unsafe { event.as_ref() };
                if e.keyCode() == 9
                    && e.modifierFlags().contains(NSEventModifierFlags::Command)
                    && !e.isARepeat()
                {
                    let _ = sender.send(());
                    ctx.request_repaint();
                }
                event.as_ptr()
            });
            // Return the unmodified event; AppKit copies and owns the callback.
            let monitor = unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
            };
            Self { events, monitor }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (sender, ctx);
            Self { events }
        }
    }
    pub fn take(&self) -> bool {
        self.events.try_iter().count() > 0
    }
}

#[cfg(target_os = "macos")]
impl Drop for Paste {
    fn drop(&mut self) {
        if let Some(monitor) = &self.monitor {
            // This token came from addLocalMonitor and is removed once on its owner thread.
            unsafe {
                objc2_app_kit::NSEvent::removeMonitor(monitor);
            }
        }
    }
}
