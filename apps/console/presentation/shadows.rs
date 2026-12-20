//! Optional per-view light projections. The color view is admitted first.
//! Reduce shadow detail under pressure without dropping lights or redrawing Game.
use super::*;
use ax_graphics::{MeshBatch, ShadowMaps, ShadowViews};

const PREFERRED_SIDE: u32 = 1024;

pub(super) struct Targets<'a> {
    maps: ShadowMaps,
    side: u32,
    layers: usize,
    _depth: Reservation<'a>,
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
}

#[derive(Default)]
pub(super) struct Frame<'a> {
    depth: [Depth; MAX_SLOTS],
    views: [Option<ShadowViews>; MAX_SLOTS],
    targets: Option<&'a Targets<'a>>,
    _uploads: Option<(Reservation<'a>, Reservation<'a>)>,
    fallback: Option<&'static str>,
    pub requested: usize,
    pub work: usize,
    pub passes: usize,
    pub uploads: usize,
    pub bytes: usize,
}

impl Frame<'_> {
    pub fn view(&self, i: usize) -> Option<(&ShadowMaps, &ShadowViews)> {
        Some((&self.targets?.maps, self.views[i].as_ref()?))
    }

    pub fn needs_depth(&self, i: usize) -> bool {
        self.depth[i] != Depth::Reused
    }

    pub fn report(&self, count: usize) -> Value {
        let side = self.targets.map_or(0, |t| t.side as usize);
        let layers = self.targets.map_or(0, |t| t.layers);
        json!({"requested":self.requested, "passes":self.passes, "side":side,
            "depth_bytes":side*side*layers*4, "upload_bytes":self.bytes, "views":&self.depth[..count],
            "triangle_pixels":self.work, "fallback":self.fallback})
    }
}

/// The color planner may have reordered commands into shared batches.
pub(super) fn submit<'a>(
    pass: &mut MeshPass<'a, '_>,
    batches: &[MeshBatch<'a>],
    mut commands: &[Command<'_>],
) {
    for batch in batches {
        let (rows, rest) = commands.split_at(batch.instance_count());
        commands = rest;
        let mut start = 0;
        let runs = rows.chunk_by(|a, b| a.draw.casts_shadow() == b.draw.casts_shadow());
        pass.submit_casters(
            batch,
            runs.filter_map(|run| {
                let end = start + run.len() as u32;
                let range = start..end;
                start = end;
                run[0].draw.casts_shadow().then_some(range)
            }),
        );
    }
    debug_assert!(commands.is_empty());
}

impl<'a> Scene<'a> {
    pub(super) fn prepare_shadows<'f>(
        &self,
        plan: &PreparedViews<'_>,
        cache: &'f mut Option<Targets<'a>>,
    ) -> Frame<'f>
    where
        'a: 'f,
    {
        let requested = plan
            .views
            .iter()
            .filter(|v| !v.meshes.is_empty())
            .map(|v| v.shadows.iter().flatten().count())
            .sum();
        let mut frame = Frame {
            requested,
            ..Default::default()
        };
        let mut previous = cache.take();
        if requested == 0 {
            return frame;
        }

        let mut full_work = 0usize;
        let mut commands = plan.commands.as_slice();
        let (mut layers, mut bytes, mut uploads, mut scratch, mut passes) = (0, 0, 0, 0, 0);
        for (i, view) in plan.views.iter().enumerate() {
            let (batch, rest) = commands.split_at(view.meshes.len());
            commands = rest;
            if view.shadows[0].is_none() || !batch.iter().any(|cmd| cmd.draw.casts_shadow()) {
                continue;
            }
            let mut stride = None;
            let mut uniforms = 0;
            let mut bounds = view
                .shadows
                .iter()
                .flatten()
                .any(|s| matches!(s, ax_graphics::ShadowLight::Directional(_)))
                .then_some([Vec3::INFINITY, Vec3::NEG_INFINITY]);
            for cmd in batch {
                let part = &self.assets[cmd.draw.asset];
                let n = part.joints();
                if cmd.draw.casts_shadow() {
                    if stride.replace(n) != Some(n) {
                        uniforms += 1;
                    }
                } else if !cmd.draw.is_standard() {
                    // Unlit scenery that neither casts nor receives should
                    // not change the light's fit or depth precision.
                    continue;
                }
                if let Some([lo, hi]) = &mut bounds {
                    let pose = &plan.palettes[cmd.palette_start..][..n];
                    let basis = glam::Mat3::from_cols_array(&cmd.draw.basis);
                    let offset = Vec3::from(cmd.draw.offset);
                    let Ok(([a, b], _)) =
                        part.part
                            .footprint
                            .bounds_and_error(Mat4::IDENTITY, offset, basis, pose)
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
            // Only the preceding view's layers are still on the device.
            // Compare the recorded scene, including private actors and poses,
            // then match actual projections independently of light order.
            frame.depth[i] = match i.checked_sub(1).and_then(|j| frame.views[j].as_ref()) {
                None => Depth::First,
                Some(_) if plan.views[i - 1].meshes != view.meshes => Depth::DrawsChanged,
                Some(_) if plan.views[i - 1].joints != view.joints => Depth::JointsChanged,
                Some(prior) if v.reuse_layers(prior) => Depth::Reused,
                Some(_) => Depth::ProjectionsChanged,
            };
            if frame.needs_depth(i) {
                v.retain(|clip| {
                    let Some(work) = self.projection_work(plan, batch, clip, PREFERRED_SIDE) else {
                        return false;
                    };
                    full_work = full_work.saturating_add(work);
                    true
                });
                passes += v.projections().len();
                layers = layers.max(v.projections().len());
                uploads += uniforms * v.projections().len();
            }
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
        if passes == 0 {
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

        // Preserve the existing total raster guard. Only retry the optional
        // light views. Color, HUD, poses and cluster assignment stay fixed.
        for side in [PREFERRED_SIDE, 512, 256, 128] {
            let work = if side == PREFERRED_SIDE {
                full_work
            } else {
                self.reduced_work(plan, &frame, side)
            };
            if work > surface::MAX_TRIANGLE_PIXELS - plan.triangle_pixels {
                frame.fallback = Some("frame_work");
                continue;
            };
            *cache = previous
                .take()
                .filter(|t| t.side == side && t.layers == layers);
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
                });
            }
            frame.targets = cache.as_ref();
            frame._uploads = Some((graphics, temp));
            frame.work = work;
            frame.passes = passes;
            frame.uploads = uploads;
            frame.bytes = bytes;
            return frame;
        }
        frame
    }

    fn projection_work(
        &self,
        plan: &PreparedViews<'_>,
        batch: &[Command<'_>],
        clip: Mat4,
        side: u32,
    ) -> Option<usize> {
        let mut work = 0usize;
        for cmd in batch.iter().filter(|c| c.draw.casts_shadow()) {
            let part = &self.assets[cmd.draw.asset];
            let pose = &plan.palettes[cmd.palette_start..][..part.joints()];
            let (area, _) = part
                .part
                .footprint
                .project(
                    clip,
                    cmd.draw.offset.into(),
                    glam::Mat3::from_cols_array(&cmd.draw.basis),
                    pose,
                    part.part.mesh.triangles(1),
                    Some([side; 2]),
                )
                .ok()?;
            work = work.saturating_add(area);
        }
        Some(work)
    }

    fn reduced_work(&self, plan: &PreparedViews<'_>, frame: &Frame<'_>, side: u32) -> usize {
        let mut work = 0usize;
        let mut commands = plan.commands.as_slice();
        for (i, view) in plan.views.iter().enumerate() {
            let (batch, rest) = commands.split_at(view.meshes.len());
            commands = rest;
            if !frame.needs_depth(i) {
                continue;
            }
            let Some(projections) = &frame.views[i] else {
                continue;
            };
            for &clip in projections.projections() {
                // The same transforms already passed at full size.
                let cost = self
                    .projection_work(plan, batch, clip, side)
                    .unwrap_or(usize::MAX);
                work = work.saturating_add(cost);
                if work > surface::MAX_TRIANGLE_PIXELS - plan.triangle_pixels {
                    return work;
                }
            }
        }
        work
    }
}
