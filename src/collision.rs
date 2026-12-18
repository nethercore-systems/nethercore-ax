//! Game owns all mutable geometry. The native queries keep no collision world.
pub(crate) mod game;
mod parry_boxes;

fn valid(x: f32) -> bool {
    x.abs() <= 1_048_576.0 && !x.is_subnormal()
}
