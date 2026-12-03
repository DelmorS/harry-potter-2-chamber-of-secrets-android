//! Interface margin ("safe area"): how far the HUD, the touch controls and the
//! FPS counter stay away from the screen edges, so rounded display corners and
//! camera cutouts do not cut them off. The 3D view and the menus still fill the
//! whole screen.
//!
//! The value is a percentage of the screen height applied on every side. The
//! engine loads and saves it (`display_options`); this module only holds the
//! live value so platform code (touch layout) and the renderer agree.

use std::sync::atomic::{AtomicU32, Ordering};

pub const MIN_PERCENT: f32 = 0.0;
pub const MAX_PERCENT: f32 = 10.0;
/// Phones have rounded corners and cutouts; desktop windows do not.
pub const DEFAULT_PERCENT: f32 = if cfg!(target_os = "android") { 2.0 } else { 0.0 };

/// `f32` bits of the percentage; `u32::MAX` (a NaN) means "not loaded yet".
static PERCENT: AtomicU32 = AtomicU32::new(u32::MAX);

pub fn clamp(percent: f32) -> f32 {
    if percent.is_finite() { percent.clamp(MIN_PERCENT, MAX_PERCENT) } else { DEFAULT_PERCENT }
}

/// The live percentage, or `None` before the engine loaded the saved value.
pub fn loaded_percent() -> Option<f32> {
    let bits = PERCENT.load(Ordering::Relaxed);
    (bits != u32::MAX).then(|| f32::from_bits(bits))
}

pub fn set_percent(percent: f32) {
    PERCENT.store(clamp(percent).to_bits(), Ordering::Relaxed);
}

/// Margin in height units (screen height = 1).
pub fn margin_units() -> f32 {
    loaded_percent().unwrap_or(DEFAULT_PERCENT) / 100.0
}

/// Margin in pixels for a screen `height` pixels tall.
pub fn margin_px(height: f32) -> f32 {
    (margin_units() * height).round()
}
