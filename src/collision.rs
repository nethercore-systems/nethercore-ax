//! Game owns all mutable geometry. The native queries keep no collision world.
pub(crate) mod game;
mod parry_boxes;

// Canonicalize signed zero and residuals below the normal binary32 range.
fn flush_tiny(x: f32) -> f32 {
    if x.abs() < f32::MIN_POSITIVE { 0.0 } else { x }
}
