//! Clipboard change detection. The debounce loop and the password-manager rule
//! are portable and unit-tested; the Windows listener lives in `win32.rs`.

use crate::clipboard::ClipboardError;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::WindowsWatcher;

/// How long the clipboard must stay quiet before it is read.
pub const QUIET: Duration = Duration::from_millis(150);

/// Turns change signals into one read per burst. Blocks until `rx` disconnects;
/// a disconnect during the quiet period means "stopped", so no read follows.
/// `Ok(None)` and errors are dropped without logging, so content never leaks.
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

/// Password managers mark secrets with `ExcludeClipboardContentFromMonitorProcessing`
/// or set `CanIncludeInClipboardHistory` / `CanUploadToCloudClipboard` to 0.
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

    /// Runs `debounce` on a thread fed by `signals`, where each entry is a pause
    /// before sending one signal. Returns the callbacks and how often `read` ran.
    fn run(
        signals: &[u64],
        mut reads: Vec<Result<Option<String>, ClipboardError>>,
    ) -> (Vec<String>, usize) {
        let (tx, rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut count = 0;
            reads.reverse();
            debounce(
                rx,
                Q,
                || {
                    count += 1;
                    reads.pop().unwrap_or(Ok(None))
                },
                |t| out_tx.send(t).unwrap(),
            );
            count
        });
        for ms in signals {
            thread::sleep(Duration::from_millis(*ms));
            tx.send(()).unwrap();
        }
        // Let the last quiet period pass before closing the channel.
        thread::sleep(Q * 3);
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

    #[test]
    fn sensitivity_rule() {
        assert!(is_sensitive(true, None, None));
        assert!(is_sensitive(false, Some(0), None));
        assert!(is_sensitive(false, None, Some(0)));
        assert!(!is_sensitive(false, None, None));
        assert!(!is_sensitive(false, Some(1), Some(1)));
    }
}
