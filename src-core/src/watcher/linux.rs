use super::{
    NOT_SUPPORTED, Probe, QUIET, Session, debounce, detect, has_secret_hint, looks_like_xwayland,
};
use crate::clipboard::{Clipboard, ClipboardError, SystemClipboard};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const START_FAILED: ClipboardError = ClipboardError::Unavailable("watcher start failed");
const LISTEN_EVERY: Duration = Duration::from_millis(100);

pub struct LinuxWatcher {
    stop: Arc<AtomicBool>,
    listener: Option<JoinHandle<()>>,
    _debouncer: JoinHandle<()>,
}

fn set(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.is_empty())
}

impl LinuxWatcher {
    pub fn start(on_change: impl FnMut(String) + Send + 'static) -> Result<Self, ClipboardError> {
        let (wayland, display) = (set("WAYLAND_DISPLAY"), set("DISPLAY"));
        let stop = Arc::new(AtomicBool::new(false));
        let (signal_tx, signal_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let flag = Arc::clone(&stop);
        let listener = thread::spawn(move || {
            if wayland {
                wl::listen(display, signal_tx, ready_tx, &flag);
            } else if display {
                x11::listen(signal_tx, ready_tx, &flag);
            } else {
                let _ = ready_tx.send(Err(NOT_SUPPORTED));
            }
        });
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = listener.join();
                return Err(e);
            }
            Err(_) => {
                let _ = listener.join();
                return Err(START_FAILED);
            }
        }
        let read = move || read_unless_secret(wayland);
        let debouncer = thread::spawn(move || debounce(signal_rx, QUIET, read, on_change));
        Ok(Self {
            stop,
            listener: Some(listener),
            _debouncer: debouncer,
        })
    }

    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for LinuxWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

fn read_unless_secret(wayland: bool) -> Result<Option<String>, ClipboardError> {
    let clear = || {
        let types = if wayland {
            wl::types()
        } else {
            x11::types().ok()
        };
        types.is_some_and(|t| !has_secret_hint(t.iter().map(String::as_str)))
    };
    if !clear() {
        return Ok(None);
    }
    let text = SystemClipboard::new()?.read_text()?;
    if !clear() {
        return Ok(None);
    }
    Ok(Some(text))
}

mod x11 {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt as _, CreateWindowAux, Window, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

    fn atom(conn: &RustConnection, name: &[u8]) -> Option<u32> {
        Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
    }

    fn has_extension(conn: &RustConnection, name: &[u8]) -> bool {
        conn.query_extension(name)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.present)
    }

    fn hidden_window(conn: &RustConnection, screen: usize) -> Option<Window> {
        let root = conn.setup().roots.get(screen)?.root;
        let win = conn.generate_id().ok()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            win,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .ok()?;
        Some(win)
    }

    fn output_names(conn: &RustConnection, screen: usize) -> Vec<String> {
        let names = || -> Option<Vec<String>> {
            let root = conn.setup().roots.get(screen)?.root;
            let res = conn
                .randr_get_screen_resources_current(root)
                .ok()?
                .reply()
                .ok()?;
            Some(
                res.outputs
                    .iter()
                    .filter_map(|o| {
                        conn.randr_get_output_info(*o, res.config_timestamp)
                            .ok()?
                            .reply()
                            .ok()
                    })
                    .map(|i| String::from_utf8_lossy(&i.name).into_owned())
                    .collect(),
            )
        };
        names().unwrap_or_default()
    }

    pub fn listen(
        signal: Sender<()>,
        ready: Sender<Result<(), ClipboardError>>,
        stop: &AtomicBool,
    ) {
        let Ok((conn, screen)) = x11rb::connect(None) else {
            let _ = ready.send(Err(START_FAILED));
            return;
        };
        let probe = Probe {
            wayland_display: false,
            display: true,
            data_control: false,
            xfixes: has_extension(&conn, b"XFIXES"),
            xwayland: looks_like_xwayland(
                has_extension(&conn, b"XWAYLAND"),
                output_names(&conn, screen).iter().map(String::as_str),
            ),
        };
        if detect(&probe) != Session::X11 {
            let _ = ready.send(Err(NOT_SUPPORTED));
            return;
        }
        let subscribed = (|| {
            conn.xfixes_query_version(5, 0).ok()?.reply().ok()?;
            let win = hidden_window(&conn, screen)?;
            let clipboard = atom(&conn, b"CLIPBOARD")?;
            conn.xfixes_select_selection_input(
                win,
                clipboard,
                SelectionEventMask::SET_SELECTION_OWNER,
            )
            .ok()?;
            conn.flush().ok()
        })();
        if subscribed.is_none() {
            let _ = ready.send(Err(START_FAILED));
            return;
        }
        let _ = ready.send(Ok(()));
        while !stop.load(Ordering::Relaxed) {
            loop {
                match conn.poll_for_event() {
                    Ok(Some(Event::XfixesSelectionNotify(_))) => {
                        if signal.send(()).is_err() {
                            return;
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(_) => return,
                }
            }
            thread::sleep(LISTEN_EVERY);
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum TypesError {
        Connect,
        Window,
        Atom,
        Request,
        Timeout { owner: u32 },
        Property,
        Format,
    }

    pub fn types() -> Result<Vec<String>, TypesError> {
        let (conn, screen) = x11rb::connect(None).map_err(|_| TypesError::Connect)?;
        let win = hidden_window(&conn, screen).ok_or(TypesError::Window)?;
        let clipboard = atom(&conn, b"CLIPBOARD").ok_or(TypesError::Atom)?;
        let targets = atom(&conn, b"TARGETS").ok_or(TypesError::Atom)?;
        let prop = atom(&conn, b"PASTEVIA_TARGETS").ok_or(TypesError::Atom)?;
        conn.convert_selection(win, clipboard, targets, prop, CURRENT_TIME)
            .map_err(|_| TypesError::Request)?;
        conn.flush().map_err(|_| TypesError::Request)?;
        let deadline = Instant::now() + Duration::from_secs(1);
        let property = loop {
            match conn.poll_for_event().map_err(|_| TypesError::Request)? {
                Some(Event::SelectionNotify(e)) if e.requestor == win => break e.property,
                Some(_) => {}
                None if Instant::now() > deadline => {
                    let owner = conn
                        .get_selection_owner(clipboard)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map_or(NONE, |r| r.owner);
                    return Err(TypesError::Timeout { owner });
                }
                None => thread::sleep(Duration::from_millis(5)),
            }
        };
        if property == NONE {
            return Ok(Vec::new());
        }
        let reply = conn
            .get_property(true, win, prop, AtomEnum::ATOM, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .ok_or(TypesError::Property)?;
        let names = reply
            .value32()
            .ok_or(TypesError::Format)?
            .filter_map(|a| conn.get_atom_name(a).ok()?.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).into_owned())
            .collect();
        Ok(names)
    }
}

mod wl {
    use super::*;
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::WlRegistry;
    use wayland_client::protocol::wl_seat::WlSeat;
    use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};
    use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
        self, ExtDataControlDeviceV1,
    };
    use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
    use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::ExtDataControlOfferV1;
    use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::{
        self, ZwlrDataControlDeviceV1,
    };
    use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1;
    use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1;
    use wl_clipboard_rs::paste::{ClipboardType, Seat, get_mime_types};

    pub struct State {
        signal: Option<Sender<()>>,
        closed: bool,
    }

    impl State {
        fn selected(&mut self) {
            if let Some(tx) = &self.signal
                && tx.send(()).is_err()
            {
                self.closed = true;
            }
        }
    }

    macro_rules! ignore_events {
        ($($t:ty => $u:ty),*) => {$(
            impl Dispatch<$t, $u> for State {
                fn event(
                    _: &mut Self,
                    _: &$t,
                    _: <$t as wayland_client::Proxy>::Event,
                    _: &$u,
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )*};
    }

    ignore_events!(
        WlRegistry => GlobalListContents,
        WlSeat => (),
        ZwlrDataControlManagerV1 => (),
        ExtDataControlManagerV1 => (),
        ZwlrDataControlOfferV1 => (),
        ExtDataControlOfferV1 => ()
    );

    impl Dispatch<ZwlrDataControlDeviceV1, ()> for State {
        fn event(
            state: &mut Self,
            _: &ZwlrDataControlDeviceV1,
            event: zwlr_data_control_device_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwlr_data_control_device_v1::Event::Selection { id: Some(offer) } => {
                    state.selected();
                    offer.destroy();
                }
                zwlr_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                    offer.destroy()
                }
                zwlr_data_control_device_v1::Event::Finished => state.closed = true,
                _ => {}
            }
        }

        event_created_child!(State, ZwlrDataControlDeviceV1, [
            zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
        ]);
    }

    impl Dispatch<ExtDataControlDeviceV1, ()> for State {
        fn event(
            state: &mut Self,
            _: &ExtDataControlDeviceV1,
            event: ext_data_control_device_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                ext_data_control_device_v1::Event::Selection { id: Some(offer) } => {
                    state.selected();
                    offer.destroy();
                }
                ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                    offer.destroy()
                }
                ext_data_control_device_v1::Event::Finished => state.closed = true,
                _ => {}
            }
        }

        event_created_child!(State, ExtDataControlDeviceV1, [
            ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
        ]);
    }

    pub fn listen(
        display: bool,
        signal: Sender<()>,
        ready: Sender<Result<(), ClipboardError>>,
        stop: &AtomicBool,
    ) {
        let Ok(conn) = Connection::connect_to_env() else {
            let _ = ready.send(Err(START_FAILED));
            return;
        };
        let Ok((globals, mut queue)) = registry_queue_init::<State>(&conn) else {
            let _ = ready.send(Err(START_FAILED));
            return;
        };
        let qh = queue.handle();
        let ext = globals
            .bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ())
            .ok();
        let wlr = match ext {
            Some(_) => None,
            None => globals
                .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ())
                .ok(),
        };
        let probe = Probe {
            wayland_display: true,
            display,
            data_control: ext.is_some() || wlr.is_some(),
            xfixes: false,
            xwayland: false,
        };
        if detect(&probe) != Session::Wayland {
            let _ = ready.send(Err(NOT_SUPPORTED));
            return;
        }
        let Ok(seat) = globals.bind::<WlSeat, _, _>(&qh, 1..=1, ()) else {
            let _ = ready.send(Err(START_FAILED));
            return;
        };
        let _ext_device = ext.as_ref().map(|m| m.get_data_device(&seat, &qh, ()));
        let _wlr_device = wlr.as_ref().map(|m| m.get_data_device(&seat, &qh, ()));
        let mut state = State {
            signal: None,
            closed: false,
        };
        if queue.roundtrip(&mut state).is_err() {
            let _ = ready.send(Err(START_FAILED));
            return;
        }
        state.signal = Some(signal);
        let _ = ready.send(Ok(()));
        while !stop.load(Ordering::Relaxed) && !state.closed {
            if queue.roundtrip(&mut state).is_err() {
                return;
            }
            thread::sleep(LISTEN_EVERY);
        }
    }

    pub fn types() -> Option<Vec<String>> {
        get_mime_types(ClipboardType::Regular, Seat::Unspecified)
            .ok()
            .map(|t| t.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{Clipboard, SystemClipboard};
    use crate::watcher::NOT_SUPPORTED;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;

    fn with_saved_clipboard(f: impl FnOnce()) {
        let saved = SystemClipboard::new().unwrap().read_text().ok();
        f();
        if let Some(prev) = saved {
            let _ = SystemClipboard::new().unwrap().write_text(&prev);
        }
    }

    fn watch() -> (LinuxWatcher, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let w = LinuxWatcher::start(move |t| {
            let _ = tx.send(t);
        })
        .unwrap();
        (w, rx)
    }

    fn on_wayland() -> bool {
        std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty())
    }

    #[test]
    #[ignore = "uses the real X11 or Wayland clipboard"]
    fn reports_a_copy() {
        with_saved_clipboard(|| {
            let (w, rx) = watch();
            let mut cb = SystemClipboard::new().unwrap();
            cb.write_text("pv17-copy ไทย").unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)).as_deref(),
                Ok("pv17-copy ไทย")
            );
            w.stop();
        });
    }

    #[test]
    #[ignore = "uses the real Wayland clipboard"]
    fn skips_secret_hint() {
        if !on_wayland() {
            return;
        }
        use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};
        with_saved_clipboard(|| {
            let (w, rx) = watch();
            Options::new()
                .copy_multi(vec![
                    MimeSource {
                        source: Source::Bytes(b"pv17-secret".to_vec().into()),
                        mime_type: MimeType::Specific("text/plain;charset=utf-8".into()),
                    },
                    MimeSource {
                        source: Source::Bytes(b"secret".to_vec().into()),
                        mime_type: MimeType::Specific(crate::watcher::SECRET_HINT.into()),
                    },
                ])
                .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(1)),
                Err(RecvTimeoutError::Timeout)
            );
            w.stop();
        });
    }

    fn offer_x11_targets(names: &'static [&'static str]) -> (JoinHandle<Vec<u32>>, Sender<()>) {
        use x11rb::connection::Connection;
        use x11rb::protocol::Event;
        use x11rb::protocol::xproto::{
            AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
            SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, WindowClass,
        };
        use x11rb::wrapper::ConnectionExt as _;
        let (ready_tx, ready_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let owner = thread::spawn(move || {
            let (conn, screen) = x11rb::connect(None).unwrap();
            let root = conn.setup().roots[screen].root;
            let win = conn.generate_id().unwrap();
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                win,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .unwrap();
            let atom = |n: &str| {
                conn.intern_atom(false, n.as_bytes())
                    .unwrap()
                    .reply()
                    .unwrap()
                    .atom
            };
            let clipboard = atom("CLIPBOARD");
            let targets = atom("TARGETS");
            let offered: Vec<u32> = names.iter().map(|n| atom(n)).collect();
            conn.set_selection_owner(win, clipboard, x11rb::CURRENT_TIME)
                .unwrap();
            let owner = conn
                .get_selection_owner(clipboard)
                .unwrap()
                .reply()
                .unwrap();
            assert_eq!(owner.owner, win);
            ready_tx.send(()).unwrap();
            let mut served = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && done_rx.try_recv().is_err() {
                match conn.poll_for_event().unwrap() {
                    Some(Event::SelectionRequest(e)) if e.target == targets => {
                        conn.change_property32(
                            PropMode::REPLACE,
                            e.requestor,
                            e.property,
                            AtomEnum::ATOM,
                            &offered,
                        )
                        .unwrap();
                        let reply = SelectionNotifyEvent {
                            response_type: SELECTION_NOTIFY_EVENT,
                            sequence: 0,
                            time: e.time,
                            requestor: e.requestor,
                            selection: e.selection,
                            target: e.target,
                            property: e.property,
                        };
                        conn.send_event(false, e.requestor, EventMask::NO_EVENT, reply)
                            .unwrap();
                        conn.flush().unwrap();
                        served.push(e.requestor);
                    }
                    Some(_) => {}
                    None => thread::sleep(Duration::from_millis(5)),
                }
            }
            served
        });
        ready_rx.recv().unwrap();
        (owner, done_tx)
    }

    #[test]
    #[ignore = "uses the real X11 clipboard"]
    fn x11_types_lists_offered_targets() {
        if on_wayland() || !set("DISPLAY") {
            return;
        }
        let (owner, done) = offer_x11_targets(&["UTF8_STRING", crate::watcher::SECRET_HINT]);
        let types = x11::types();
        let _ = done.send(());
        let served = owner.join().unwrap();
        let types = types
            .unwrap_or_else(|e| panic!("x11::types failed: {e:?}; requests served: {served:?}"));
        assert!(types.iter().any(|t| t == "UTF8_STRING"));
        assert!(has_secret_hint(types.iter().map(String::as_str)));
    }

    #[test]
    fn stop_does_not_wait_for_a_stuck_read() {
        let w = LinuxWatcher {
            stop: Arc::new(AtomicBool::new(false)),
            listener: Some(thread::spawn(|| {})),
            _debouncer: thread::spawn(|| thread::sleep(Duration::from_secs(3))),
        };
        let started = Instant::now();
        w.stop();
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    #[ignore = "run only in a session without clipboard change events"]
    fn start_says_not_supported() {
        assert_eq!(LinuxWatcher::start(|_| {}).err(), Some(NOT_SUPPORTED));
    }
}
