//! Host policy for active hooks. These weights are work proxies,
//! independent of the cartridge version and of any particular driver.
use super::{Result, Source, n};
use serde::Serialize;
use std::fmt;

// Experimental limits for the Canvas workload protocol in render-measurements.md.
pub(super) const VALUE_BYTES: u64 = 1024;
pub(super) const TEXTURES: u64 = 15; // One more texture for the sprite or completed viewport.
const VARYINGS: u64 = 5;
const OPERATIONS: u64 = 512;
const SAMPLES: u64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderLimit {
    pub quantity: &'static str,
    pub requested: u64,
    pub allowed: u64,
}

impl fmt::Display for ShaderLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "reduce {} ({} requested, {} allowed)",
            self.quantity, self.requested, self.allowed
        )
    }
}

pub(super) fn limit(
    quantity: &'static str,
    requested: u64,
    allowed: u64,
) -> std::result::Result<(), ShaderLimit> {
    if requested > allowed {
        Err(ShaderLimit {
            quantity,
            requested,
            allowed,
        })
    } else {
        Ok(())
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Work {
    pub ops: u64,
    pub samples: u64,
}

impl Work {
    // Overflow must still exceed every finite policy, including nested
    // loops, fan-out through helpers and repeated lighting evaluations.
    pub fn times(self, count: u64) -> Self {
        Self {
            ops: self.ops.saturating_mul(count),
            samples: self.samples.saturating_mul(count),
        }
    }

    pub fn add(&mut self, other: Self) {
        self.ops = self.ops.saturating_add(other.ops);
        self.samples = self.samples.saturating_add(other.samples);
    }

    pub fn units(&mut self, bytes: u32) {
        self.ops = self
            .ops
            .saturating_add(u64::from(bytes.div_ceil(16).max(1)));
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub(super) struct Stages {
    pub vertex: Work,
    pub fragment: Work,
    pub light: Work,
}

impl Stages {
    pub fn active(self) -> bool {
        self.vertex.ops != 0 || self.fragment.ops != 0 || self.light.ops != 0
    }

    pub fn admit(
        &mut self,
        source: &Source<'_>,
        name: &str,
        span: n::Span,
        work: Work,
    ) -> Result<()> {
        let stage = match name {
            "canvas_vertex" => &mut self.vertex,
            "canvas_fragment" | "screen" | "surface" => &mut self.fragment,
            "light" if source.shader.domain == super::Domain::Surface => &mut self.light,
            _ => return Ok(()),
        };
        // Include unused declarations and repeated atlas references. Time
        // is the one host word and texture IDs do not occupy value slots.
        for (quantity, value, allowed) in [
            (
                "parameter bytes",
                (source.words.len() as u64 - 1) * 4,
                VALUE_BYTES,
            ),
            (
                "texture slots",
                source.bindings.len() as u64,
                if source.shader.domain == super::Domain::Surface {
                    ax_graphics::surface::TEXTURES as u64
                } else {
                    TEXTURES
                },
            ),
            ("stage samples", work.samples, SAMPLES),
            ("stage operations", work.ops, OPERATIONS),
        ] {
            limit(quantity, value, allowed)
                .map_err(|why| source.issue("admission", span, name, &why.to_string()))?;
        }
        *stage = work;
        Ok(())
    }
}

pub(super) fn varyings(source: &Source<'_>, linked: &n::Module) -> Result<()> {
    // Cartridge code cannot add locations. Check the actual linked vertex
    // output as well, so a host layout change cannot silently raise the cap.
    let output = linked
        .entry_points
        .iter()
        .find(|ep| {
            ep.stage == n::ShaderStage::Vertex
                && (source.shader.domain != super::Domain::Surface || ep.name == "textured")
        })
        .and_then(|ep| ep.function.result.as_ref());
    let Some(ty) = output.map(|r| r.ty) else {
        return Err(source.issue(
            "admission",
            n::Span::UNDEFINED,
            "vertex",
            "missing host vertex output",
        ));
    };
    let n::TypeInner::Struct { members, .. } = &linked.types[ty].inner else {
        return Err(source.issue(
            "admission",
            linked.types.get_span(ty),
            "vertex",
            "unknown host vertex output",
        ));
    };
    let count = members
        .iter()
        .filter(|m| matches!(m.binding, Some(n::Binding::Location { .. })))
        .count() as u64;
    let allowed = if source.shader.domain == super::Domain::Surface {
        13
    } else {
        VARYINGS
    };
    limit("interpolant locations", count, allowed).map_err(|why| {
        let mut issue = source.issue(
            "admission",
            linked.types.get_span(ty),
            "vertex",
            &why.to_string(),
        );
        issue.stage = "vertex";
        issue
    })
}

// One full authored canvas in fixed-point units. Pixel-space submissions
// use this same reference regardless of the host's current window.
pub(super) const CANVAS: u64 = 1280 * 720;
pub(super) const DRAWS: u64 = 4096;
const COVERAGE: u64 = 4 * CANVAS;
const FRAME_OPS: u64 = 128 * CANVAS;
const FRAME_SAMPLES: u64 = 4 * CANVAS;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameCost {
    pub draws: u64,
    pub coverage: u64,
    pub work: Work,
}

impl FrameCost {
    // A reference-pixel estimate for mesh coverage, including each caster
    // projection. The cost is independent of physical window dimensions.
    pub fn surface(
        &mut self,
        stages: Stages,
        draws: u64,
        camera: u64,
        casters: u64,
        light_pixels: u64,
    ) -> std::result::Result<(), ShaderLimit> {
        let area = camera.saturating_add(casters);
        let mut next = *self;
        next.draws = next.draws.saturating_add(draws);
        next.coverage = next.coverage.saturating_add(area);
        next.work.add(stages.fragment.times(area));
        next.work.add(stages.light.times(light_pixels));
        limit("Surface draws", next.draws, DRAWS)?;
        limit("Surface coverage", next.coverage, 16 * CANVAS)?;
        limit("Surface operations", next.work.ops, 2048 * CANVAS)?;
        limit("Surface samples", next.work.samples, 24 * CANVAS)?;
        *self = next;
        Ok(())
    }

    pub fn charge(
        &mut self,
        stages: Stages,
        draws: u64,
        area: u64,
    ) -> std::result::Result<(), ShaderLimit> {
        // The vertex hook may fold the two triangles over each other, but
        // cannot move either beyond the authored quad or its clip.
        let coverage = if stages.vertex.ops > 0 {
            area.saturating_mul(2)
        } else {
            area
        };
        let mut next = *self;
        next.draws = next.draws.saturating_add(draws);
        next.coverage = next.coverage.saturating_add(coverage);
        next.work.add(stages.vertex.times(draws.saturating_mul(6)));
        next.work.add(stages.fragment.times(coverage));
        limit("frame shader draws", next.draws, DRAWS)?;
        limit("frame coverage", next.coverage, COVERAGE)?;
        limit("frame operations", next.work.ops, FRAME_OPS)?;
        limit("frame samples", next.work.samples, FRAME_SAMPLES)?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_limits_are_atomic_and_add_across_submissions() {
        let one = Stages {
            fragment: Work { ops: 1, samples: 0 },
            ..Stages::default()
        };
        for (field, stages, draws, coverage, more_draws, more_pixels) in [
            ("frame shader draws", one, DRAWS, 1, 1, 0),
            ("frame coverage", one, 1, COVERAGE, 0, 1),
            (
                "frame operations",
                Stages {
                    fragment: Work {
                        ops: 128,
                        samples: 0,
                    },
                    ..one
                },
                1,
                CANVAS,
                0,
                1,
            ),
            (
                "frame samples",
                Stages {
                    fragment: Work { ops: 1, samples: 4 },
                    ..one
                },
                1,
                CANVAS,
                0,
                1,
            ),
        ] {
            let mut f = FrameCost::default();
            f.charge(stages, draws, coverage).unwrap();
            let good = f;
            let more = Stages {
                fragment: Work { ops: 1, samples: 1 },
                ..one
            };
            let refusal = f.charge(more, more_draws, more_pixels).unwrap_err();
            assert_eq!(refusal.quantity, field);
            assert_eq!(refusal.requested, refusal.allowed + 1);
            assert_eq!(f, good);
        }
        let moved = Stages {
            vertex: Work { ops: 3, samples: 1 },
            ..one
        };
        let mut f = FrameCost::default();
        f.charge(moved, 2, 35).unwrap();
        assert_eq!(f.coverage, 70);
        assert_eq!(f.work.ops, 2 * 6 * 3 + 70);
        assert_eq!(f.work.samples, 12);
    }

    #[test]
    fn surface_and_light_budgets_are_atomic() {
        let mut f = FrameCost::default();
        let stages = Stages {
            fragment: Work {
                ops: 64,
                samples: 2,
            },
            light: Work {
                ops: 240,
                samples: 2,
            },
            ..Default::default()
        };
        // One view, one shadow. Eight direct lights run on color only.
        f.surface(stages, 2, CANVAS, CANVAS, 8 * CANVAS).unwrap();
        assert_eq!(f.work.ops, 2048 * CANVAS);
        assert_eq!(f.work.samples, 20 * CANVAS);
        let saved = f;
        let over = f.surface(stages, 1, 1, 0, 1).unwrap_err();
        assert_eq!(over.quantity, "Surface operations");
        assert_eq!(over.requested, over.allowed + 304);
        assert_eq!(f, saved);
        let ramp = Stages {
            light: Work {
                ops: 32,
                samples: 1,
            },
            ..Default::default()
        };
        let mut f = FrameCost::default();
        f.surface(ramp, 1, CANVAS, 0, 24 * CANVAS).unwrap();
        let over = f.surface(ramp, 1, 1, 0, 1).unwrap_err();
        assert_eq!(over.quantity, "Surface samples");
        assert_eq!(over.requested, over.allowed + 1);
        f.surface(ramp, 1, CANVAS, 0, 0).unwrap();
    }

    #[test]
    fn multiply_the_work_without_wraparound() {
        let light = Work { ops: 4, samples: 1 };
        let worst = light.times(ax_graphics::LOCAL_LIGHT_LIMIT as u64);
        assert_eq!(
            worst,
            Work {
                ops: 512,
                samples: 128
            }
        );
        let mut saturated = worst.times(u64::from(u32::MAX)).times(u64::from(u32::MAX));
        saturated.add(light);
        assert_eq!(
            saturated,
            Work {
                ops: u64::MAX,
                samples: u64::MAX
            }
        );
    }

    #[test]
    fn host_layout_cannot_add_an_unbudgeted_interpolant() {
        use crate::cartridge::{
            budget::Budgets,
            shader::{encode, iter},
        };
        let b = Budgets::new(1 << 20);
        let definition = r#"version=1
domain="canvas"
source="fn canvas_fragment(v:Canvas)->vec4f{return v.color;}"
"#;
        let (data, _) = encode(
            &[("pulse".into(), "pulse.toml".into())].into(),
            |_| Ok(definition.into()),
            std::iter::empty(),
            1024,
        )
        .unwrap();
        let src = Source::new(iter(&data).next().unwrap(), b"manifest", &b).unwrap();
        let (mut accepted, _) = src.check().unwrap();
        // Only the host can add varyings. Validate a sixth one on the CPU
        // with the same generated stages and the same Naga path.
        accepted.text = accepted
            .text
            .replace(
                "@location(4) moved: f32,",
                "@location(4) moved: f32, @location(5) extra: f32,",
            )
            .replace("select(0.0,1.0,moved));", "select(0.0,1.0,moved),0.0);");
        let (m, _) = accepted.parse().unwrap();
        let e = varyings(&accepted, &m).unwrap_err();
        assert_eq!(e.coordinate_space, "generated");
        assert!(
            e.reason
                .contains("interpolant locations (6 requested, 5 allowed)")
        );
    }
}
