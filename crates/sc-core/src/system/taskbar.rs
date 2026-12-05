//! The operations' progress on the window's taskbar button: Windows' taskbar; the Unity launcher API, read by
//! KDE Plasma, Ubuntu's dock, Dash to Dock and Plank; Cinnamon's window list by XApp's window property; macOS's Dock.

/// What the button shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Off,
    /// Running, its size still being counted.
    Counting,
    /// Done this far, 0 to 1.
    Running(f32),
    /// Waiting for an answer, done this far.
    Asking(f32),
}

impl State {
    fn part(self) -> f32 {
        match self {
            State::Running(part) | State::Asking(part) => part.clamp(0., 1.),
            _ => 0.,
        }
    }
}

/// Shows `state` on `window`'s button: its HWND on Windows, its X11 id on Linux (0 on Wayland).
#[cfg(windows)]
pub fn show(window: u64, state: State) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList};

    thread_local! {
        // On the window's thread, which GPUI made an OLE apartment.
        static LIST: Option<ITaskbarList3> = unsafe {
            CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok().filter(|list| list.HrInit().is_ok())
        };
    }
    let hwnd = HWND(window as _);
    LIST.with(|list| {
        let Some(list) = list else { return };
        let flag = match state {
            State::Off => TBPF_NOPROGRESS,
            State::Counting => TBPF_INDETERMINATE,
            State::Running(_) => TBPF_NORMAL,
            State::Asking(_) => TBPF_PAUSED,
        };
        unsafe {
            if matches!(state, State::Running(_) | State::Asking(_)) {
                let _ = list.SetProgressValue(hwnd, (state.part() * 1000.) as u64, 1000);
            }
            let _ = list.SetProgressState(hwnd, flag);
        }
    });
}

/// Shows `state` on `window`'s button: its HWND on Windows, its X11 id on Linux (0 on Wayland).
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn show(window: u64, state: State) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};

    static SEND: OnceLock<Sender<(u32, State)>> = OnceLock::new();
    let send = SEND.get_or_init(|| {
        let (send, take) = channel::<(u32, State)>();
        // Off the window's thread; the bus connection lives as long as the app, as the launcher clears what a gone sender set.
        std::thread::spawn(move || {
            let bus = zbus::blocking::Connection::session().ok();
            let mut x11 = None;
            for (window, state) in take {
                if let Some(bus) = &bus {
                    launcher(bus, state);
                }
                if window != 0 {
                    let x11 = x11.get_or_insert_with(|| x11rb::connect(None).ok().map(|(conn, _)| conn));
                    if let Some(x11) = x11 {
                        xapp(x11, window, state);
                    }
                }
            }
        });
        send
    });
    let _ = send.send((window as u32, state));
}

/// Shows `state` as a bar over the app's Dock icon; called on the main thread.
#[cfg(target_os = "macos")]
pub fn show(_window: u64, state: State) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSImageView, NSProgressIndicator, NSProgressIndicatorStyle};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let tile = app.dockTile();
    let icon = app.applicationIconImage();
    match (state, icon) {
        (State::Off, _) | (_, None) => tile.setContentView(None),
        (_, Some(icon)) => {
            let size = tile.size();
            let view = NSImageView::imageViewWithImage(&icon, mtm);
            view.setFrame(NSRect::new(NSPoint::new(0., 0.), size));
            let frame = NSRect::new(NSPoint::new(size.width * 0.1, size.height * 0.08), NSSize::new(size.width * 0.8, size.height * 0.14));
            let bar = NSProgressIndicator::initWithFrame(mtm.alloc(), frame);
            bar.setStyle(NSProgressIndicatorStyle::Bar);
            bar.setIndeterminate(state == State::Counting);
            bar.setMinValue(0.);
            bar.setMaxValue(1.);
            bar.setDoubleValue(f64::from(state.part()));
            view.addSubview(&bar);
            tile.setContentView(Some(&view));
        }
    }
    tile.display();
}

/// Nothing to show it on.
#[cfg(not(any(windows, target_os = "linux", target_os = "freebsd", target_os = "macos")))]
pub fn show(_window: u64, _state: State) {}

/// The Unity launcher API's Update signal, for the app's desktop file.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn launcher(bus: &zbus::blocking::Connection, state: State) {
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    let props: HashMap<&str, Value> = HashMap::from([
        ("progress", Value::from(f64::from(state.part()))),
        ("progress-visible", Value::from(state != State::Off)),
        ("urgent", Value::from(matches!(state, State::Asking(_)))),
    ]);
    let _ = bus.emit_signal(
        None::<&str>,
        "/com/canonical/unity/launcherentry/sparkcommander",
        "com.canonical.Unity.LauncherEntry",
        "Update",
        &("application://sparkcommander.desktop", props),
    );
}

/// XApp's progress (0 to 100) or pulse property on the window, which Cinnamon's window list draws.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn xapp(x11: &x11rb::rust_connection::RustConnection, window: u32, state: State) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    use x11rb::wrapper::ConnectionExt as _;

    let atom = |name: &[u8]| x11.intern_atom(false, name).ok()?.reply().ok().map(|reply| reply.atom);
    let (Some(progress), Some(pulse)) = (atom(b"_NET_WM_XAPP_PROGRESS"), atom(b"_NET_WM_XAPP_PROGRESS_PULSE")) else {
        return;
    };
    let set = |property, value: Option<u32>| match value {
        Some(value) => x11.change_property32(x11rb::protocol::xproto::PropMode::REPLACE, window, property, AtomEnum::CARDINAL, &[value]).map(drop),
        None => x11.delete_property(window, property).map(drop),
    };
    let (shown, pulsing) = match state {
        State::Off => (None, None),
        State::Counting => (None, Some(1)),
        State::Running(_) | State::Asking(_) => (Some((state.part() * 100.).round() as u32), None),
    };
    let _ = set(progress, shown);
    let _ = set(pulse, pulsing);
    let _ = x11.flush();
}
