use super::{QUIET, debounce, is_sensitive};
use crate::clipboard::{Clipboard, ClipboardError, SystemClipboard};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    RemoveClipboardFormatListener,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    MSG, PostQuitMessage, PostThreadMessageW, RegisterClassW, WM_CLIPBOARDUPDATE, WM_DESTROY,
    WM_QUIT, WNDCLASSW,
};

const START_FAILED: ClipboardError = ClipboardError::Unavailable("watcher start failed");

thread_local! {
    static SIGNAL: RefCell<Option<Sender<()>>> = const { RefCell::new(None) };
}

pub struct WindowsWatcher {
    listener_id: u32,
    threads: Vec<JoinHandle<()>>,
}

impl WindowsWatcher {
    pub fn start(on_change: impl FnMut(String) + Send + 'static) -> Result<Self, ClipboardError> {
        let (signal_tx, signal_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let listener = thread::spawn(move || listen(signal_tx, ready_tx));
        let Ok(Some(listener_id)) = ready_rx.recv() else {
            let _ = listener.join();
            return Err(START_FAILED);
        };
        let debouncer =
            thread::spawn(move || debounce(signal_rx, QUIET, read_unless_sensitive, on_change));
        Ok(Self {
            listener_id,
            threads: vec![listener, debouncer],
        })
    }

    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for WindowsWatcher {
    fn drop(&mut self) {
        if !self.threads[0].is_finished() {
            unsafe { PostThreadMessageW(self.listener_id, WM_QUIT, 0, 0) };
        }
        let me = thread::current().id();
        for t in self.threads.drain(..) {
            if t.thread().id() != me {
                let _ = t.join();
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        SIGNAL.with_borrow(|s| {
            if let Some(tx) = s {
                let _ = tx.send(());
            }
        });
        return 0;
    }
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn listen(signal: Sender<()>, ready: Sender<Option<u32>>) {
    let class = wide("PasteviaClipboardWatcher");
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            let _ = ready.send(None);
            return;
        }
        if AddClipboardFormatListener(hwnd) == 0 {
            DestroyWindow(hwnd);
            let _ = ready.send(None);
            return;
        }
        SIGNAL.set(Some(signal));
        let _ = ready.send(Some(GetCurrentThreadId()));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
        RemoveClipboardFormatListener(hwnd);
        DestroyWindow(hwnd);
    }
    SIGNAL.set(None);
}

fn read_unless_sensitive() -> Result<Option<String>, ClipboardError> {
    let seq = unsafe { GetClipboardSequenceNumber() };
    match marked_sensitive() {
        Some(false) => {}
        _ => return Ok(None),
    }
    let text = SystemClipboard::new()?.read_text()?;
    if unsafe { GetClipboardSequenceNumber() } != seq {
        return Ok(None);
    }
    Ok(Some(text))
}

fn marked_sensitive() -> Option<bool> {
    let format = |name: &str| {
        let w = wide(name);
        unsafe { RegisterClipboardFormatW(w.as_ptr()) }
    };
    let dword = |name: &str| -> Option<u32> {
        unsafe {
            let h = GetClipboardData(format(name));
            if h.is_null() || GlobalSize(h) < 4 {
                return None;
            }
            let p = GlobalLock(h) as *const u32;
            if p.is_null() {
                return None;
            }
            let v = p.read_unaligned();
            GlobalUnlock(h);
            Some(v)
        }
    };
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let exclude =
            IsClipboardFormatAvailable(format("ExcludeClipboardContentFromMonitorProcessing")) != 0;
        let result = is_sensitive(
            exclude,
            dword("CanIncludeInClipboardHistory"),
            dword("CanUploadToCloudClipboard"),
        );
        CloseClipboard();
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{Clipboard, SystemClipboard};
    use arboard::SetExtWindows;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE;

    fn with_saved_clipboard(f: impl FnOnce()) {
        let saved = SystemClipboard::new().unwrap().read_text().ok();
        f();
        if let Some(prev) = saved {
            let _ = SystemClipboard::new().unwrap().write_text(&prev);
        }
    }

    #[test]
    #[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
    fn no_cloud_write_is_marked_sensitive() {
        with_saved_clipboard(|| {
            let mut cb = SystemClipboard::new().unwrap();
            cb.write_text("pv-12 plain").unwrap();
            assert_eq!(marked_sensitive(), Some(false));
            cb.write_text_no_cloud("pv-12 synced").unwrap();
            assert_eq!(marked_sensitive(), Some(true));
            assert_eq!(cb.read_text().unwrap(), "pv-12 synced");
        });
    }

    fn start_into_channel() -> (WindowsWatcher, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let w = WindowsWatcher::start(move |t| {
            let _ = tx.send(t);
        })
        .unwrap();
        (w, rx)
    }

    fn stops_within(w: WindowsWatcher, limit: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            w.stop();
            let _ = tx.send(());
        });
        rx.recv_timeout(limit).is_ok()
    }

    #[test]
    #[ignore = "uses the real system clipboard; run with cargo test -- --ignored"]
    fn stop_returns_after_window_closed_externally() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, SendMessageW};
        let (w, _rx) = start_into_channel();
        let class = wide("PasteviaClipboardWatcher");
        let hwnd = unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), class.as_ptr(), null()) };
        assert!(!hwnd.is_null());
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        assert!(stops_within(w, Duration::from_secs(2)));
    }

    #[test]
    #[ignore = "uses the real system clipboard; run with cargo test -- --ignored"]
    fn stop_from_callback_returns() {
        use std::sync::{Arc, Mutex};
        let slot: Arc<Mutex<Option<WindowsWatcher>>> = Arc::default();
        let (done_tx, done_rx) = mpsc::channel();
        let inner = Arc::clone(&slot);
        let w = WindowsWatcher::start(move |_| {
            let taken = inner.lock().unwrap().take();
            if let Some(w) = taken {
                w.stop();
                let _ = done_tx.send(());
            }
        })
        .unwrap();
        *slot.lock().unwrap() = Some(w);
        with_saved_clipboard(|| {
            SystemClipboard::new()
                .unwrap()
                .write_text("pv-04 stop")
                .unwrap();
            assert!(done_rx.recv_timeout(Duration::from_secs(2)).is_ok());
        });
    }

    #[test]
    #[ignore = "uses the real system clipboard; run with cargo test -- --ignored"]
    fn reports_a_copy() {
        with_saved_clipboard(|| {
            let (w, rx) = start_into_channel();
            SystemClipboard::new()
                .unwrap()
                .write_text("pv-04 ทดสอบ")
                .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)).as_deref(),
                Ok("pv-04 ทดสอบ")
            );
            w.stop();
        });
    }

    #[test]
    #[ignore = "uses the real system clipboard; run with cargo test -- --ignored"]
    fn skips_excluded_content() {
        with_saved_clipboard(|| {
            let (w, rx) = start_into_channel();
            arboard::Clipboard::new()
                .unwrap()
                .set()
                .exclude_from_monitoring()
                .text("pv-04 secret")
                .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(500)),
                Err(RecvTimeoutError::Timeout)
            );
            w.stop();
        });
    }

    fn cpu_time_100ns() -> u64 {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut c, mut e, mut k, mut u) = (zero, zero, zero, zero);
        let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
        assert_ne!(ok, 0);
        let v = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        v(k) + v(u)
    }

    #[test]
    #[ignore = "uses the real system clipboard; run with cargo test -- --ignored"]
    fn idle_uses_no_cpu() {
        let (w, _rx) = start_into_channel();
        let before = cpu_time_100ns();
        std::thread::sleep(Duration::from_secs(2));
        let used_ms = (cpu_time_100ns() - before) / 10_000;
        w.stop();
        assert!(used_ms < 20, "idle watcher used {used_ms} ms CPU in 2 s");
    }
}
