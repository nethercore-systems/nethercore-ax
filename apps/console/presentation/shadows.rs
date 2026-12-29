//! Optional per-view light projections. The color view is admitted first.
//! Reduce shadow detail under pressure without dropping lights or redrawing Game.
use super::*;
use ax_graphics::{MeshBatch, ShadowMaps, ShadowViews};

#[cfg(test)]
mod tests;

const PREFERRED_SIDE: u32 = 1024;

pub(super) struct Targets<'a> {
    maps: ShadowMaps,
    side: u32,
    layers: usize,
    _depth: Reservation<'a>,
    last: Option<Content<'a>>,
}

// Retain only the last writer of this array. Asset indices resolve against the
// enclosing Scene, and identical recorded motions reproduce its sampled rows.
struct Content<'a> {
    meshes: Vec<MeshDraw>,
    joints: Vec<[f32; 16]>,
    lights: ShadowViews,
    _charge: Reservation<'a>,
}

impl<'a> Content<'a> {
    fn matches(&self, view: &View, lights: &mut ShadowViews) -> bool {
        caster_change(&self.meshes, &self.joints, view).is_none()
            && lights.reuse_layers(&self.lights)
    }

    fn snapshot(
        prior: Option<Self>,
        view: &View,
        lights: ShadowViews,
        budgets: &'a Budgets,
    ) -> Option<Self> {
        // Reuse the allocation while instances or their joints move.
        if let Some(mut entry) = prior
            .filter(|p| p.meshes.len() == view.meshes.len() && p.joints.len() == view.joints.len())
        {
            entry.meshes.copy_from_slice(&view.meshes);
            entry.joints.copy_from_slice(&view.joints);
            entry.lights = lights;
            return Some(entry);
        }
        let bytes = size_of::<Self>()
            + size_of_val(view.meshes.as_slice())
            + size_of_val(view.joints.as_slice());
        let charge = budgets.reserve(Pool::Display, bytes).ok()?;
        let mut meshes = Vec::new();
        let mut joints = Vec::new();
        meshes.try_reserve_exact(view.meshes.len()).ok()?;
        joints.try_reserve_exact(view.joints.len()).ok()?;
        meshes.extend_from_slice(&view.meshes);
        joints.extend_from_slice(&view.joints);
        Some(Self {
            meshes,
            joints,
            lights,
            _charge: charge,
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Depth {
    #[default]
    None,
    First,
    DrawsChanged,
    JointsChanged,
    ProjectionsChanged,
    Reused,
    PreviousFrame,
}

// Compare in recording order, before camera clipping or color batching. A
// receiver may move the next pose in the table without changing its contents.
fn caster_change(meshes: &[MeshDraw], joints: &[[f32; 16]], view: &View) -> Option<Depth> {
    let mut prior = meshes.iter().filter(|d| d.casts_shadow());
    let mut last_pose = None;
    for draw in view.meshes.iter().filter(|d| d.casts_shadow()) {
        let Some(previous) = prior.next() else {
            return Some(Depth::DrawsChanged);
        };
        if let (Motion::Joints { start: a, count }, Motion::Joints { start: b, count: n }) =
            (previous.motion, draw.motion)
        {
            let mut aligned = *draw;
            aligned.motion = previous.motion;
            if count != n || *previous != aligned {
                return Some(Depth::DrawsChanged);
            }
            // prepare_views checked these ranges when sampling each placement.
            // Shared parts (including rigid attachments) can repeat a pose.
            let pair = (a, b, count);
            if last_pose.replace(pair) != Some(pair)
                && joints[a as usize..][..count as usize]
                    != view.joints[b as usize..][..count as usize]
            {
                return Some(Depth::JointsChanged);
            }
        } else if previous != draw {
            return Some(Depth::DrawsChanged);
        }
    }
    prior.next().map(|_| Depth::DrawsChanged)
}

#[derive(Default)]
pub(super) struct Frame<'f, 'a> {
    depth: [Depth; MAX_SLOTS],
    custom: [bool; MAX_SLOTS],
    views: [Option<ShadowViews>; MAX_SLOTS],
    targets: Option<&'f mut Targets<'a>>,
    pub(super) charges: Option<(Reservation<'a>, Reservation<'a>)>,
    fallback: Option<&'static str>,
    pub requested: usize,
    pub passes: usize,
    pub uploads: usize,
    pub bytes: usize,
}

impl<'a> Frame<'_, 'a> {
    pub fn view(&self, i: usize) -> Option<(&ShadowMaps, &ShadowViews)> {
        Some((&self.targets.as_ref()?.maps, self.views[i].as_ref()?))
    }

    pub fn needs_depth(&self, i: usize) -> bool {
        !matches!(self.depth[i], Depth::Reused | Depth::PreviousFrame)
    }

    // Called after encoding a live frame. The caller only puts these targets
    // back into the Scene on a successful submission.
    pub(super) fn remember(&mut self, views: &[View], budgets: &'a Budgets) {
        if self.passes == 0 && self.fallback.is_none() {
            return;
        }
        let writer = (0..views.len()).rfind(|&i| self.views[i].is_some() && self.needs_depth(i));
        let Some(targets) = self.targets.as_mut() else {
            return;
        };
        if self.fallback.is_some() {
            targets.last = None;
        } else if let Some(i) = writer {
            let lights = self.views[i].take().unwrap();
            // A partial final writer leaves unrelated layers in the array.
            targets.last = if lights.projections().len() == targets.layers && !self.custom[i] {
                Content::snapshot(targets.last.take(), &views[i], lights, budgets)
            } else {
                None
            };
        }
    }

    pub fn report(&self, count: usize, uploaded: usize) -> Value {
        let side = self.targets.as_ref().map_or(0, |t| t.side as usize);
        let layers = self.targets.as_ref().map_or(0, |t| t.layers);
        json!({"requested":self.requested, "passes":self.passes, "side":side,
            "depth_bytes":side*side*layers*4, "upload_bytes":uploaded, "views":&self.depth[..count],
            "fallback":self.fallback})
    }
}

/// The color planner may have reordered commands into shared batches.
pub(super) fn submit<'a>(
    pass: &mut MeshPass<'a, '_>,
    batches: &[MeshBatch<'a>],
    mut commands: &[Command<'_>],
    layer: usize,
) {
    let casts = |cmd: &Command<'_>| cmd.casters & (1 << layer) != 0;
    for batch in batches {
        let (rows, rest) = commands.split_at(batch.instance_count());
        commands = rest;
        let mut start = 0;
        let runs = rows.chunk_by(|a, b| casts(a) == casts(b));
        pass.submit_casters(
            batch,
            runs.filter_map(|run| {
                let end = start + run.len() as u32;
                let range = start..end;
                start = end;
                casts(&run[0]).then_some(range)
            }),
        );
    }
    debug_assert!(commands.is_empty());
}

impl<'a> Scene<'a> {
    pub(super) fn prepare_shadows<'f>(
        &self,
        plan: &mut PreparedViews<'_>,
        cache: &'f mut Option<Targets<'a>>,
    ) -> Frame<'f, 'a>
    where
        'a: 'f,
    {
        let mut requested = 0;
        let mut peak = 0;
        for view in plan.views.iter().filter(|v| !v.meshes.is_empty()) {
            let count = view.shadows.iter().flatten().count();
            requested += count;
            peak = peak.max(count);
        }
        let mut frame = Frame {
            requested,
            ..Default::default()
        };
        let previous = cache.take();
        if requested == 0 {
            return frame;
        }

        // Only skip projection culling if the complete first set pins the
        // same array size and no later view can force a larger allocation.
        let last = previous
            .as_ref()
            .filter(|t| t.side == PREFERRED_SIDE && t.layers == peak)
            .and_then(|t| t.last.as_ref());

        // A rigid attachment follows its joint through the instance transform.
        // Only weighted vertices carry a palette into the depth pass.
        let caster = |cmd: &Command<'_>| {
            let asset = &self.assets[cmd.draw.asset];
            let (offset, basis) =
                asset.transform(cmd.draw, &plan.palettes, cmd.palette_start as usize);
            let pose = cmd.pose(&plan.palettes, asset.joints());
            (&asset.part.footprint, offset, basis, pose)
        };
        let mut commands = plan.commands.as_mut_slice();
        let (mut layers, mut bytes, mut uploads, mut scratch, mut passes) = (0, 0, 0, 0, 0);
        for (i, view) in plan.views.iter().enumerate() {
            let (batch, rest) = commands.split_at_mut(view.meshes.len());
            commands = rest;
            if view.shadows[0].is_none()
                || !batch.iter().any(|cmd| cmd.camera)
                || !batch.iter().any(|cmd| cmd.draw.casts_shadow())
            {
                continue;
            }
            let mut stride = None;
            let mut uniforms = 0;
            // Opaque and light-only hooks cannot change binary coverage.
            // A mask, a blend, or the metalness of glass can. Even equal
            // snapshot indices can then differ by time, camera or fallback.
            let custom = |cmd: &Command<'_>| {
                let Some(slot) = cmd.draw.shader() else {
                    return false;
                };
                let id = view.effects.surfaces[slot].shader;
                self.effects
                    .materials
                    .get(id)
                    .and_then(Option::as_ref)
                    .is_some_and(|m| m.has_surface())
                    && (cmd.order.blended
                        || cmd.order.transmission
                        || self.assets[cmd.draw.asset].part.mesh.material().1.flags & Surface::MASK
                            != 0)
            };
            let mut bounds = view
                .shadows
                .iter()
                .flatten()
                .any(|s| matches!(s, ax_graphics::ShadowLight::Directional(_)))
                .then_some([Vec3::INFINITY, Vec3::NEG_INFINITY]);
            // Parallel rays outside the caster footprint have nothing to hit.
            for cmd in batch.iter().filter(|c| c.draw.casts_shadow()) {
                frame.custom[i] |= custom(cmd);
                let (footprint, offset, basis, pose) = caster(cmd);
                let n = pose.len();
                if stride.replace(n) != Some(n) {
                    uniforms += 1;
                }
                if let Some([lo, hi]) = &mut bounds {
                    let Ok(([a, b], _)) =
                        footprint.bounds_and_error(Mat4::IDENTITY, offset, basis, pose)
                    else {
                        bounds = None;
                        continue;
                    };
                    let center = basis * (a * 0.5 + b * 0.5) + offset;
                    let radius = basis.abs() * (b * 0.5 - a * 0.5);
                    *lo = lo.min(center - radius);
                    *hi = hi.max(center + radius);
                }
            }
            let mut v = ShadowViews::new(
                &view.shadows,
                view.lights.as_ref().unwrap(),
                &view.local_lights,
                bounds,
            );
            // Only view zero can read the preceding frame. Match actual
            // projections independently of light order after checking casters.
            frame.depth[i] = match i.checked_sub(1).and_then(|j| frame.views[j].as_ref()) {
                None if i == 0
                    && !frame.custom[i]
                    && last.is_some_and(|p| p.matches(view, &mut v)) =>
                {
                    Depth::PreviousFrame
                }
                None => Depth::First,
                Some(_) if frame.custom[i] || frame.custom[i - 1] => Depth::DrawsChanged,
                Some(prior) => {
                    let prev = &plan.views[i - 1];
                    match caster_change(&prev.meshes, &prev.joints, view) {
                        Some(change) => change,
                        None if v.reuse_layers(prior) => Depth::Reused,
                        None => Depth::ProjectionsChanged,
                    }
                }
            };
            if frame.needs_depth(i) {
                // Never intersect with the camera: a hidden caster can shade
                // a visible receiver. Rejected projections consume no layer.
                const { assert!(ax_graphics::SHADOW_LIMIT <= u8::BITS as usize) };
                let mut layer = 0;
                v.retain(|projection| {
                    let bit = 1 << layer;
                    let project = |cmd: &Command<'_>| {
                        let (footprint, offset, basis, pose) = caster(cmd);
                        let hook = frame.custom[i] && custom(cmd);
                        footprint
                            .project(
                                projection.clip,
                                offset - projection.origin,
                                basis,
                                pose,
                                hook.then_some([PREFERRED_SIDE; 2]),
                            )
                            .map(|(visible, coverage)| {
                                visible.then(|| {
                                    if hook {
                                        surfaces::fraction(coverage)
                                    } else {
                                        0
                                    }
                                })
                            })
                    };
                    for cmd in batch.iter_mut().filter(|c| c.draw.casts_shadow()) {
                        let Ok(area) = project(cmd) else {
                            // Only on overflow, undo this layer's visible prefix.
                            // Recompute its exact charge instead of growing every command.
                            for cmd in batch.iter_mut().filter(|c| c.casters & bit != 0) {
                                cmd.casters &= !bit;
                                if cmd.caster_area != 0
                                    && let Ok(Some(area)) = project(cmd)
                                {
                                    cmd.caster_area -= area;
                                }
                            }
                            return false;
                        };
                        if let Some(area) = area {
                            cmd.casters |= bit;
                            cmd.caster_area += area;
                        }
                    }
                    layer += 1;
                    true
                });
                passes += v.projections().len();
                uploads += uniforms * v.projections().len();
            }
            layers = layers.max(v.projections().len());
            if v.projections().len() != view.shadows.iter().flatten().count() {
                frame.fallback = Some("projection");
                if v.projections().is_empty() {
                    continue;
                }
            }
            // Reused views skip depth batches but still combine their own
            // cluster data and remapped light keys in MeshPass::lighting.
            let retained = usize::from(frame.needs_depth(i)) * batch.len() * size_of::<MeshBatch>();
            scratch = scratch.max(retained + Clusters::bytes(view.local_lights.len()));
            bytes += v.bytes();
            frame.views[i] = Some(v);
        }
        if layers == 0 {
            return frame;
        }
        bytes += uploads * MeshPass::VIEW_BYTES;
        let (Ok(graphics), Ok(temp)) = (
            self.budgets.reserve(Pool::PlannedGraphics, bytes),
            self.budgets.reserve(Pool::Temporary, 2 * bytes + scratch),
        ) else {
            frame.fallback = Some("frame_memory");
            return frame;
        };

        // Keep a compatible fallback while trying to return to full resolution.
        let mut previous = previous.filter(|t| t.layers == layers);
        for side in [PREFERRED_SIDE, 512, 256, 128] {
            *cache = previous.take_if(|t| t.side == side);
            if cache.is_none() {
                let Ok(depth) = self
                    .budgets
                    .reserve(Pool::Display, side as usize * side as usize * 4 * layers)
                else {
                    frame.fallback = Some("target_memory");
                    continue;
                };
                let Ok(texture) = surface::allocate(&self.device, || {
                    ShadowMaps::texture(&self.device, side, layers as u32)
                }) else {
                    frame.fallback = Some("target_memory");
                    continue;
                };
                *cache = Some(Targets {
                    maps: ShadowMaps::new(texture),
                    side,
                    layers,
                    _depth: depth,
                    last: None,
                });
            }
            frame.targets = cache.as_mut();
            frame.charges = Some((graphics, temp));
            frame.passes = passes;
            frame.uploads = uploads;
            frame.bytes = bytes;
            return frame;
        }
        frame
    }
}
