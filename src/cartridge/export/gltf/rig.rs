//! Convert glTF palette indices and node targets to one parent-first skeleton.
use super::{Document, MAX_PACKAGED_BYTES, numbers};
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
    pub(super) fn rig(
        &self,
        primitive: &gltf::Primitive<'_>,
        data: &[u8],
        vertices: usize,
    ) -> Result<skin::Source> {
        let [skin] = self.skins.as_slice() else {
            return Err("export one skin".into());
        };
        let clips = self.animations.len();
        if !(1..=skin::CLIP_SLOTS).contains(&clips) {
            return Err("expected named animations fitting the byte clip index".into());
        }
        let [scene] = self.scenes.as_slice() else {
            return Err("export one scene".into());
        };
        let identity = |index: usize| -> Result<bool> {
            let raw = &self.raw["nodes"][index];
            Ok(numbers(raw.get("translation"), [0.; 3])? == [0.; 3]
                && numbers(raw.get("scale"), [1.; 3])? == [1.; 3]
                // Both signs represent identity. Never snap an actual turn.
                && self.node_rotation(index)?.to_array()[..3] == [0.; 3])
        };
        // Blender parents the mesh and the root bone under an armature
        // object. Only an unanimated identity parent leaves both spaces intact.
        let (roots, extra) = if let [parent] = scene.nodes[..] {
            let armature = self
                .nodes
                .get(parent.value())
                .ok_or("invalid armature node")?;
            if armature.mesh.is_some() || armature.skin.is_some() || !identity(parent.value())? {
                return Err("use an identity armature parent for mesh and skeleton".into());
            }
            (armature.children.as_deref().unwrap_or_default(), 1)
        } else {
            (scene.nodes.as_slice(), 0)
        };
        let [a, b] = *roots else {
            return Err(
                "use separate roots for mesh and skeleton, optionally under an identity armature"
                    .into(),
            );
        };
        let (mesh, root) = if self.nodes.get(a.value()).is_some_and(|n| n.mesh.is_some()) {
            (a, b)
        } else {
            (b, a)
        };
        let m = self.nodes.get(mesh.value()).ok_or("invalid mesh node")?;
        if m.mesh.map(|i| i.value()) != Some(0)
            || m.skin.map(|i| i.value()) != Some(0)
            || m.children.is_some()
            || !identity(mesh.value())?
        {
            return Err(
                "use one identity mesh node referencing mesh 0 and skin 0; transform the skeleton"
                    .into(),
            );
        }
        if skin.skeleton.is_some_and(|s| s != root)
            || skin.joints.len() + 1 + extra != self.nodes.len()
        {
            return Err("include the skeleton root and every joint exactly once".into());
        }
        let mut slots = vec![None; self.nodes.len()];
        for (i, &node) in skin.joints.iter().enumerate() {
            if slots
                .get_mut(node.value())
                .ok_or("invalid joint node")?
                .replace(i)
                .is_some()
            {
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
        let mut order = vec![None; skin.joints.len()];
        let mut joints = Vec::new();
        let mut pending = vec![(root, None)];
        while let Some((index, parent)) = pending.pop() {
            let slot = slots
                .get(index.value())
                .copied()
                .flatten()
                .ok_or("expected a joint node in skeleton")?;
            let n = &self.nodes[index.value()];
            let id = joints.len() as u32;
            if order[slot].replace(id).is_some() || n.mesh.is_some() || n.skin.is_some() {
                return Err("cyclic, repeated or ambiguous joint node".into());
            }
            if let Some(children) = &n.children {
                pending.extend(children.iter().rev().map(|&child| (child, Some(id))));
            }
            joints.push(Joint {
                name: n.name.clone().unwrap_or_default(),
                parent,
                inverse_bind: binds[slot],
                translation: n.translation.unwrap_or_default(),
                rotation: self.node_rotation(index.value())?.as_quat().to_array(),
                scale: n.scale.unwrap_or([1.; 3]),
                channels: Vec::new(),
            });
        }
        if joints.len() != order.len() {
            return Err("unreachable skin joint".into());
        }
        let mut influences = vec![Vec::new(); vertices];
        let attr = &self.meshes[0].primitives[0].attributes;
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
                    if row.len() == 4 {
                        return Err(
                            "more than four nonzero skin influences; reduce weights at source"
                                .into(),
                        );
                    }

                    let id = order
                        .get(slot as usize)
                        .copied()
                        .flatten()
                        .ok_or("skin joint index out of range")?;
                    row.push((id, weight));
                }
            }
        }
        // The original pair already included two channel counts per joint outside
        // the key allowance. Charge only additional directory bytes against it.
        let mut remaining = MAX_PACKAGED_BYTES
            .checked_sub(joints.len() * clips.saturating_sub(2))
            .ok_or("expanded animation exceeds import allowance")?;
        let names = self.channels(data, &mut remaining, |node, track| {
            let slot = slots
                .get(node)
                .copied()
                .flatten()
                .ok_or("animation must target a joint")?;
            joints[order[slot].unwrap() as usize].channels.push(track);
            Ok(())
        })?;
        Ok(skin::Source {
            clip: String::new(),
            names: Some(names),
            joints,
            influences,
        })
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
