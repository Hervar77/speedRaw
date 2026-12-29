//! Asks the system for the color profile of the monitor that shows the window.
//!
//! The parts for Windows and macOS have been written against the interfaces of the libraries, but
//! not been run on these systems yet.

use raw_window_handle::HasWindowHandle;

/// Whether the system converts the window from sRGB to the monitor by itself. Converting again
/// would distort the colors.
pub fn is_managed_by_system() -> bool {
    #[cfg(target_os = "linux")]
    return linux::compositor_manages_color();
    #[cfg(not(target_os = "linux"))]
    false
}

/// ICC profile of the monitor. `name` is the connector as reported by the window library, it is
/// only needed on Linux. Has to be called on the main thread, except on Linux.
pub fn profile(window: Option<&dyn HasWindowHandle>, name: &str) -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        linux::profile(name)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = name;
        macos::profile(window?)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = name;
        windows::profile(window?)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, name);
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::{Event, WlRegistry};
    use wayland_client::{Connection, Dispatch, QueueHandle};
    use zbus::blocking::Proxy;
    use zbus::zvariant::OwnedObjectPath;

    const COLORD: &str = "org.freedesktop.ColorManager";

    struct Globals;

    impl Dispatch<WlRegistry, GlobalListContents> for Globals {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    /// A Wayland compositor with this protocol treats windows without a declaration as sRGB.
    pub fn compositor_manages_color() -> bool {
        // With X11 there is no such connection, or the window does not use it.
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return false;
        }
        let Ok(connection) = Connection::connect_to_env() else { return false };
        let Ok((globals, _queue)) = registry_queue_init::<Globals>(&connection) else { return false };
        globals.contents().with_list(|list| list.iter().any(|g| g.interface == "wp_color_manager_v1"))
    }

    /// The profile assigned in the system settings, from the service colord.
    pub fn profile(name: &str) -> Option<Vec<u8>> {
        let bus = zbus::blocking::Connection::system().ok()?;
        let manager = Proxy::new(&bus, COLORD, "/org/freedesktop/ColorManager", COLORD).ok()?;
        let device: OwnedObjectPath = manager.call("FindDeviceByProperty", &("XRANDR_name", name)).ok()?;
        let device = Proxy::new(&bus, COLORD, device, "org.freedesktop.ColorManager.Device").ok()?;
        // The first one is the default.
        let profile = device.get_property::<Vec<OwnedObjectPath>>("Profiles").ok()?.into_iter().next()?;
        let profile = Proxy::new(&bus, COLORD, profile, "org.freedesktop.ColorManager.Profile").ok()?;
        std::fs::read(profile.get_property::<String>("Filename").ok()?).ok()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub fn profile(window: &dyn HasWindowHandle) -> Option<Vec<u8>> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: the handle of a living window points to its view, and we are on the main thread.
        let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        Some(view.window()?.colorSpace()?.ICCProfileData()?.to_vec())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::null;

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateDCW, DeleteDC, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::ColorSystem::GetICMProfileW;

    pub fn profile(window: &dyn HasWindowHandle) -> Option<Vec<u8>> {
        let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else { return None };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut path = vec![0u16; 1024];
        let mut length = path.len() as u32;
        // SAFETY: the window is alive, and all pointers refer to local variables of matching size.
        let found = unsafe {
            let monitor = MonitorFromWindow(handle.hwnd.get() as _, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, (&raw mut info).cast()) == 0 {
                return None;
            }
            let context = CreateDCW(info.szDevice.as_ptr(), info.szDevice.as_ptr(), null(), null());
            if context.is_null() {
                return None;
            }
            let found = GetICMProfileW(context, &raw mut length, path.as_mut_ptr());
            DeleteDC(context);
            found
        };
        let end = path.iter().position(|c| *c == 0)?;
        (found != 0).then(|| std::fs::read(std::ffi::OsString::from_wide(&path[..end])).ok())?
    }
}
