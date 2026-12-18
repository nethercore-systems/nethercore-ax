struct Directional { toward: vec3f, radiance: vec3f }
struct Frame {
    clip: mat4x4f, eye: vec3f, joints: u32, mode: u32,
    ambient: vec3f, count: u32, suns: array<Directional, 4>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> palettes: array<mat4x4f>;
struct Factors {
    opacity: f32, ao: f32, emission: f32, flags: u32,
    base: u32, orme: u32, normal: u32,
}
@group(0) @binding(2) var<storage, read> factors: array<Factors>;
@group(0) @binding(3) var images: texture_2d_array<f32>;
@group(0) @binding(4) var colors: texture_2d_array<f32>;
@group(0) @binding(5) var linear_repeat: sampler;
struct Surface {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f, @location(1) normal: vec3f,
    @location(2) @interpolate(flat) base_metal: vec4f,
    @location(3) @interpolate(flat) roughness: f32,
    @location(4) @interpolate(flat) specular: f32,
    @location(5) @interpolate(flat) instance: u32,
    @location(6) uv: vec2f, @location(7) tangent: vec4f, @location(8) color: vec4f,
    @location(9) @interpolate(flat) orientation: f32,
}
fn transform(p: vec3f, n: vec3f, offset_rough: vec4f, base_metal: vec4f, specular: f32, instance: u32) -> Surface {
    let world = p + offset_rough.xyz;
    return Surface(frame.clip * vec4f(world, 1), world, n, base_metal, offset_rough.w, specular,
                   instance, vec2f(0), vec4f(0), vec4f(1), 1);
}
struct Basis { @location(10) x: vec3f, @location(11) y: vec3f, @location(12) z: vec3f }
fn matrix(b: Basis) -> mat3x3f { return mat3x3f(b.x,b.y,b.z); }
@vertex fn vertex(b: Basis, @location(0) p: vec3f, @location(1) n: vec3f,
                  @location(2) offset_rough: vec4f, @location(3) base_metal: vec4f,
                  @location(6) specular: f32, @builtin(instance_index) instance: u32) -> Surface {
    return shaded(matrix(b)*p, matrix(b), n, vec4f(0), vec2f(0), vec4f(1), offset_rough, base_metal, specular, instance);
}
@vertex fn surface(b: Basis, @location(0) p: vec3f, @location(1) n: vec3f,
                   @location(2) offset_rough: vec4f, @location(3) base_metal: vec4f,
                   @location(6) specular: f32, @builtin(instance_index) instance: u32,
                   @location(7) uv: vec2f, @location(8) tangent: vec4f, @location(9) color: vec4f) -> Surface {
    return shaded(matrix(b)*p, matrix(b), n, tangent, uv, color, offset_rough, base_metal, specular, instance);
}
@vertex fn position_only(b: Basis, @location(0) p: vec3f, @location(2) offset_rough: vec4f,
                         @location(3) base_metal: vec4f, @location(6) specular: f32,
                         @builtin(instance_index) instance: u32) -> Surface {
    return transform(matrix(b)*p, vec3f(0), offset_rough, base_metal, specular, instance);
}
@vertex fn skinned(b: Basis, @location(0) p: vec3f, @location(2) offset_rough: vec4f,
                   @location(3) base_metal: vec4f, @location(4) joints: vec4u,
                   @location(6) specular: f32,
                   @location(5) weights: vec4f, @builtin(instance_index) instance: u32) -> Surface {
    let base = instance * frame.joints;
    var point = vec3f(0);
    for (var i = 0u; i < 4u; i++) {
        point += weights[i] * (palettes[base + joints[i]] * vec4f(p, 1)).xyz;
    }
    return transform(matrix(b)*point, vec3f(0), offset_rough, base_metal, specular, instance);
}
@vertex fn skinned_surface(b: Basis, @location(0) p: vec3f, @location(1) n: vec3f,
                           @location(2) offset_rough: vec4f, @location(3) base_metal: vec4f,
                           @location(4) joints: vec4u, @location(5) weights: vec4f,
                           @location(6) specular: f32, @builtin(instance_index) instance: u32,
                           @location(7) uv: vec2f, @location(8) tangent: vec4f, @location(9) color: vec4f) -> Surface {
    let base = instance * frame.joints;
    var point = vec3f(0);
    var linear = mat3x3f();
    for (var i = 0u; i < 4u; i++) {
        let m = palettes[base + joints[i]];
        point += weights[i] * (m * vec4f(p, 1)).xyz;
        linear += weights[i] * mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz);
    }
    return shaded(matrix(b)*point, matrix(b)*linear, n, tangent, uv, color, offset_rough, base_metal, specular, instance);
}
fn shaded(point: vec3f, linear: mat3x3f, n: vec3f, tangent: vec4f, uv: vec2f, color: vec4f,
          offset_rough: vec4f, base_metal: vec4f, specular: f32, instance: u32) -> Surface {
    // Inverse transpose up to positive scale. Bound the cross products and
    // carry reflections into both the normal and the tangent handedness.
    let peak = max(max(abs(linear[0]), abs(linear[1])), abs(linear[2]));
    let a = linear * (1 / max(max(peak.x, peak.y), max(peak.z, 1e-30)));
    let cofactor = mat3x3f(cross(a[1],a[2]), cross(a[2],a[0]), cross(a[0],a[1]));
    let orientation = sign(dot(a[0], cofactor[0]));
    let normal = orientation * (cofactor * n);
    let t = a * tangent.xyz;
    var s = transform(point, normal * inverseSqrt(max(dot(normal,normal), 1e-30)), offset_rough, base_metal, specular, instance);
    s.uv = uv; s.color = color;
    s.orientation = orientation;
    s.tangent = vec4f(t * inverseSqrt(max(dot(t,t), 1e-30)), tangent.w * orientation);
    return s;
}
fn overrides(s: Surface) -> Factors {
    if frame.mode == 2 { return factors[s.instance]; }
    return Factors(1, 1, 0, 0u, 0u, 0u, 0u);
}
@fragment fn fragment(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return shade(s, overrides(s), vec4f(1), vec4f(1), vec3f(0,0,1), front);
}
fn normal_map(c: vec3f) -> vec3f {
    // Reserve exact zero in the two lateral lanes for conventional flat maps.
    return vec3f(select(2*c.xy-1, vec2f(0), round(255*c.xy) == vec2f(128)), 2*c.z-1);
}
@fragment fn mapped(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let f = overrides(s);
    let size = textureDimensions(images);
    let xy = vec2i(min(vec2u(fract(s.uv)*vec2f(size)), size-1u));
    var rgba = vec4f(1);
    var orme = vec4f(1);
    var direction = vec3f(0,0,1);
    if f.base != 0u {
        let c = textureLoad(images, xy, f.base-1u, 0);
        let rgb = select(pow((c.rgb+0.055)/1.055, vec3f(2.4)), c.rgb/12.92, c.rgb <= vec3f(0.04045));
        rgba = vec4f(rgb, c.a);
    }
    if f.orme != 0u { orme = textureLoad(images, xy, f.orme-1u, 0); }
    if f.normal != 0u {
        direction = normal_map(textureLoad(images, xy, f.normal-1u, 0).rgb);
    }
    return shade(s, f, rgba, orme, direction, front);
}
@fragment fn filtered(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let f = overrides(s);
    var rgba = vec4f(1);
    var orme = vec4f(1);
    var direction = vec3f(0,0,1);
    if f.base != 0u { rgba = textureSampleLevel(colors, linear_repeat, s.uv, f.base-1u, 0); }
    if f.orme != 0u { orme = textureSampleLevel(images, linear_repeat, s.uv, f.orme-1u, 0); }
    if f.normal != 0u {
        direction = normal_map(textureSampleLevel(images, linear_repeat, s.uv, f.normal-1u, 0).rgb);
    }
    return shade(s, f, rgba, orme, direction, front);
}
fn shade(s: Surface, f: Factors, rgba: vec4f, orme: vec4f, direction: vec3f, front: bool) -> vec4f {
    let albedo = vec4f(s.base_metal.rgb, f.opacity) * rgba * select(vec4f(1), s.color, (f.flags & 1u) != 0u);
    let base = albedo.rgb;
    let m = s.base_metal.a * orme.b;
    // Position-only and posed reliefs use the deformed face, not a constant +Z.
    // Differentiate only first-order interpolants, before any divergent return.
    let face = cross(dpdy(s.world), dpdx(s.world));
    let length2 = dot(s.normal, s.normal);
    var unit = s.normal * inverseSqrt(max(length2, 1e-12));
    if f.normal != 0u {
        let projected = s.tangent.xyz - unit * dot(unit, s.tangent.xyz);
        let t2 = dot(projected, projected);
        if t2 >= 1e-12 && length2 >= 1e-12 {
            let t = projected * inverseSqrt(t2);
            let b = sign(s.tangent.w) * cross(unit, t);
            unit = normalize(mat3x3f(t,b,unit) * direction);
        }
    }
    // Mirroring the world also reverses winding. Reverse the fully mapped
    // normal on a two-sided back, and discard culled fragments before depth.
    let back = front == (s.orientation < 0);
    unit = select(unit, -unit, back && (f.flags & 4u) != 0u);
    let dx = dpdxFine(unit); let dy = dpdyFine(unit);
    if back && (f.flags & 2u) != 0u { discard; }
    if frame.mode == 0 || s.specular < 0 { return vec4f(s.base_metal.rgb, 1); }
    if albedo.a == 0 { discard; }
    let n = select(unit, face * inverseSqrt(max(dot(face,face), 1e-30)), length2 < 1e-12);
    // Orthographic rays are parallel even when the view rotates.
    let parallel = all(vec3f(frame.clip[0].w, frame.clip[1].w, frame.clip[2].w) == vec3f(0));
    let v = normalize(select(frame.eye - s.world, -transpose(frame.clip)[2].xyz, parallel));
    let nv = max(dot(n,v), 0.0001);
    let roughness = s.roughness * orme.g;
    let alpha = roughness * roughness;

    let variance = min(0.18, 0.5*(dot(dx,dx)+dot(dy,dy)));
    // Floor the filtered lobe, not the authored roughness. In alpha² units the floor is 0.08⁴.
    const min_a2 = 0.08 * 0.08 * 0.08 * 0.08;
    let a2 = clamp(alpha*alpha + variance, min_a2, 1.0);
    let f0 = mix(vec3f(0.04 * s.specular), base, m);
    var direct = vec3f(0);
    for (var i = 0u; i < frame.count; i++) {
        let sun = frame.suns[i];
        let l = sun.toward;
        let nl = clamp(dot(n,l), 0, 1);
        if nl == 0 { continue; }
        let h = (l + v) * inverseSqrt(max(dot(l+v, l+v), 1e-10));
        let nh = clamp(dot(n,h), 0, 1);
        let vh = clamp(dot(v,h), 0, 1);
        let tangent = cross(n,h);
        // Use 1 − nh² after clamping, but avoid cancellation near the mirror peak.
        let sin2 = select(1.0, dot(tangent,tangent), nh > 0.0);
        let d = max(sin2 + nh*nh*a2, min_a2);
        let distribution = a2 / (3.14159265*d*d);
        let visibility = 0.5 / max(nl*sqrt(a2+(1-a2)*nv*nv) + nv*sqrt(a2+(1-a2)*nl*nl), 1e-6);
        let fresnel = f0 + (1-f0)*pow(1-vh, 5);
        let diffuse = (1-fresnel)*(1-m)*base/3.14159265;
        direct += sun.radiance*nl*(diffuse + distribution*visibility*fresnel);
    }
    let emission = base * orme.a * f.emission;
    let ao = f.ao * orme.r;
    let indirect_diffuse = frame.ambient * (1-f0) * (1-m) * base;
    return vec4f(min(direct + emission + ao * indirect_diffuse, vec3f(65504)), albedo.a);
}
