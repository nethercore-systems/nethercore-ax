//! Directional and spot projections from the submitted lights. Independent
//! of the viewer so two cameras looking at one scene agree on occlusion.
use super::{DEPTH, DIRECTIONAL_LIMIT, Lights, LocalLight, Mat4, Vec3, w};
use glam::camera::rh::{
    proj::directx::{orthographic, perspective},
    view::look_at_mat4,
};

// One independently aimed torch per player. A single vec4 maps the four
// projected layers back to their source lights in the forward shader.
pub const SHADOW_LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowLight {
    Directional(usize),
    Spot(usize),
}

/// Spot projections operate on offsets from the light. Keep the origin
/// in the reuse key even though the light buffer already carries it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowProjection {
    pub clip: Mat4,
    pub origin: Vec3,
}

pub struct ShadowViews {
    keys: [u32; SHADOW_LIMIT],
    layers: [ShadowProjection; SHADOW_LIMIT],
    count: usize,
}

fn rotation(direction: Vec3) -> Mat4 {
    let up = if direction.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    look_at_mat4(Vec3::ZERO, direction, up)
}

impl ShadowViews {
    pub fn new(
        selections: &[Option<ShadowLight>; SHADOW_LIMIT],
        lights: &Lights,
        locals: &[LocalLight],
        bounds: Option<[Vec3; 2]>,
    ) -> Self {
        let mut out = Self {
            keys: [0; SHADOW_LIMIT],
            layers: [ShadowProjection {
                clip: Mat4::IDENTITY,
                origin: Vec3::ZERO,
            }; SHADOW_LIMIT],
            count: 0,
        };
        // A light can be valid for shading but have no representable
        // projection. Keep every other light, including its original key.
        for &source in selections.iter().flatten() {
            let (key, clip, origin) = match source {
                ShadowLight::Directional(i) => {
                    let (Some([lo, hi]), Some(sun)) = (bounds, lights.suns.get(i)) else {
                        continue;
                    };
                    let view = rotation(-Vec3::from(sun.toward));
                    let center = lo * 0.5 + hi * 0.5;
                    let extent = hi * 0.5 - lo * 0.5;
                    // Enclose even off-camera casters. Give a planar level
                    // some depth and keep edge samples inside the texture.
                    let r = (view.abs().transform_vector3(extent) * 1.02).max(Vec3::splat(0.0001));
                    if !r.is_finite() || !center.is_finite() {
                        continue;
                    }
                    let projection = orthographic(-r.x, r.x, -r.y, r.y, 0., 2. * r.z);
                    let translate = Mat4::from_translation(-Vec3::Z * r.z);
                    (
                        i,
                        projection * translate * view * Mat4::from_translation(-center),
                        Vec3::ZERO,
                    )
                }
                ShadowLight::Spot(i) => {
                    let Some(spot) = locals.get(i) else { continue };
                    let (eye, direction, range, outer) = spot.beam();
                    let near = range / 4096.;
                    if !(near.is_normal() && outer > 0. && outer < std::f32::consts::FRAC_PI_2) {
                        continue;
                    }
                    let projection = perspective(2. * outer, 1., near, range);
                    (DIRECTIONAL_LIMIT + i, projection * rotation(direction), eye)
                }
            };
            if !clip.is_finite() || !origin.is_finite() {
                continue;
            }
            out.keys[out.count] = key as u32 + 1;
            out.layers[out.count] = ShadowProjection { clip, origin };
            out.count += 1;
        }
        out
    }

    /// Match a complete set of depth layers without reordering shading.
    /// Each layer keeps its projection and receives this view's light key.
    pub fn reuse_layers(&mut self, prior: &Self) -> bool {
        if self.count != prior.count {
            return false;
        }
        let mut keys = [0; SHADOW_LIMIT];
        for (i, projection) in self.projections().iter().enumerate() {
            let Some(layer) =
                (0..prior.count).find(|&j| keys[j] == 0 && prior.layers[j] == *projection)
            else {
                return false;
            };
            keys[layer] = self.keys[i];
        }
        self.keys = keys;
        self.layers = prior.layers;
        true
    }

    /// A finite projection can still overflow when applied to the casters.
    pub fn retain(&mut self, mut accept: impl FnMut(ShadowProjection) -> bool) {
        let mut count = 0;
        for i in 0..self.count {
            if accept(self.layers[i]) {
                self.layers[count] = self.layers[i];
                self.keys[count] = self.keys[i];
                count += 1;
            }
        }
        self.keys[count..].fill(0);
        self.count = count;
    }

    pub fn projections(&self) -> &[ShadowProjection] {
        &self.layers[..self.count]
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&self.keys) + self.count * size_of::<Mat4>()
    }

    // Append to the existing read-only light buffer. One vec4 of one-based
    // source IDs followed by four column vectors per requested light.
    pub(super) fn append(&self, data: &mut Vec<[u32; 4]>) {
        data.push(self.keys);
        for projection in self.projections() {
            data.extend(
                projection
                    .clip
                    .to_cols_array_2d()
                    .map(bytemuck::cast::<_, [u32; 4]>),
            );
        }
    }
}

#[test]
fn reordered_lights_keep_their_own_shader_keys() {
    let mut lights = Lights::direct(Vec3::Y);
    lights.add_directional(Vec3::X, Vec3::ONE).unwrap();
    lights.add_directional(Vec3::Y, Vec3::ONE).unwrap();
    let maps = |a, b, c| {
        ShadowViews::new(
            &[Some(a), Some(b), Some(c), None],
            &lights,
            &[],
            Some([-Vec3::ONE, Vec3::ONE]),
        )
    };
    let [a, b, c] = [0, 1, 2].map(ShadowLight::Directional);
    let first = maps(a, b, c);
    let mut second = maps(c, a, b);
    assert!(second.reuse_layers(&first));
    assert_eq!(second.projections(), first.projections());
    assert_eq!(second.keys, [3, 2, 1, 0]);
    second.retain(|p| p == first.layers[0]);
    assert!(!second.reuse_layers(&first));
    assert_eq!(second.keys, [3, 1, 0, 0]);
}

#[test]
fn moving_a_spot_requires_a_new_depth_pass() {
    let maps = |origin| {
        ShadowViews::new(
            &[Some(ShadowLight::Spot(0)), None, None, None],
            &Lights::default(),
            &[LocalLight::new(origin, 10., Vec3::ONE, -Vec3::Z, 0.3, 0.54)],
            None,
        )
    };
    let first = maps(Vec3::ZERO);
    let mut next = maps(Vec3::X);
    assert_eq!(first.layers[0].clip, next.layers[0].clip);
    assert!(!next.reuse_layers(&first));
    let mut data = Vec::new();
    next.append(&mut data);
    assert_eq!(data.len(), 5);
    assert_eq!(next.bytes(), size_of_val(data.as_slice()));
}

/// Views reuse the same depth layers sequentially, like the HDR target.
pub struct ShadowMaps {
    pub(super) sample: w::TextureView,
    pub(super) layers: Vec<w::TextureView>,
}
impl ShadowMaps {
    pub fn texture(device: &w::Device, side: u32, count: u32) -> w::Texture {
        device.create_texture(&w::TextureDescriptor {
            label: Some("AX shadow depth"),
            size: w::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: count,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: DEPTH,
            usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    pub(super) fn array(texture: &w::Texture) -> w::TextureView {
        texture.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::D2Array),
            ..Default::default()
        })
    }

    pub fn new(texture: w::Texture) -> Self {
        let layers = (0..texture.depth_or_array_layers())
            .map(|layer| {
                texture.create_view(&w::TextureViewDescriptor {
                    dimension: Some(w::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        Self {
            sample: Self::array(&texture),
            layers,
        }
    }
}
