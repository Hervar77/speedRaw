# Changed libraries

## winit 0.30.13

Unchanged except for one addition: `winit::platform::wayland::set_before_first_commit` registers a function that is called for a new window before the desktop learns about it. The desktop only restores the position of a window if it is asked at this moment (Wayland protocol `xdg-session-management`), and winit offers no other way.

Changed files:

- `src/platform/wayland.rs`: the function itself
- `src/platform_impl/linux/wayland/window/mod.rs`: its call
- `Cargo.toml`: without examples, tests and what only they need

When eframe moves to a newer winit, check first whether it supports the protocol by itself. Then this copy and the `[patch.crates-io]` section in the main `Cargo.toml` can go.
