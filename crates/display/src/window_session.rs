//! Asks the desktop to restore the window as it was, including its position. On Wayland only the
//! desktop itself can do this, programs do not know where their windows are. GNOME supports it since
//! version 50.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;

use protocol::xdg_session_manager_v1::{self, Reason, XdgSessionManagerV1};
use protocol::xdg_session_v1::{self, XdgSessionV1};
use protocol::xdg_toplevel_session_v1::{self, XdgToplevelSessionV1};

/// Written by the scanner from the description of the protocol, `wayland-protocols` lacks this one.
#[allow(clippy::all, dead_code, missing_docs, non_camel_case_types, non_upper_case_globals, unused)]
mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;
    use wayland_protocols::xdg::shell::client::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::xdg::shell::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xdg-session-management-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/xdg-session-management-v1.xml");
}

/// Name of the window within the session.
const WINDOW: &str = "main";

#[derive(Default)]
struct State {
    /// Known from last time, or new.
    id: Option<String>,
    restored: bool,
}

/// The desktop keeps the state of the window as long as this exists.
struct Active {
    queue: EventQueue<State>,
    state: State,
    _session: (XdgSessionV1, XdgToplevelSessionV1),
}

static KNOWN: Mutex<Option<String>> = Mutex::new(None);
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

/// Result of [`begin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Has to be passed to [`remember`] next time.
    pub id: String,
    /// The desktop has put the window where it was.
    pub restored: bool,
}

/// Session of the last run. Call before the window is created.
pub fn remember(id: Option<String>) {
    *KNOWN.lock().unwrap() = id;
}

/// Has to be called for the new window before its first commit. Does nothing if the desktop does not
/// support it.
pub fn begin(display: NonNull<c_void>, toplevel: NonNull<c_void>) {
    let mut active = ACTIVE.lock().unwrap();
    // There is only one main window.
    if active.is_none() {
        *active = start(display, toplevel);
    }
}

fn start(display: NonNull<c_void>, toplevel: NonNull<c_void>) -> Option<Active> {
    // SAFETY: the window library passes its open connection, which stays open until the end of the
    // program.
    let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    // SAFETY: belongs to this connection and exists while the function runs.
    let toplevel = unsafe { ObjectId::from_ptr(XdgToplevel::interface(), toplevel.as_ptr().cast()) }.ok()?;
    let toplevel = XdgToplevel::from_id(&connection, toplevel).ok()?;

    let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
    let handle = queue.handle();
    let manager: XdgSessionManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let mut state = State { id: KNOWN.lock().unwrap().clone(), restored: false };
    let session = manager.get_session(Reason::Launch, state.id.clone(), &handle, ());
    let window = session.restore_toplevel(&toplevel, WINDOW.to_owned(), &handle, ());
    // Now the desktop tells the name of a new session.
    queue.roundtrip(&mut state).ok()?;
    manager.destroy();
    Some(Active { queue, state, _session: (session, window) })
}

/// `None` if the desktop does not support it. Known once the window exists.
pub fn outcome() -> Option<Outcome> {
    let mut active = ACTIVE.lock().unwrap();
    let Active { queue, state, .. } = active.as_mut()?;
    let _ = queue.dispatch_pending(state);
    Some(Outcome { id: state.id.clone()?, restored: state.restored })
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgSessionManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &XdgSessionManagerV1,
        _: xdg_session_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &XdgSessionV1,
        event: xdg_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_session_v1::Event::Created { session_id } = event {
            state.id = Some(session_id);
        }
    }
}

impl Dispatch<XdgToplevelSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &XdgToplevelSessionV1,
        _: xdg_toplevel_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // There is only one event.
        state.restored = true;
    }
}
