//! Retain a Blender node forest as local transforms and references to primitives.
use super::Document;
use crate::cartridge::model::{Part, Source, Trs};

impl Document {
    pub(super) fn hierarchy(&self, data: &[u8]) -> Result<(Source, Vec<usize>), String> {
        let [scene] = self.scenes.as_slice() else {
            return Err("export exactly one scene".into());
        };
        let mut offsets = Vec::new();
        let mut first = 0;
        for mesh in &self.meshes {
            if mesh.primitives.is_empty() {
                return Err("a mesh needs at least one primitive".into());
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
                    "attach each node to one scene root or parent; repeated or cyclic node".into(),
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
            nodes.push(Part {
                parent,
                first,
                count,
                name: n.name.clone().unwrap_or_default(),
                local: Trs {
                    rotation: self.node_rotation(index.value())?.as_quat().to_array(),
                    scale: n.scale.unwrap_or([1.; 3]),
                    translation: n.translation.unwrap_or_default(),
                },
                channels: Vec::new(),
            });
        }
        if nodes.len() != self.nodes.len() || referenced.contains(&false) || first == 0 {
            return Err(
                "include every mesh and node in the scene; check for cyclic or unreachable nodes"
                    .into(),
            );
        }
        let mut remaining = super::super::workspace().min(super::super::RESIDENT_BYTES);
        if !self.skins.is_empty() {
            let rows = nodes.iter().filter(|n| n.count == 0).count();
            remaining = remaining
                .checked_sub(rows * self.animations.len().saturating_sub(2))
                .ok_or("expanded animation exceeds import allowance")?;
        }
        let clips = self.channels(data, &mut remaining, |node, track| {
            let index = order
                .get(node)
                .copied()
                .flatten()
                .ok_or("animation must target a model node")?;
            nodes[index].channels.push(track);
            Ok(())
        })?;
        let order = order
            .into_iter()
            .map(|v| v.expect("all nodes reachable"))
            .collect();
        Ok((
            Source {
                nodes,
                rig: None,
                clips,
                paints: vec![0; first],
                materials: Vec::new(),
                slots: Vec::new(),
            },
            order,
        ))
    }
}
