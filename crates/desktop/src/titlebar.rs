//! macOS: the system title bar goes transparent and its title hidden,
//! with the window's content drawn underneath. The close, minimize
//! and zoom buttons stay where they always are, over the app's own
//! `TitleBar` strip. Elsewhere the system title bar is kept.

/// Sets that up; true when the app must draw its own title strip.
#[cfg(target_os = "macos")]
pub fn hide_system_titlebar() -> bool {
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
        Ok(()) => true,
        Err(e) => {
            log::warn!("keeping the system title bar: {e}");
            false
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn hide_system_titlebar() -> bool {
    false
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
