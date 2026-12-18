//! Retain a Blender node forest as local transforms and references to primitives.
use super::{Document, numbers};
use crate::cartridge::{
    budget::RESIDENT_LIMIT,
    model::{Part, Source, Trs},
};
use glam::DQuat;

impl Document {
    pub(super) fn hierarchy(&self, data: &[u8]) -> Result<Source, &'static str> {
        let [scene] = self.scenes.as_slice() else {
            return Err("export exactly one scene");
        };
        let mut offsets = Vec::new();
        let mut first = 0;
        for mesh in &self.meshes {
            if mesh.primitives.is_empty() {
                return Err("a mesh needs at least one primitive");
            }
            offsets.push((first, mesh.primitives.len()));
            first += mesh.primitives.len();
        }
        let mut order = vec![None; self.nodes.len()];
        let mut referenced = vec![false; self.meshes.len()];
        let mut pending: Vec<_> = scene.nodes.iter().rev().map(|i| (*i, None)).collect();
        let mut nodes = Vec::new();
        while let Some((index, parent)) = pending.pop() {
            let n = self
                .nodes
                .get(index.value())
                .ok_or("invalid node reference")?;
            let i = nodes.len();
            if order[index.value()].replace(i).is_some() {
                return Err(
                    "attach each node to one scene root or parent; repeated or cyclic node",
                );
            }
            if let Some(children) = &n.children {
                pending.extend(children.iter().rev().map(|child| (*child, Some(i))));
            }
            let (first, count) = match n.mesh {
                Some(m) => {
                    *referenced
                        .get_mut(m.value())
                        .ok_or("invalid node mesh reference")? = true;
                    offsets[m.value()]
                }
                None => (0, 0),
            };
            let raw = &self.raw["nodes"][index.value()];
            let rotation = DQuat::from_array(numbers(raw.get("rotation"), [0., 0., 0., 1.])?);
            if (rotation.length() - 1.).abs() > 1e-6 {
                return Err("use a unit XYZW rotation");
            }
            nodes.push(Part {
                parent,
                first,
                count,
                name: n.name.clone().unwrap_or_default(),
                local: Trs {
                    rotation: rotation.normalize().as_quat().to_array(),
                    scale: n.scale.unwrap_or([1.; 3]),
                    translation: n.translation.unwrap_or_default(),
                },
                channels: Vec::new(),
            });
        }
        if nodes.len() != self.nodes.len() || referenced.contains(&false) || first == 0 {
            return Err(
                "include every mesh and node in the scene; check for cyclic or unreachable nodes",
            );
        }
        let mut remaining = RESIDENT_LIMIT;
        let clips = self.channels(data, &mut remaining, |node, track| {
            let index = order
                .get(node)
                .copied()
                .flatten()
                .ok_or("animation must target a model node")?;
            nodes[index].channels.push(track);
            Ok(())
        })?;
        Ok(Source {
            nodes,
            clips,
            paints: vec![0; first],
        })
    }
}
