//! Settings of the desktop for the window frame.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// Buttons at the left and right end of the title bar, in the order from left to right.
pub fn window_buttons() -> (Vec<WindowButton>, Vec<WindowButton>) {
    #[cfg(target_os = "linux")]
    let layout = gnome_layout();
    #[cfg(not(target_os = "linux"))]
    let layout: Option<String> = None;
    // The default of GNOME.
    parse(layout.as_deref().unwrap_or("appmenu:close"))
}

/// "close,minimize:maximize" and the like. Unknown names such as "appmenu" are skipped.
fn parse(layout: &str) -> (Vec<WindowButton>, Vec<WindowButton>) {
    let side = |names: &str| {
        let button = |name: &str| match name.trim() {
            "minimize" => Some(WindowButton::Minimize),
            "maximize" => Some(WindowButton::Maximize),
            "close" => Some(WindowButton::Close),
            _ => None,
        };
        names.split(',').filter_map(button).collect()
    };
    let (left, right) = layout.split_once(':').unwrap_or(("", layout));
    (side(left), side(right))
}

/// Asks the desktop portal, which also works inside a sandbox. A hanging portal must not block the
/// start of the program.
#[cfg(target_os = "linux")]
fn gnome_layout() -> Option<String> {
    use zbus::zvariant::OwnedValue;

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let read = || -> zbus::Result<String> {
            let bus = zbus::blocking::Connection::session()?;
            let name = "org.freedesktop.portal.Settings";
            let portal = zbus::blocking::Proxy::new(
                &bus,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                name,
            )?;
            let value: OwnedValue =
                portal.call("ReadOne", &("org.gnome.desktop.wm.preferences", "button-layout"))?;
            Ok(String::try_from(value)?)
        };
        let _ = sender.send(read().ok());
    });
    receiver.recv_timeout(std::time::Duration::from_millis(500)).ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_layouts_are_understood() {
        use WindowButton::{Close, Maximize, Minimize};
        assert_eq!(parse("appmenu:close"), (vec![], vec![Close]));
        assert_eq!(parse("close,minimize,maximize:"), (vec![Close, Minimize, Maximize], vec![]));
        assert_eq!(parse(":minimize,maximize,close"), (vec![], vec![Minimize, Maximize, Close]));
        assert_eq!(parse(""), (vec![], vec![]));
    }
}
