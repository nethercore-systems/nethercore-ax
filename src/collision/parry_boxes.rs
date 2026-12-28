use parry2d::{
    bounding_volume::Aabb as Aabb2,
    math::Vector as Vec2,
    query::{Ray as Ray2, RayCast as _},
};
use parry3d::{
    bounding_volume::Aabb as Aabb3,
    math::Vector as Vec3,
    query::{Ray as Ray3, RayCast as _},
};

#[derive(Clone, Copy)]
pub(super) enum BoxRay {
    D2(Ray2),
    D3(Ray3),
}

impl BoxRay {
    pub(super) fn new(dimension: usize, origin: [f32; 3], direction: [f32; 3]) -> Option<Self> {
        if direction == [0.0; 3] {
            return None;
        }
        let [x, y, z] = direction.map(f64::from);
        let length = (x * x + y * y + z * z).sqrt();
        let unit = direction.map(|x| super::flush_tiny((f64::from(x) / length) as f32));
        Some(if dimension == 2 {
            Self::D2(Ray2::new(
                Vec2::new(origin[0], origin[1]),
                Vec2::new(unit[0], unit[1]),
            ))
        } else {
            Self::D3(Ray3::new(Vec3::from_array(origin), Vec3::from_array(unit)))
        })
    }

    pub(super) fn cast(
        &self,
        lo: [f32; 3],
        hi: [f32; 3],
        limit: f32,
        normal: bool,
    ) -> Option<(f32, [f32; 3])> {
        match self {
            Self::D2(ray) => {
                let aabb = Aabb2::new(Vec2::new(lo[0], lo[1]), Vec2::new(hi[0], hi[1]));
                if !normal {
                    return aabb.cast_local_ray(ray, limit, true).map(|t| (t, [0.0; 3]));
                }
                let hit = aabb.cast_local_ray_and_get_normal(ray, limit, true)?;
                Some((hit.time_of_impact, [hit.normal.x, hit.normal.y, 0.0]))
            }
            Self::D3(ray) => {
                let aabb = Aabb3::new(Vec3::from_array(lo), Vec3::from_array(hi));
                if !normal {
                    return aabb.cast_local_ray(ray, limit, true).map(|t| (t, [0.0; 3]));
                }
                let hit = aabb.cast_local_ray_and_get_normal(ray, limit, true)?;
                Some((hit.time_of_impact, hit.normal.to_array()))
            }
        }
    }
}
