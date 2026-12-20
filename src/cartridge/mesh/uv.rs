//! Per-texture coordinates are independent of the physical image layers.
use glam::{Affine2, Mat2, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct TextureTransform {
    pub offset: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
}

impl TextureTransform {
    pub const IDENTITY: Self = Self {
        offset: [0.; 2],
        rotation: 0.,
        scale: [1.; 2],
    };

    // Use the same UV frame for generated tangents and uploaded coordinates.
    pub(crate) fn affine(self) -> Affine2 {
        let (s, c) = libm::sincosf(self.rotation);
        Affine2::from_mat2_translation(
            Mat2::from_cols(
                Vec2::new(c, s) * self.scale[0],
                Vec2::new(-s, c) * self.scale[1],
            ),
            self.offset.into(),
        )
    }
}

// In map order, followed by transmission and the independently sampled
// occlusion channel. The identity record adds no bytes.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct TextureTransforms(pub [TextureTransform; 6]);

impl TextureTransforms {
    pub const IDENTITY: Self = Self([TextureTransform::IDENTITY; 6]);
    pub(super) const GPU_BYTES: usize = size_of::<[[[f32; 4]; 2]; 6]>();

    pub fn is_identity(&self) -> bool {
        self == &Self::IDENTITY
    }

    /// Two uniform rows per logical slot, prepared once for the installation.
    pub fn rows(&self) -> Option<[[[f32; 4]; 2]; 6]> {
        (!self.is_identity()).then(|| {
            self.0.map(|t| {
                let m = t.affine();
                let (x, y) = (m.matrix2.x_axis, m.matrix2.y_axis);
                [[x.x, y.x, t.offset[0], 0.], [x.y, y.y, t.offset[1], 0.]]
            })
        })
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        let tag = bytes.len();
        bytes.push(0);
        for (i, &t) in self.0.iter().enumerate() {
            if t != TextureTransform::IDENTITY {
                bytes[tag] |= 1 << i;
                bytes.extend(
                    t.offset
                        .into_iter()
                        .chain([t.rotation])
                        .chain(t.scale)
                        .flat_map(f32::to_le_bytes),
                );
            }
        }
    }

    pub(super) fn take(bytes: &mut &[u8]) -> Result<Self, &'static str> {
        let (&mask, tail) = bytes.split_first().ok_or("short texture transforms")?;
        if mask == 0 || mask >= 64 {
            return Err("invalid texture transform mask");
        }
        *bytes = tail;
        let mut result = Self::IDENTITY;
        for (i, t) in result.0.iter_mut().enumerate() {
            if mask & (1 << i) != 0 {
                let (data, tail) = bytes
                    .split_first_chunk::<20>()
                    .ok_or("short texture transform")?;
                let values: [f32; 5] = std::array::from_fn(|k| {
                    f32::from_le_bytes(data[4 * k..][..4].try_into().unwrap())
                });
                if !values.into_iter().all(f32::is_finite) {
                    return Err("nonfinite texture transform");
                }
                let [x, y, rotation, u, v] = values;
                *t = TextureTransform {
                    offset: [x, y],
                    rotation,
                    scale: [u, v],
                };
                *bytes = tail;
            }
        }
        Ok(result)
    }
}
