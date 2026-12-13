//! Convert glTF palette indices and node targets to one parent-first skeleton.
use super::{Attributes, Deserialize, Document, MAX_PACKAGED_BYTES};
use crate::cartridge::skin::{self, Channel, Joint};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Skin {
    joints: Vec<usize>,
    skeleton: Option<usize>,
    inverse_bind_matrices: Option<usize>,
    #[serde(rename = "name")]
    _name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Animation {
    name: String,
    channels: Vec<Binding>,
    samplers: Vec<Sampler>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    sampler: usize,
    target: Target,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    node: usize,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sampler {
    input: usize,
    output: usize,
    interpolation: Option<String>,
}

impl Document {
    pub(super) fn rig(
        &self,
        attr: &Attributes,
        data: &[u8],
        vertices: usize,
    ) -> Result<skin::Source> {
        let (Some([skin]), Some([first, second])) =
            (self.skins.as_deref(), self.animations.as_deref())
        else {
            return Err("export one skin and two named animations");
        };
        let [scene] = self.scenes.as_slice() else {
            return Err("export one scene");
        };
        let [a, b] = scene.nodes[..] else {
            return Err("use separate scene roots for mesh and skeleton");
        };
        let (mesh, root) = if self.nodes.get(a).is_some_and(|n| n.mesh.is_some()) {
            (a, b)
        } else {
            (b, a)
        };
        let m = self.nodes.get(mesh).ok_or("invalid mesh node")?;
        if m.mesh != Some(0)
            || m.skin != Some(0)
            || m.children.is_some()
            || m.translation.unwrap_or_default() != [0.; 3]
            || m.scale.unwrap_or([1.; 3]) != [1.; 3]
            || m.rotation.unwrap_or([0., 0., 0., 1.]) != [0., 0., 0., 1.]
        {
            return Err(
                "use one identity mesh node referencing mesh 0 and skin 0; transform the skeleton",
            );
        }
        if skin.skeleton.is_some_and(|s| s != root) || skin.joints.len() + 1 != self.nodes.len() {
            return Err("include the skeleton root and every joint exactly once");
        }
        let mut slots = vec![None; self.nodes.len()];
        for (i, &node) in skin.joints.iter().enumerate() {
            if slots
                .get_mut(node)
                .ok_or("invalid joint node")?
                .replace(i)
                .is_some()
            {
                return Err("duplicate joint node");
            }
        }
        let mut binds = vec![glam::Mat4::IDENTITY.to_cols_array(); skin.joints.len()];
        if let Some(i) = skin.inverse_bind_matrices {
            let ibm = self.accessor(i)?;
            if ibm.count != binds.len() || ibm.kind != "MAT4" || ibm.component_type != 5126 {
                return Err("supply one FLOAT MAT4 inverse bind per skin joint");
            }
            for (dst, row) in binds.iter_mut().zip(ibm.elements(self, data, 64, None)?) {
                *dst = skin::floats(row);
            }
        }
        let mut order = vec![None; skin.joints.len()];
        let mut joints = Vec::new();
        let mut pending = vec![(root, None)];
        while let Some((index, parent)) = pending.pop() {
            let slot = slots
                .get(index)
                .copied()
                .flatten()
                .ok_or("expected a joint node in skeleton")?;
            let n = &self.nodes[index];
            let id = joints.len() as u32;
            if order[slot].replace(id).is_some() || n.mesh.is_some() || n.skin.is_some() {
                return Err("cyclic, repeated or ambiguous joint node");
            }
            if let Some(children) = &n.children {
                pending.extend(children.iter().rev().map(|&child| (child, Some(id))));
            }
            joints.push(Joint {
                parent,
                inverse_bind: binds[slot],
                translation: n.translation.unwrap_or_default().map(|x| x as f32),
                rotation: n.rotation.unwrap_or([0., 0., 0., 1.]).map(|x| x as f32),
                scale: n.scale.unwrap_or([1.; 3]).map(|x| x as f32),
                channels: Vec::new(),
                second: Vec::new(),
            });
        }
        if joints.len() != order.len() {
            return Err("unreachable skin joint");
        }
        let mut influences = vec![Vec::new(); vertices];
        for (j, w) in [
            (attr.joints, attr.weights),
            (attr.more_joints, attr.more_weights),
        ] {
            if j.is_none() && w.is_none() && attr.joints.is_some() {
                continue;
            }
            let (Some(j), Some(w)) = (j, w) else {
                return Err("pair JOINTS_0 and WEIGHTS_0, then optional JOINTS_1 and WEIGHTS_1");
            };
            let (j, w) = (self.accessor(j)?, self.accessor(w)?);
            if j.kind != "VEC4"
                || w.kind != "VEC4"
                || !matches!(j.component_type, 5121 | 5123)
                || w.component_type != 5126
                || j.count != vertices
                || w.count != vertices
            {
                return Err("use VEC4 unsigned byte/short joints and FLOAT weights per vertex");
            }
            let width = if j.component_type == 5121 { 1 } else { 2 };
            let indices = j.elements(self, data, 4 * width, Some(34962))?;
            let weights = w.elements(self, data, 16, Some(34962))?;
            for ((row, indices), weights) in influences.iter_mut().zip(indices).zip(weights) {
                for (index, weight) in indices.chunks_exact(width).zip(skin::floats::<4>(weights)) {
                    if weight == 0. {
                        continue;
                    }
                    if row.len() == 4 {
                        return Err(
                            "more than four nonzero skin influences; reduce weights at source",
                        );
                    }
                    let slot = u16::from_le_bytes([index[0], index.get(1).copied().unwrap_or(0)]);
                    let id = order
                        .get(slot as usize)
                        .copied()
                        .flatten()
                        .ok_or("skin joint index out of range")?;
                    row.push((id, weight));
                }
            }
        }
        // Shared sampler data may expand many times. Bound total work before copying each track.
        let mut remaining = MAX_PACKAGED_BYTES;
        for (clip, animation) in [first, second].into_iter().enumerate() {
            let mut used = vec![false; animation.samplers.len()];
            for binding in &animation.channels {
                let slot = slots
                    .get(binding.target.node)
                    .copied()
                    .flatten()
                    .ok_or("animation must target a joint")?;
                let joint = &mut joints[order[slot].unwrap() as usize];
                let sampler = animation
                    .samplers
                    .get(binding.sampler)
                    .ok_or("invalid animation sampler index")?;
                used[binding.sampler] = true;
                let track = self.track(&binding.target.path, sampler, data, &mut remaining)?;
                if clip == 0 {
                    joint.channels.push(track);
                } else {
                    joint.second.push(track);
                }
            }
            if used.contains(&false) {
                return Err("remove unreferenced animation samplers");
            }
        }
        Ok(skin::Source {
            clip: skin::IDS[0].into(),
            names: Some([first.name.clone(), second.name.clone()]),
            joints,
            influences,
        })
    }

    fn track(
        &self,
        path: &str,
        sampler: &Sampler,
        data: &[u8],
        remaining: &mut usize,
    ) -> Result<Channel> {
        let (kind, width) = match path {
            "translation" | "scale" => ("VEC3", 12),
            "rotation" => ("VEC4", 16),
            "weights" => return Err("unsupported morph-weight channel"),
            _ => return Err("target translation, rotation or scale"),
        };
        let interpolation = sampler.interpolation.as_deref().unwrap_or("LINEAR");
        let (_, factor) = skin::interpolation(interpolation)?;
        let (input, output) = (
            self.accessor(sampler.input)?,
            self.accessor(sampler.output)?,
        );
        if input.kind != "SCALAR"
            || input.component_type != 5126
            || output.kind != kind
            || output.component_type != 5126
            || input.count.checked_mul(factor) != Some(output.count)
        {
            return Err("use FLOAT SCALAR times and matching FLOAT TRS keys (cubic: in/value/out)");
        }
        let times = input.elements(self, data, 4, None)?;
        let values = output.elements(self, data, width, None)?;
        *remaining = remaining
            .checked_sub(input.count * 4 + output.count * width)
            .ok_or("expanded animation exceeds import allowance")?;
        let times: Vec<_> = times.map(|b| skin::floats::<1>(b)[0]).collect();
        for (bound, t) in [(&input.min, times[0]), (&input.max, times[times.len() - 1])] {
            if !bound
                .as_ref()
                .is_some_and(|v| v.len() == 1 && v[0] as f32 == t)
            {
                return Err("animation time min/max must match first and last key");
            }
        }
        Ok(Channel {
            path: path.into(),
            interpolation: interpolation.into(),
            times,
            values: values
                .map(|row| {
                    row.chunks_exact(4)
                        .map(|b| skin::floats::<1>(b)[0])
                        .collect()
                })
                .collect(),
        })
    }
}
