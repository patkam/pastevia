use super::{POLL_EVERY, QUIET, debounce, is_concealed, poll_changes};
use crate::clipboard::{Clipboard, ClipboardError, SystemClipboard};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSPasteboard;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

const START_FAILED: ClipboardError = ClipboardError::Unavailable("watcher start failed");

pub struct MacWatcher {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl MacWatcher {
    pub fn start(on_change: impl FnMut(String) + Send + 'static) -> Result<Self, ClipboardError> {
        let stop = Arc::new(AtomicBool::new(false));
        let (signal_tx, signal_rx) = mpsc::channel();
        let flag = Arc::clone(&stop);
        let baseline = change_count();
        let poller = thread::Builder::new()
            .spawn(move || poll_changes(baseline, change_count, POLL_EVERY, &flag, signal_tx))
            .map_err(|_| START_FAILED)?;
        let debouncer = thread::Builder::new()
            .spawn(move || debounce(signal_rx, QUIET, read_unless_concealed, on_change));
        let Ok(debouncer) = debouncer else {
            stop.store(true, Ordering::Relaxed);
            let _ = poller.join();
            return Err(START_FAILED);
        };
        Ok(Self {
            stop,
            threads: vec![poller, debouncer],
        })
    }

    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for MacWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let me = thread::current().id();
        for t in self.threads.drain(..) {
            if t.thread().id() != me {
                let _ = t.join();
            }
        }
    }
}

fn change_count() -> isize {
    autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount())
}

fn marked_concealed(pasteboard: &NSPasteboard) -> bool {
    pasteboard.types().is_some_and(|types| {
        let names: Vec<String> = types.iter().map(|t| t.to_string()).collect();
        is_concealed(names.iter().map(String::as_str))
    })
}

fn read_unless_concealed() -> Result<Option<String>, ClipboardError> {
    autoreleasepool(|_| read_now())
}

fn read_now() -> Result<Option<String>, ClipboardError> {
    let pasteboard = NSPasteboard::generalPasteboard();
    let count = pasteboard.changeCount();
    if marked_concealed(&pasteboard) {
        return Ok(None);
    }
    let text = SystemClipboard::new()?.read_text()?;
    if pasteboard.changeCount() != count {
        return Ok(None);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_app_kit::NSPasteboardTypeString;
    use objc2_foundation::NSString;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    fn with_saved_clipboard(f: impl FnOnce()) {
        let saved = SystemClipboard::new().unwrap().read_text().ok();
        f();
        if let Some(prev) = saved {
            let _ = SystemClipboard::new().unwrap().write_text(&prev);
        }
    }

    fn watch() -> (MacWatcher, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let w = MacWatcher::start(move |t| {
            let _ = tx.send(t);
        })
        .unwrap();
        (w, rx)
    }

    #[test]
    #[ignore = "uses the real macOS pasteboard"]
    fn reports_a_copy() {
        with_saved_clipboard(|| {
            let (w, rx) = watch();
            SystemClipboard::new()
                .unwrap()
                .write_text("pv16-watch")
                .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)).as_deref(),
                Ok("pv16-watch")
            );
            w.stop();
        });
    }

    #[test]
    #[ignore = "uses the real macOS pasteboard"]
    fn skips_concealed() {
        with_saved_clipboard(|| {
            let (w, rx) = watch();
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.clearContents();
            let text_type = unsafe { NSPasteboardTypeString };
            assert!(pasteboard.setString_forType(&NSString::from_str("pv16-secret"), text_type));
            assert!(pasteboard.setString_forType(
                &NSString::from_str(""),
                &NSString::from_str("org.nspasteboard.ConcealedType")
            ));
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(1)),
                Err(RecvTimeoutError::Timeout)
            );
            w.stop();
        });
    }

    #[test]
    #[ignore = "uses the real macOS pasteboard"]
    fn stop_returns() {
        let (w, _rx) = watch();
        let t = Instant::now();
        w.stop();
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
