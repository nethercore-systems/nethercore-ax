//! Game owns all mutable geometry. The native queries keep no collision world.
pub(crate) mod game;
mod parry_boxes;

// Keep residuals out of Parry's reciprocals without introducing an epsilon.
fn flush_tiny(x: f32) -> f32 {
    if x.abs() < f32::MIN_POSITIVE { 0.0 } else { x }
}

fn valid(x: f32) -> bool {
    x.abs() <= 1_048_576.0 && !x.is_subnormal()
}
