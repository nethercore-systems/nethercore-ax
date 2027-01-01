//! Inspect validated Naga IR. Only AX-generated accessors may touch bindings.
use super::{
    Domain, Result, Source,
    cost::{Stages, Work},
    n,
};
use n::{
    BinaryOperator as Op, Expression as E, Handle, Statement as S, TypeInner as T,
    valid::ShaderStages,
};

// A type alias or constructor can change host data without a function call.
// Keep WGSL's built-in namespace intact for types in linked modules.
pub(super) fn check_types(source: &mut Source<'_>, m: &n::Module) -> Result<()> {
    for (h, ty) in m.types.iter() {
        if let Some(name) = &ty.name
            && n::keywords::wgsl::BUILTIN_IDENTIFIER_SET.contains(name)
        {
            let span = m.types.get_span(h);
            let at = if source.owned(span) {
                span
            } else {
                source.declaration_span([name.as_str()]).unwrap_or(span)
            };
            return Err(source.shadow(name, at));
        }
    }
    Ok(())
}

// Host WGSL calls produce values. Built-ins lower to dedicated expressions.
// Only the hooks may resolve to developer functions from a generated stage
// or parameter accessor.
pub(super) fn check_linkage(source: &Source<'_>, m: &n::Module) -> Result<()> {
    let host = m
        .functions
        .iter()
        .filter(|(h, _)| !source.owned(m.functions.get_span(*h)))
        .map(|(_, f)| f)
        .chain(m.entry_points.iter().map(|ep| &ep.function));
    for f in host {
        for (_, expr) in f.expressions.iter() {
            if let E::CallResult(callee) = *expr
                && source.owned(m.functions.get_span(callee))
                && let Some(name) = m.functions[callee].name.as_deref()
                && !matches!(
                    name,
                    "canvas_vertex" | "canvas_fragment" | "screen" | "surface" | "light"
                )
            {
                return Err(source.shadow(name, m.functions.get_span(callee)));
            }
        }
    }
    Ok(())
}

// Canvas has fixed, separately checked entry points. With the hook signatures
// and stage availability proven below, only a module-scope name can change
// what the appended stages resolve. Keep the full link (and its diagnostics)
// for any possible overlap. Naga may erase a type alias during lowering.
pub(super) fn canvas_bindings(
    source: &Source<'_>,
    m: &n::Module,
    info: &n::valid::ModuleInfo,
    suffix: &str,
) -> Option<u16> {
    let overlaps = |name: &str| suffix.contains(name);
    if source.shader.source.contains("alias")
        || m.constants
            .iter()
            .any(|(_, c)| c.name.as_deref().is_some_and(overlaps))
        || m.types.iter().any(|(h, t)| {
            source.owned(m.types.get_span(h)) && t.name.as_deref().is_some_and(overlaps)
        })
    {
        return None;
    }
    let mut mask = 0;
    for (h, f) in m.functions.iter() {
        let name = f.name.as_deref()?;
        if !matches!(name, "canvas_vertex" | "canvas_fragment") {
            if source.owned(m.functions.get_span(h)) && overlaps(name) {
                return None;
            }
            continue;
        }
        // Naga includes transitive calls. Neither default hook reads a texture.
        for (key, var) in m.global_variables.iter() {
            if let Some(binding) = var.binding
                && binding.group == 2
                && !info[h][key].is_empty()
            {
                mask |= 1 << binding.binding;
            }
        }
    }
    // The parameter accessors are in the original module too.
    check_linkage(source, m).ok()?;
    Some(mask)
}

pub(super) fn check(
    source: &mut Source<'_>,
    m: &n::Module,
    info: &n::valid::ModuleInfo,
) -> Result<Stages> {
    if let Some(ep) = m.entry_points.first() {
        return Err(source.entry_issue(
            "admission",
            n::Span::UNDEFINED,
            &ep.name,
            ep.stage,
            "remove the entry point and target attributes; AX supplies the stages",
        ));
    }
    source.table_bytes = m.functions.len().saturating_mul(size_of::<Work>());
    let problem = |span, name, why| source.issue("admission", span, name, why);
    for (h, _) in m.global_variables.iter() {
        let span = m.global_variables.get_span(h);
        if source.owned(span) {
            return Err(problem(
                span,
                "unknown",
                "remove module variables and bindings; declare parameters in the shader asset",
            ));
        }
    }
    if let Some((h, _)) = m.overrides.iter().next() {
        return Err(problem(
            m.overrides.get_span(h),
            "unknown",
            "use constants or typed parameters instead of pipeline overrides",
        ));
    }
    for (h, ty) in m.types.iter() {
        let span = m.types.get_span(h);
        if !source.owned(span) {
            continue;
        }
        if matches!(
            ty.inner,
            T::Atomic(_)
                | T::BindingArray { .. }
                | T::Pointer { .. }
                | T::Image { .. }
                | T::Sampler { .. }
        ) || matches!(&ty.inner, T::Struct { members, .. } if members.iter().any(|x| x.binding.is_some()))
        {
            return Err(problem(
                span,
                "unknown",
                "use plain numeric data without resource or stage attributes",
            ));
        }
    }
    // Validated Naga functions precede their callers. Charge the table
    // once and never recurse down the call graph or expand a loop.
    let _table = source
        .budgets
        .hold_temporary(source.table_bytes)
        .map_err(|_| source.memory_error())?;
    let mut costs = Vec::new();
    costs
        .try_reserve_exact(m.functions.len())
        .map_err(|_| source.memory_error())?;
    let mut stages = Stages::default();
    for (h, function) in m.functions.iter() {
        let span = m.functions.get_span(h);
        let name = function.name.as_deref().unwrap_or("helper");
        let reject = |at, why| problem(at, name, why);
        let price = Price {
            m,
            f: function,
            info: &info[h],
            costs: &costs,
        };
        let work = price
            .total()
            .map_err(|(at, why)| reject(if at.is_defined() { at } else { span }, why))?;
        costs.push(work);
        if !source.owned(span) {
            continue;
        }
        if function.diagnostic_filter_leaf.is_some()
            || function.arguments.iter().any(|a| {
                matches!(
                    m.types[a.ty].inner,
                    T::Pointer { .. } | T::Image { .. } | T::Sampler { .. }
                )
            })
        {
            return Err(reject(
                span,
                "pass plain values to helpers and keep WGSL diagnostics enabled",
            ));
        }
        // In Canvas and Screen a pre-existing helper named light stays a helper.
        let light = source.shader.domain == Domain::Surface && name == "light";
        if light
            || matches!(
                name,
                "canvas_vertex" | "canvas_fragment" | "surface" | "screen"
            )
        {
            let input = match (source.shader.domain, name) {
                (Domain::Canvas, "canvas_vertex" | "canvas_fragment") => "Canvas",
                (Domain::Screen, "screen") => "Screen",
                (Domain::Surface, "surface") => "Surface",
                (Domain::Surface, "light") => "Light",
                _ => {
                    return Err(reject(
                        span,
                        "use canvas_vertex or canvas_fragment in domain canvas, screen in domain screen, or surface and light in domain surface",
                    ));
                }
            };
            let vertex = name == "canvas_vertex";
            let interface = |ty| m.types[ty].name.as_deref() == Some(input);
            if !matches!(&function.arguments[..], [arg] if interface(arg.ty))
                || !function.result.as_ref().is_some_and(|ret| {
                    if vertex || name == "surface" {
                        interface(ret.ty)
                    } else {
                        m.types[ret.ty].inner
                            == (T::Vector {
                                size: if light {
                                    n::VectorSize::Tri
                                } else {
                                    n::VectorSize::Quad
                                },
                                scalar: n::Scalar::F32,
                            })
                    }
                })
            {
                return Err(reject(
                    span,
                    if vertex {
                        "use fn canvas_vertex(v: Canvas) -> Canvas"
                    } else if name == "surface" {
                        "use fn surface(v: Surface) -> Surface"
                    } else if light {
                        "use fn light(v: Light) -> vec3f"
                    } else if name == "screen" {
                        "use fn screen(v: Screen) -> vec4f"
                    } else {
                        "use fn canvas_fragment(v: Canvas) -> vec4f"
                    },
                ));
            }
            let required = if vertex {
                ShaderStages::VERTEX
            } else {
                ShaderStages::FRAGMENT
            };
            if !info[h].available_stages.contains(required) {
                return Err(reject(
                    span,
                    "this operation or helper is unavailable in this stage; use derivatives only in fragment hooks",
                ));
            }
            // The per-light loop can diverge inside a quad. Of the admitted
            // numeric expressions only derivatives require fragment execution.
            // Naga propagates this restriction through helper calls.
            if light && !info[h].available_stages.contains(ShaderStages::VERTEX) {
                return Err(reject(
                    span,
                    "use derivatives in surface, outside the per-light loop",
                ));
            }
        }
        for (key, expr) in function.expressions.iter() {
            if !matches!(
                expr,
                E::Literal(_)
                    | E::Constant(_)
                    | E::ZeroValue(_)
                    | E::Compose { .. }
                    | E::Access { .. }
                    | E::AccessIndex { .. }
                    | E::Splat { .. }
                    | E::Swizzle { .. }
                    | E::FunctionArgument(_)
                    | E::LocalVariable(_)
                    | E::Load { .. }
                    | E::Unary { .. }
                    | E::Binary { .. }
                    | E::Select { .. }
                    | E::Derivative { .. }
                    | E::Relational { .. }
                    | E::Math { .. }
                    | E::As { .. }
                    | E::Bitcast { .. }
                    | E::CallResult(_)
            ) {
                return Err(reject(
                    function.expressions.get_span(key),
                    "use typed parameter accessors for data and texture samples",
                ));
            }
        }
        stages.admit(source, name, span, work)?;
    }
    Ok(stages)
}

type Counter = Handle<n::LocalVariable>;
type Expr = Handle<E>;

// The guard must reload this scalar on every iteration. A comparison against
// an earlier value can stay true forever even when the loop increments i.
fn load(f: &n::Function, block: &n::Block, value: Expr) -> Option<Counter> {
    let E::Load { pointer } = f.expressions[value] else {
        return None;
    };
    let E::LocalVariable(i) = f.expressions[pointer] else {
        return None;
    };
    block
        .iter()
        .take_while(|s| matches!(s, S::Emit(_)))
        .any(|s| matches!(s, S::Emit(range) if range.clone().any(|key| key==value)))
        .then_some(i)
}

fn iterations(f: &n::Function, body: &n::Block, continuing: &n::Block) -> Option<(Counter, u32)> {
    let S::If {
        condition,
        accept,
        reject,
    } = body.iter().find(|s| !matches!(s, S::Emit(_)))?
    else {
        return None;
    };
    if !accept.is_empty() || !matches!(&reject[..], [S::Break]) {
        return None;
    }
    let E::Binary {
        op: Op::Less,
        left,
        right,
    } = f.expressions[*condition]
    else {
        return None;
    };
    let i = load(f, body, left)?;
    let E::Literal(n::Literal::U32(end)) = f.expressions[right] else {
        return None;
    };
    let mut steps = continuing.iter().filter(|s| !matches!(s, S::Emit(_)));
    let S::Store { pointer, value } = steps.next()? else {
        return None;
    };
    let E::Binary {
        op: Op::Add,
        left,
        right,
    } = f.expressions[*value]
    else {
        return None;
    };
    // Even from an unknown initial u32, i < end then i++ cannot overflow.
    (steps.next().is_none()
        && matches!(f.expressions[*pointer],E::LocalVariable(j) if i==j)
        && load(f, continuing, left)? == i
        && matches!(f.expressions[right], E::Literal(n::Literal::U32(1))))
    .then_some((i, end))
}

struct Price<'a> {
    m: &'a n::Module,
    f: &'a n::Function,
    info: &'a n::valid::FunctionInfo,
    costs: &'a [Work],
}

type Priced = std::result::Result<Work, (n::Span, &'static str)>;

impl Price<'_> {
    fn expression(&self, work: &mut Work, id: Expr) {
        let ty = self.info[id].ty.inner_with(&self.m.types);
        work.units(ty.size(self.m.to_ctx()));
        if matches!(
            self.f.expressions[id],
            E::ImageLoad { .. } | E::ImageSample { .. }
        ) {
            work.samples = work.samples.saturating_add(1);
        }
    }

    fn total(&self) -> Priced {
        let mut work = self.block(&self.f.body, &mut Vec::new())?;
        for (_, local) in self.f.local_variables.iter() {
            work.units(self.m.types[local.ty].inner.size(self.m.to_ctx()));
        }
        for (id, expr) in self.f.expressions.iter() {
            if expr.needs_pre_emit() {
                self.expression(&mut work, id);
            }
        }
        Ok(work)
    }

    fn block(&self, body: &n::Block, counters: &mut Vec<Counter>) -> Priced {
        let mut work = Work::default();
        for (statement, &span) in body.span_iter() {
            work.add(self.statement(statement, span, counters)?);
        }
        Ok(work)
    }

    fn statement(&self, statement: &S, span: n::Span, counters: &mut Vec<Counter>) -> Priced {
        let mut work = Work::default();
        if !matches!(statement, S::Emit(_)) {
            work.units(1);
        }
        match statement {
            S::Emit(range) => {
                for id in range.clone() {
                    self.expression(&mut work, id);
                }
            }
            S::Break | S::Continue | S::Return { .. } => {}
            S::Call { function, .. } => {
                work.add(
                    *self
                        .costs
                        .get(function.index())
                        .ok_or((span, "unknown helper cost"))?,
                );
            }
            S::Block(b) => work.add(self.block(b, counters)?),
            S::If { accept, reject, .. } => {
                work.add(self.block(accept, counters)?);
                work.add(self.block(reject, counters)?);
            }
            S::Switch { cases, .. } => {
                for case in cases {
                    work.add(self.block(&case.body, counters)?);
                }
            }
            S::Loop {
                body,
                continuing,
                break_if: None,
            } => {
                let Some((i, steps)) = iterations(self.f, body, continuing) else {
                    return Err((span, "use a bounded loop such as for (var i=0u; i<8u; i++)"));
                };
                if counters.contains(&i) {
                    return Err((span, "use a separate counter for each loop"));
                }
                counters.push(i);
                // Include the last guard evaluation. The guard is the first
                // non-Emit statement. Later code runs at most steps times.
                let mut guarded = false;
                for (s, loc) in body.span_iter() {
                    let bound = u64::from(steps) + u64::from(!guarded);
                    guarded |= !matches!(s, S::Emit(_));
                    let unit = self.statement(s, *loc, counters)?;
                    work.add(unit.times(bound));
                }
                counters.pop();
                work.add(self.block(continuing, counters)?.times(u64::from(steps)));
            }
            S::Store { pointer, .. } => {
                if matches!(self.f.expressions[*pointer],E::LocalVariable(i) if counters.contains(&i))
                {
                    return Err((span, "do not assign to a loop counter in its body"));
                }
            }
            _ => {
                return Err((
                    span,
                    "use only local assignments, bounded control flow and ordinary helper calls",
                ));
            }
        }
        Ok(work)
    }
}
