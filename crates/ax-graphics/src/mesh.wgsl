struct Frame { clip: mat4x4f, eye: vec4f, light: vec4f }
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> palettes: array<mat4x4f>;
struct Surface {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f, @location(1) normal: vec3f,
    @location(2) @interpolate(flat) base_metal: vec4f,
    @location(3) @interpolate(flat) roughness: f32,
    @location(4) @interpolate(flat) specular: f32,
}
fn transform(p: vec3f, n: vec3f, offset_rough: vec4f, base_metal: vec4f, specular: f32) -> Surface {
    let world = p + offset_rough.xyz;
    return Surface(frame.clip * vec4f(world, 1), world, n, base_metal, offset_rough.w, specular);
}
@vertex fn vertex(@location(0) p: vec3f, @location(1) n: vec3f,
                  @location(2) offset_rough: vec4f, @location(3) base_metal: vec4f,
                  @location(6) specular: f32) -> Surface {
    return transform(p, n, offset_rough, base_metal, specular);
}
@vertex fn position_only(@location(0) p: vec3f, @location(2) offset_rough: vec4f,
                         @location(3) base_metal: vec4f, @location(6) specular: f32) -> Surface {
    return transform(p, vec3f(0), offset_rough, base_metal, specular);
}
@vertex fn skinned(@location(0) p: vec3f, @location(2) offset_rough: vec4f,
                   @location(3) base_metal: vec4f, @location(4) joints: vec4u,
                   @location(6) specular: f32,
                   @location(5) weights: vec4f, @builtin(instance_index) instance: u32) -> Surface {
    let base = instance * u32(frame.eye.w);
    var point = vec3f(0);
    for (var i = 0u; i < 4u; i++) {
        point += weights[i] * (palettes[base + joints[i]] * vec4f(p, 1)).xyz;
    }
    return transform(point, vec3f(0), offset_rough, base_metal, specular);
}
@fragment fn fragment(s: Surface) -> @location(0) vec4f {
    let base = s.base_metal.rgb;
    let m = s.base_metal.a;
    // Position-only and posed reliefs use the deformed face, not a constant +Z.
    // Differentiate only first-order interpolants, before any divergent return.
    let face = cross(dpdy(s.world), dpdx(s.world));
    let length2 = dot(s.normal, s.normal);
    let unit = s.normal * inverseSqrt(max(length2, 1e-12));
    let dx = dpdxFine(unit); let dy = dpdyFine(unit);
    if frame.light.w == 0 || s.specular < 0 { return vec4f(base, 1); }
    let n = select(unit, face * inverseSqrt(max(dot(face,face), 1e-30)), length2 < 1e-12);
    // Parallel rays for the Player's axis-aligned orthographic camera.
    let parallel = all(vec3f(frame.clip[0].w, frame.clip[1].w, frame.clip[2].w) == vec3f(0));
    let v = normalize(select(frame.eye.xyz - s.world, vec3f(0,0,1), parallel));
    let l = frame.light.xyz;
    let h = (l + v) * inverseSqrt(max(dot(l+v, l+v), 1e-10));
    let nv = max(dot(n,v), 0.0001);
    let nl = clamp(dot(n,l), 0, 1);
    let nh = clamp(dot(n,h), 0, 1);
    let vh = clamp(dot(v,h), 0, 1);
    let alpha = s.roughness * s.roughness;

    let variance = min(0.18, 0.5*(dot(dx,dx)+dot(dy,dy)));
    // Floor the filtered lobe, not the authored roughness. In alpha² units the floor is 0.08⁴.
    const min_a2 = 0.08 * 0.08 * 0.08 * 0.08;
    let a2 = clamp(alpha*alpha + variance, min_a2, 1.0);
    let tangent = cross(n,h);
    // Use 1 − nh² after clamping, but avoid cancellation near the mirror peak.
    let sin2 = select(1.0, dot(tangent,tangent), nh > 0.0);
    let d = max(sin2 + nh*nh*a2, min_a2);
    let distribution = a2 / (3.14159265*d*d);
    let visibility = 0.5 / max(nl*sqrt(a2+(1-a2)*nv*nv) + nv*sqrt(a2+(1-a2)*nl*nl), 1e-6);
    let f0 = mix(vec3f(0.04 * s.specular), base, m);
    let fresnel = f0 + (1-f0)*pow(1-vh, 5);
    let diffuse = (1-fresnel)*(1-m)*base/3.14159265;
    let direct = 3.5*nl*(diffuse + distribution*visibility*fresnel);
    return vec4f(min(direct, vec3f(65504)), 1);
}
