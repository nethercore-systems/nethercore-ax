//! Inspect validated Naga IR. Only AX-generated accessors may touch bindings.
use super::{Domain, Result, Source, n};
use n::{
    BinaryOperator as Op, Expression as E, Handle, Statement as S, TypeInner as T,
    valid::ShaderStages,
};

pub(super) fn stage_name(stage: n::ShaderStage) -> &'static str {
    match stage {
        n::ShaderStage::Vertex => "vertex",
        n::ShaderStage::Fragment => "fragment",
        n::ShaderStage::Compute => "compute",
        _ => "module",
    }
}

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
                source.shadow_span(name).unwrap_or(span)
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
                && !matches!(name, "canvas_vertex" | "canvas_fragment")
            {
                return Err(source.shadow(name, m.functions.get_span(callee)));
            }
        }
    }
    Ok(())
}

pub(super) fn check(source: &Source<'_>, m: &n::Module, info: &n::valid::ModuleInfo) -> Result<()> {
    let problem = |span, name, why| source.issue("admission", span, name, why);
    if let Some(ep) = m.entry_points.first() {
        let span = ep
            .function
            .body
            .span_iter()
            .next()
            .map_or(n::Span::default(), |(_, s)| *s);
        let mut issue = problem(
            span,
            &ep.name,
            "remove the entry point and target attributes; AX supplies the stages",
        );
        issue.stage = stage_name(ep.stage);
        return Err(issue);
    }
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
    for (h, function) in m.functions.iter() {
        let span = m.functions.get_span(h);
        if !source.owned(span) {
            continue;
        }
        let name = function.name.as_deref().unwrap_or("helper");
        let reject = |at, why| problem(at, name, why);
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
        if matches!(
            name,
            "canvas_vertex" | "canvas_fragment" | "surface" | "screen"
        ) {
            if source.shader.domain != Domain::Canvas || !name.starts_with("canvas_") {
                return Err(reject(
                    span,
                    "only canvas_vertex and canvas_fragment hooks in domain canvas are available",
                ));
            }
            let vertex = name == "canvas_vertex";
            let canvas = |ty| m.types[ty].name.as_deref() == Some("Canvas");
            if !matches!(&function.arguments[..], [arg] if canvas(arg.ty))
                || !function.result.as_ref().is_some_and(|ret| {
                    if vertex {
                        canvas(ret.ty)
                    } else {
                        m.types[ret.ty].inner
                            == (T::Vector {
                                size: n::VectorSize::Quad,
                                scalar: n::Scalar::F32,
                            })
                    }
                })
            {
                return Err(reject(
                    span,
                    if vertex {
                        "use fn canvas_vertex(v: Canvas) -> Canvas"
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
        block(function, &function.body, &mut Vec::new())
            .map_err(|(span, why)| reject(span, why))?;
    }
    Ok(())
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

fn block(
    f: &n::Function,
    body: &n::Block,
    counters: &mut Vec<Counter>,
) -> std::result::Result<(), (n::Span, &'static str)> {
    for (statement, &span) in body.span_iter() {
        match statement {
            S::Emit(_) | S::Break | S::Continue | S::Return { .. } | S::Call { .. } => {}
            S::Block(b) => block(f, b, counters)?,
            S::If { accept, reject, .. } => {
                block(f, accept, counters)?;
                block(f, reject, counters)?;
            }
            S::Switch { cases, .. } => {
                for case in cases {
                    block(f, &case.body, counters)?;
                }
            }
            S::Loop {
                body,
                continuing,
                break_if: None,
            } => {
                let Some((i, _)) = iterations(f, body, continuing) else {
                    return Err((span, "use a bounded loop such as for (var i=0u; i<8u; i++)"));
                };
                if counters.contains(&i) {
                    return Err((span, "use a separate counter for each loop"));
                }
                counters.push(i);
                block(f, body, counters)?;
                counters.pop();
            }
            S::Store { pointer, .. } => {
                if matches!(f.expressions[*pointer],E::LocalVariable(i) if counters.contains(&i)) {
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
    }
    Ok(())
}
