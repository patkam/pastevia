use crate::clipboard::ClipboardError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win32;
#[cfg(target_os = "linux")]
pub use linux::LinuxWatcher as PlatformWatcher;
#[cfg(target_os = "macos")]
pub use mac::MacWatcher as PlatformWatcher;
#[cfg(windows)]
pub use win32::WindowsWatcher as PlatformWatcher;

pub const QUIET: Duration = Duration::from_millis(150);

pub fn debounce(
    rx: Receiver<()>,
    quiet: Duration,
    mut read: impl FnMut() -> Result<Option<String>, ClipboardError>,
    mut on_change: impl FnMut(String),
) {
    while rx.recv().is_ok() {
        loop {
            match rx.recv_timeout(quiet) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if let Ok(Some(text)) = read() {
            on_change(text);
        }
    }
}

pub const POLL_EVERY: Duration = Duration::from_millis(250);

const CONCEALED_TYPES: [&str; 2] = [
    "org.nspasteboard.ConcealedType",
    "org.nspasteboard.TransientType",
];

pub fn poll_changes(
    mut last: isize,
    mut count: impl FnMut() -> isize,
    every: Duration,
    stop: &AtomicBool,
    signal: Sender<()>,
) {
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(every);
        let now = count();
        if now != last {
            last = now;
            if signal.send(()).is_err() {
                return;
            }
        }
    }
}

pub fn is_concealed<'a>(types: impl IntoIterator<Item = &'a str>) -> bool {
    types.into_iter().any(|t| CONCEALED_TYPES.contains(&t))
}

pub struct Probe {
    pub wayland_display: bool,
    pub display: bool,
    pub data_control: bool,
    pub xfixes: bool,
    pub xwayland: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    X11,
    Wayland,
    NotSupported,
}

pub fn detect(p: &Probe) -> Session {
    if p.wayland_display {
        if p.data_control {
            Session::Wayland
        } else {
            Session::NotSupported
        }
    } else if p.display && p.xfixes && !p.xwayland {
        Session::X11
    } else {
        Session::NotSupported
    }
}

pub fn looks_like_xwayland<'a>(
    extension: bool,
    outputs: impl IntoIterator<Item = &'a str>,
) -> bool {
    extension || outputs.into_iter().any(|o| o.starts_with("XWAYLAND"))
}

pub const SECRET_HINT: &str = "x-kde-passwordManagerHint";

pub fn has_secret_hint<'a>(types: impl IntoIterator<Item = &'a str>) -> bool {
    types.into_iter().any(|t| t == SECRET_HINT)
}

pub const NOT_SUPPORTED: ClipboardError = ClipboardError::Unavailable("desktop not supported");

pub fn start_error(e: &ClipboardError) -> &'static str {
    if *e == NOT_SUPPORTED {
        "auto sync not supported"
    } else {
        "auto sync unavailable"
    }
}

pub fn is_sensitive(
    exclude_present: bool,
    can_history: Option<u32>,
    can_cloud: Option<u32>,
) -> bool {
    exclude_present || can_history == Some(0) || can_cloud == Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::ClipboardError;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    const Q: Duration = Duration::from_millis(20);

    fn run(
        signals: &[u64],
        mut reads: Vec<Result<Option<String>, ClipboardError>>,
    ) -> (Vec<String>, usize) {
        let (tx, rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        let (read_tx, read_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut count = 0;
            reads.reverse();
            debounce(
                rx,
                Q,
                || {
                    count += 1;
                    let _ = read_tx.send(());
                    reads.pop().unwrap_or(Ok(None))
                },
                |t| out_tx.send(t).unwrap(),
            );
            count
        });
        let read_done = || read_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        for (i, ms) in signals.iter().enumerate() {
            if i > 0 && *ms > 0 {
                read_done();
            }
            tx.send(()).unwrap();
        }
        if !signals.is_empty() {
            read_done();
        }
        drop(tx);
        let count = worker.join().unwrap();
        (out_rx.iter().collect(), count)
    }

    #[test]
    fn burst_gives_one_read() {
        let (out, reads) = run(&[0, 0, 0, 0, 0], vec![Ok(Some("a".into()))]);
        assert_eq!(out, ["a"]);
        assert_eq!(reads, 1);
    }

    #[test]
    fn same_text_twice_reports_twice() {
        let (out, _) = run(&[0, 60], vec![Ok(Some("a".into())), Ok(Some("a".into()))]);
        assert_eq!(out, ["a", "a"]);
    }

    #[test]
    fn none_and_errors_are_skipped() {
        let (out, reads) = run(
            &[0, 60, 60],
            vec![Ok(None), Err(ClipboardError::Empty), Ok(Some("b".into()))],
        );
        assert_eq!(out, ["b"]);
        assert_eq!(reads, 3);
    }

    #[test]
    fn disconnect_while_waiting_skips_read() {
        let (tx, rx) = mpsc::channel();
        tx.send(()).unwrap();
        drop(tx);
        let mut reads = 0;
        debounce(
            rx,
            Duration::from_secs(5),
            || {
                reads += 1;
                Ok(None)
            },
            |_| {},
        );
        assert_eq!(reads, 0);
    }

    #[test]
    fn returns_when_channel_closes() {
        let (out, reads) = run(&[], vec![]);
        assert!(out.is_empty());
        assert_eq!(reads, 0);
    }

    #[test]
    fn quiet_is_150_ms() {
        assert_eq!(QUIET, Duration::from_millis(150));
    }

    fn poll(baseline: isize, counts: Vec<isize>) -> usize {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        let mut left = counts.into_iter();
        let mut last = baseline;
        poll_changes(
            baseline,
            || match left.next() {
                Some(c) => {
                    last = c;
                    c
                }
                None => {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    last
                }
            },
            Duration::from_millis(1),
            &stop,
            tx,
        );
        rx.try_iter().count()
    }

    #[test]
    fn poll_interval_is_250_ms() {
        assert_eq!(POLL_EVERY, Duration::from_millis(250));
    }

    #[test]
    fn count_change_gives_one_signal() {
        assert_eq!(poll(1, vec![1, 2, 2, 2]), 1);
    }

    #[test]
    fn count_jump_gives_one_signal() {
        assert_eq!(poll(1, vec![5]), 1);
    }

    #[test]
    fn each_change_signals() {
        assert_eq!(poll(1, vec![2, 2, 3]), 2);
    }

    #[test]
    fn unchanged_count_gives_no_signal() {
        assert_eq!(poll(7, vec![7, 7]), 0);
    }

    #[test]
    fn change_before_the_first_poll_signals() {
        assert_eq!(poll(7, vec![8, 8]), 1);
    }

    #[test]
    fn poll_stops_when_flag_set() {
        assert_eq!(poll(0, vec![]), 0);
    }

    #[test]
    fn poll_stops_when_receiver_dropped() {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let mut n = 0;
        poll_changes(
            0,
            || {
                n += 1;
                n
            },
            Duration::from_millis(1),
            &stop,
            tx,
        );
        assert_eq!(n, 1);
    }

    #[test]
    fn concealed_rules() {
        assert!(!is_concealed(["public.utf8-plain-text"]));
        assert!(is_concealed(["org.nspasteboard.ConcealedType"]));
        assert!(is_concealed(["org.nspasteboard.TransientType"]));
        assert!(!is_concealed([]));
    }

    #[test]
    fn concealed_alongside_text_is_concealed() {
        assert!(is_concealed([
            "public.utf8-plain-text",
            "org.nspasteboard.ConcealedType"
        ]));
    }

    #[test]
    fn sensitivity_rule() {
        assert!(is_sensitive(true, None, None));
        assert!(is_sensitive(false, Some(0), None));
        assert!(is_sensitive(false, None, Some(0)));
        assert!(!is_sensitive(false, None, None));
        assert!(!is_sensitive(false, Some(1), Some(1)));
    }

    fn probe(wayland: bool, display: bool, dc: bool, xfixes: bool, xwayland: bool) -> Probe {
        Probe {
            wayland_display: wayland,
            display,
            data_control: dc,
            xfixes,
            xwayland,
        }
    }

    #[test]
    fn detect_rules() {
        assert_eq!(
            detect(&probe(true, false, true, false, false)),
            Session::Wayland
        );
        assert_eq!(
            detect(&probe(true, true, true, true, true)),
            Session::Wayland
        );
        assert_eq!(
            detect(&probe(true, true, false, true, false)),
            Session::NotSupported
        );
        assert_eq!(
            detect(&probe(false, true, false, true, false)),
            Session::X11
        );
        assert_eq!(
            detect(&probe(false, true, false, true, true)),
            Session::NotSupported
        );
        assert_eq!(
            detect(&probe(false, true, true, false, false)),
            Session::NotSupported
        );
        assert_eq!(
            detect(&probe(false, false, false, false, false)),
            Session::NotSupported
        );
    }

    #[test]
    fn secret_hint_rules() {
        assert!(!has_secret_hint(["text/plain;charset=utf-8"]));
        assert!(!has_secret_hint([]));
        assert!(has_secret_hint([
            "text/plain;charset=utf-8",
            "x-kde-passwordManagerHint"
        ]));
        assert_eq!(SECRET_HINT, "x-kde-passwordManagerHint");
    }

    #[test]
    fn start_error_messages() {
        assert_eq!(start_error(&NOT_SUPPORTED), "auto sync not supported");
        assert_eq!(
            start_error(&ClipboardError::Unavailable("watcher start failed")),
            "auto sync unavailable"
        );
        assert_eq!(
            start_error(&ClipboardError::Unavailable("not supported")),
            "auto sync unavailable"
        );
    }

    #[test]
    fn xwayland_signs() {
        assert!(looks_like_xwayland(true, []));
        assert!(looks_like_xwayland(false, ["XWAYLAND0"]));
        assert!(looks_like_xwayland(false, ["HDMI-1", "XWAYLAND1"]));
        assert!(!looks_like_xwayland(false, ["HDMI-1", "screen"]));
        assert!(!looks_like_xwayland(false, []));
    }
}
