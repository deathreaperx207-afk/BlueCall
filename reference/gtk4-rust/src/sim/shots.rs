//! Screenshots of the real interface for development runs.

use std::path::Path;

use gtk::prelude::*;

/// Renders a window's current contents (exactly what GTK draws, including
/// transparency) into a PNG file.
pub fn capture(window: &gtk::Window, path: &Path) -> Result<(), String> {
    let (width, height) = (window.width(), window.height());
    if width <= 0 || height <= 0 {
        return Err("the window has no size yet".to_string());
    }
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot
        .to_node()
        .ok_or_else(|| "the window has nothing to draw".to_string())?;
    let renderer = window
        .native()
        .and_then(|native| native.renderer())
        .ok_or_else(|| "the window is not realized".to_string())?;
    // The whole window, not just the part that happens to be painted.
    let bounds = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    let texture = renderer.render_texture(&node, Some(&bounds));
    texture.save_to_png(path).map_err(|err| err.to_string())
}

/// Captures the whole screen with an external tool, when one is configured
/// through `BLUECALL_SHOT_CMD` (the output path is passed as `$1`).
pub fn capture_screen(path: &Path) {
    let Some(command) = std::env::var_os("BLUECALL_SHOT_CMD").filter(|c| !c.is_empty()) else {
        return;
    };
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(&command)
        .arg("bluecall-shot")
        .arg(path)
        .status();
    if !matches!(status, Ok(status) if status.success()) {
        tracing::warn!("the screen capture command failed");
    }
}
