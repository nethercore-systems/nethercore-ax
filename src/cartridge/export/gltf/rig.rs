//! Convert glTF palette indices and node targets to one parent-first skeleton.
use super::{Document, numbers};
use crate::cartridge::skin::{self, Channel, Joint};
use gltf::{
    Semantic::{Joints, Weights},
    accessor::{DataType::*, Dimensions::*},
    buffer::Target::ArrayBuffer,
    json::{
        animation::{Interpolation, Property, Sampler},
        validation::Checked::{self, Valid},
    },
};

type Result<T> = std::result::Result<T, String>;

impl Document {
    pub(super) fn rig(&self, data: &[u8]) -> Result<(skin::Source, Vec<u32>)> {
        let [skin] = self.skins.as_slice() else {
            return Err("export one skin".into());
        };
        if self.animations.len() > skin::CLIP_SLOTS {
            return Err("expected named animations fitting the byte clip index".into());
        }
        if skin.joints.is_empty() {
            return Err("expected at least one skin joint".into());
        }
        for (i, node) in self.nodes.iter().enumerate() {
            if node.mesh.is_some() && node.children.as_ref().is_some_and(|v| !v.is_empty()) {
                return Err(format!(
                    "node {i}{}: attach children to the rig instead of a weighted mesh",
                    super::name_suffix(node.name.as_deref())
                ));
            }
            if node.skin.map(|s| s.value()) != node.mesh.map(|_| 0) {
                return Err(format!(
                    "node {i}{}: use skin 0 on every mesh of this rig",
                    super::name_suffix(node.name.as_deref())
                ));
            }
        }
        let (tree, order) = self.hierarchy(data)?;
        let index = |n: usize| order.get(n).copied().ok_or("invalid joint node");
        let skeleton = skin.skeleton.map(|i| index(i.value())).transpose()?;
        let mut slots = vec![None; tree.nodes.len()];
        for (slot, joint) in skin.joints.iter().enumerate() {
            if slots[index(joint.value())?].replace(slot).is_some() {
                return Err("duplicate joint node".into());
            }
        }
        let mut binds = vec![glam::Mat4::IDENTITY.to_cols_array(); skin.joints.len()];
        if let Some(i) = skin.inverse_bind_matrices {
            let ibm = self.accessor(i)?;
            if ibm.count() != binds.len() || ibm.dimensions() != Mat4 || ibm.data_type() != F32 {
                return Err("supply one FLOAT MAT4 inverse bind per skin joint".into());
            }
            for (dst, row) in binds
                .iter_mut()
                .zip(self.rows::<[[f32; 4]; 4]>(ibm, data, None)?)
            {
                dst.copy_from_slice(row.as_flattened());
            }
        }

        // Mesh leaves supply primitives, not pose matrices. Omit Blender's
        // inert armature wrapper to preserve existing joint numbers and clip
        // bindings. A transformed or animated ancestor contributes to the pose.
        let root = &tree.nodes[0];
        let wrapper = self.scenes[0].nodes.len() == 1
            && root.count == 0
            && slots[0].is_none()
            && skeleton != Some(0)
            && root.channels.is_empty()
            && root.local.translation == [0.; 3]
            && root.local.scale == [1.; 3]
            && root.local.rotation[..3] == [0.; 3]
            && tree
                .nodes
                .iter()
                .any(|n| n.parent == Some(0) && n.count != 0)
            && tree
                .nodes
                .iter()
                .filter(|n| n.parent == Some(0) && n.count == 0)
                .count()
                == 1;
        let mut pose = vec![None; tree.nodes.len()];
        let mut below = vec![false; tree.nodes.len()];
        let mut palette = vec![0; skin.joints.len()];
        let mut joints = Vec::new();
        for (i, node) in tree.nodes.into_iter().enumerate() {
            below[i] =
                skeleton.is_none() || skeleton == Some(i) || node.parent.is_some_and(|p| below[p]);
            if node.count != 0 {
                if slots[i].is_some() || skeleton == Some(i) {
                    return Err("a weighted mesh must be separate from its skeleton".into());
                }
                if !node.channels.is_empty() {
                    return Err(
                        "animate the rig, not a skinned mesh node; target a joint or attachment"
                            .into(),
                    );
                }
                continue;
            }
            if i == 0 && wrapper {
                continue;
            }
            let parent = node.parent.and_then(|p| pose[p]);
            if parent.is_none() && !joints.is_empty() {
                return Err("place joints and attachments under one skeleton root".into());
            }
            let id = joints.len() as u32;
            pose[i] = Some(id);
            // Unweighted nodes still carry local transforms and names. They
            // never enter the glTF joint-index lookup used by vertex weights.
            let inverse_bind = if let Some(slot) = slots[i] {
                if !below[i] {
                    return Err("joint outside the declared skeleton root".into());
                }
                palette[slot] = id;
                binds[slot]
            } else {
                glam::Mat4::IDENTITY.to_cols_array()
            };
            joints.push(Joint {
                name: node.name,
                parent,
                inverse_bind,
                translation: node.local.translation,
                rotation: node.local.rotation,
                scale: node.local.scale,
                channels: node.channels,
            });
        }
        Ok((
            skin::Source {
                clip: String::new(),
                names: Some(tree.clips),
                joints,
                influences: Vec::new(),
            },
            palette,
        ))
    }

    pub(super) fn influences(
        &self,
        raw: &gltf::json::mesh::Primitive,
        primitive: &gltf::Primitive<'_>,
        data: &[u8],
        vertices: usize,
        order: &[u32],
    ) -> Result<Vec<skin::Influences>> {
        let mut influences = vec![skin::Influences::default(); vertices];
        let attr = &raw.attributes;
        let reader = primitive.reader(|_| Some(data));
        for set in 0..=1 {
            let (j, w) = (
                attr.get(&Valid(Joints(set))),
                attr.get(&Valid(Weights(set))),
            );
            if j.is_none() && w.is_none() && set == 1 {
                continue;
            }
            let (Some(j), Some(w)) = (j, w) else {
                return Err(
                    "pair JOINTS_0 and WEIGHTS_0, then optional JOINTS_1 and WEIGHTS_1".into(),
                );
            };
            let (j, w) = (self.accessor(*j)?, self.accessor(*w)?);
            if j.dimensions() != Vec4
                || w.dimensions() != Vec4
                || !matches!(j.data_type(), U8 | U16)
                || w.data_type() != F32
                || j.count() != vertices
                || w.count() != vertices
            {
                return Err(
                    "use VEC4 unsigned byte/short joints and FLOAT weights per vertex".into(),
                );
            }
            self.check(&j, Some(ArrayBuffer))?;
            let indices = reader.read_joints(set).ok_or("invalid joints")?.into_u16();
            let weights = self.rows::<[f32; 4]>(w, data, Some(ArrayBuffer))?;
            for ((row, indices), weights) in influences.iter_mut().zip(indices).zip(weights) {
                for (slot, weight) in indices.into_iter().zip(weights) {
                    if weight == 0. {
                        continue;
                    }
                    let id = order
                        .get(slot as usize)
                        .copied()
                        .ok_or("skin joint index out of range")?;
                    row.push(id, weight)?;
                }
            }
        }
        for row in &influences {
            row.validate()?;
        }
        Ok(influences)
    }

    pub(super) fn channels(
        &self,
        data: &[u8],
        remaining: &mut usize,
        mut accept: impl FnMut(usize, Channel) -> Result<()>,
    ) -> Result<Vec<String>> {
        for (clip, animation) in self.animations.iter().enumerate() {
            let mut used = vec![false; animation.samplers.len()];
            for binding in &animation.channels {
                let sampler = animation
                    .samplers
                    .get(binding.sampler.value())
                    .ok_or("invalid animation sampler index")?;
                used[binding.sampler.value()] = true;
                let node = binding.target.node.value();
                let mut track = self
                    .track(&binding.target.path, node, sampler, data, remaining)
                    .map_err(|why| format!("animation {clip}: {why}"))?;
                track.clip = clip;
                accept(node, track)?;
            }
            if used.contains(&false) {
                return Err("remove unreferenced animation samplers".into());
            }
        }
        Ok(self
            .animations
            .iter()
            .map(|a| a.name.clone().unwrap_or_default())
            .collect())
    }

    fn track(
        &self,
        path: &Checked<Property>,
        node: usize,
        sampler: &Sampler,
        data: &[u8],
        remaining: &mut usize,
    ) -> Result<Channel> {
        let (path, kind) = match path {
            Valid(Property::Translation) => ("translation", Vec3),
            Valid(Property::Scale) => ("scale", Vec3),
            Valid(Property::Rotation) => ("rotation", Vec4),
            Valid(Property::MorphTargetWeights) => {
                return Err("unsupported morph-weight channel".into());
            }
            _ => return Err("target translation, rotation or scale".into()),
        };
        let interpolation = match sampler.interpolation {
            Valid(Interpolation::Linear) => "LINEAR",
            Valid(Interpolation::Step) => "STEP",
            Valid(Interpolation::CubicSpline) => "CUBICSPLINE",
            _ => return Err("unsupported interpolation".into()),
        };
        let (_, factor) = skin::interpolation(interpolation)?;
        let (input, output) = (
            self.accessor(sampler.input)?,
            self.accessor(sampler.output)?,
        );
        if input.dimensions() != Scalar
            || input.data_type() != F32
            || output.dimensions() != kind
            || output.data_type() != F32
            || input.count().checked_mul(factor) != Some(output.count())
        {
            return Err(
                "use FLOAT SCALAR times and matching FLOAT TRS keys (cubic: in/value/out)".into(),
            );
        }
        let times = self.rows::<f32>(input.clone(), data, None)?;
        let bytes = output
            .count()
            .checked_mul(output.size())
            .ok_or("expanded animation exceeds import allowance")?;
        *remaining = remaining
            .checked_sub(input.count() * 4)
            .and_then(|n| n.checked_sub(bytes))
            .ok_or("expanded animation exceeds import allowance")?;
        let times: Vec<_> = times.collect();
        for (bound, t) in [
            (input.min(), times[0]),
            (input.max(), times[times.len() - 1]),
        ] {
            if numbers(bound.as_ref(), [f64::NAN])?[0] as f32 != t {
                return Err("animation time min/max must match first and last key".into());
            }
        }
        Ok(Channel {
            clip: 0,
            path: path.into(),
            interpolation: interpolation.into(),
            times,
            values: if kind == Vec3 {
                self.rows::<[f32; 3]>(output, data, None)?
                    .map(Vec::from)
                    .collect()
            } else {
                self.rows::<[f32; 4]>(output, data, None)?
                    .enumerate()
                    .map(|(i, row)| {
                        // A cubic key is derivative, quaternion, derivative.
                        if i % factor != factor / 2 {
                            return Ok(Vec::from(row));
                        }
                        let q = self
                            .rotation(node, row.map(f64::from))
                            .map_err(|why| format!("key {}: {why}", i / factor))?;
                        Ok(Vec::from(q.as_quat().to_array()))
                    })
                    .collect::<Result<_>>()?
            },
        })
    }
}
