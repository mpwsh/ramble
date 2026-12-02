//! The window's title bar, per platform:
//!
//! - macOS: the system title bar goes transparent and its title hidden,
//!   with the window's content drawn underneath. The close, minimize and
//!   zoom buttons stay where they always are, over the app's own
//!   `TitleBar` strip.
//! - Windows: no system frame at all. The app's `TitleBar` draws the
//!   title in the middle and its own minimize, maximize and close
//!   buttons on the right, as on the Mac; the window keeps Windows 11's
//!   shadow and rounded corners. A frameless window has no resize edges
//!   of its own, so the app's edges hand a press to the system's resize
//!   ([`resize`]).
//! - Linux: the system title bar. `RAMBLE_OWN_TITLEBAR=1` draws the
//!   Windows one instead (for trying it out).

/// Who draws the title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// The system, all of it.
    System,
    /// The system's buttons on the left, the app's strip under them.
    #[cfg_attr(
        not(target_os = "macos"),
        expect(dead_code, reason = "only macOS overlays the title bar")
    )]
    MacOverlay,
    /// The app: title, buttons, edges.
    Own,
}

/// Sets the window up for its title bar, before it is made.
#[cfg(target_os = "macos")]
pub fn setup() -> Frame {
    use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
    let selected = slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attributes| {
            attributes
                .with_titlebar_transparent(true)
                .with_title_hidden(true)
                .with_fullsize_content_view(true)
        })
        .select();
    match selected {
        Ok(()) => Frame::MacOverlay,
        Err(e) => {
            log::warn!("keeping the system title bar: {e}");
            Frame::System
        }
    }
}

#[cfg(target_os = "windows")]
pub fn setup() -> Frame {
    use slint::winit_030::winit::platform::windows::{
        CornerPreference, WindowAttributesExtWindows,
    };
    let selected = slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attributes| {
            attributes
                .with_decorations(false)
                // Without these, a frameless window is a flat rectangle.
                .with_undecorated_shadow(true)
                .with_corner_preference(CornerPreference::Round)
        })
        .select();
    match selected {
        Ok(()) => Frame::Own,
        Err(e) => {
            log::warn!("keeping the system title bar: {e}");
            Frame::System
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn setup() -> Frame {
    if std::env::var_os("RAMBLE_OWN_TITLEBAR").is_some() {
        Frame::Own
    } else {
        Frame::System
    }
}

/// Moves the window with the mouse, as dragging a title bar does.
pub fn drag(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    window.with_winit_window(|w| {
        if let Err(e) = w.drag_window() {
            log::debug!("window drag: {e}");
        }
    });
}

/// Gives the window frame the app's theme (on macOS, the close/minimize/
/// zoom buttons over the title strip), or the system's.
pub fn set_theme(window: &slint::Window, theme: ramble_core::Theme) {
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::window::Theme as Frame;
    let frame = match theme {
        ramble_core::Theme::System => None,
        ramble_core::Theme::Light => Some(Frame::Light),
        ramble_core::Theme::Dark => Some(Frame::Dark),
    };
    window.with_winit_window(|w| w.set_theme(frame));
}

/// Double-click on a title bar: zoom, or back.
pub fn zoom(window: &slint::Window) {
    window.set_maximized(!window.is_maximized());
}

/// Minimizes the window, as the title bar's button does.
pub fn minimize(window: &slint::Window) {
    window.set_minimized(true);
}

/// Closes the window as the system's close button would: the app's
/// close handler decides (hide to the tray, or quit).
pub fn close(window: &slint::Window) {
    window.dispatch_event(slint::platform::WindowEvent::CloseRequested);
}

/// Hands a press on one of the app's window edges to the system's
/// resize.
pub fn resize(window: &slint::Window, edge: crate::ResizeEdge) {
    use crate::ResizeEdge as E;
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::window::ResizeDirection as D;
    let direction = match edge {
        E::North => D::North,
        E::NorthEast => D::NorthEast,
        E::East => D::East,
        E::SouthEast => D::SouthEast,
        E::South => D::South,
        E::SouthWest => D::SouthWest,
        E::West => D::West,
        E::NorthWest => D::NorthWest,
    };
    window.with_winit_window(|w| {
        if let Err(e) = w.drag_resize_window(direction) {
            log::debug!("window resize: {e}");
        }
    });
}
