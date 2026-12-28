struct Directional { toward: vec3f, radiance: vec3f }
struct Frame {
    clip: mat4x4f, eye: vec3f, joints: u32, mode: u32, local_words: u32, shadow_start: u32, viewport: u32,
    fog_range: vec2f, sky_rotation: vec2f, ambient: vec3f, count: u32,
    sky_rgb: vec3f, sky_fog: u32, suns: array<Directional, 4>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> palettes: array<mat4x4f>;
struct Factors {
    opacity: f32, ao: f32, glow: f32, flags: u32,
    base: u32, orm: u32, normal: u32, emissive: u32, light: vec3f,
}
// Each role can bind the shared array or its own native-sized texture.
@group(0) @binding(2) var base_map: texture_2d_array<f32>;
@group(0) @binding(3) var orm_map: texture_2d_array<f32>;
@group(0) @binding(4) var repeat_sampler: sampler;
// Header, 16 columns, 9 rows, 24 depth slices, then three vec4s per light.
@group(0) @binding(5) var<storage, read> grid: array<vec4u>;
@group(0) @binding(6) var shadow_maps: texture_depth_2d_array;
@group(0) @binding(7) var shadow_compare: sampler_comparison;
@group(0) @binding(8) var sky: texture_cube<f32>;
@group(0) @binding(9) var sky_sampler: sampler;
@group(0) @binding(10) var backdrop: texture_2d<f32>;
struct UvTransform { u: vec4f, v: vec4f }
struct MaterialUniform {
    base: UvTransform, orm: UvTransform, normal: UvTransform,
    emissive: UvTransform, glass: UvTransform, occlusion: UvTransform,
    tint: UvTransform, strength: UvTransform,
    specular: vec4f, specular_maps: vec2u,
    normal_scale: f32, occlusion_strength: f32,
}
@group(0) @binding(11) var<uniform> material: MaterialUniform;
@group(0) @binding(12) var glass_map: texture_2d_array<f32>;
@group(0) @binding(13) var normal_texture: texture_2d_array<f32>;
@group(0) @binding(14) var emission_map: texture_2d_array<f32>;
@group(0) @binding(15) var occlusion_map: texture_2d_array<f32>;
@group(0) @binding(16) var tint_map: texture_2d_array<f32>;
@group(0) @binding(17) var strength_map: texture_2d_array<f32>;
struct Settings {
    specular: vec4f, maps: vec2u,
    normal_scale: f32, occlusion_strength: f32,
}
const default_settings = Settings(vec4f(1), vec2u(0), 1, 1);

fn settings(s: Surface) -> Settings {
    if (s.flags_emissive.x & 32u) == 0u { return default_settings; }
    return Settings(material.specular, material.specular_maps,
                    material.normal_scale, material.occlusion_strength);
}

// Rotate the world ray into the space of the selected cube. A positive
// world yaw turns a feature on +Z toward +X.
fn environment(ray: vec3f, level: f32) -> vec3f {
    let s = frame.sky_rotation.x;
    let c = frame.sky_rotation.y;
    let d = vec3f(c*ray.x - s*ray.z, ray.y, s*ray.x + c*ray.z);
    return textureSampleLevel(sky, sky_sampler, d, level).rgb * frame.sky_rgb;
}

struct SkyVertex { @builtin(position) clip: vec4f, @location(0) ray: vec3f }

@vertex fn sky_vertex(@builtin(vertex_index) i: u32) -> SkyVertex {
    let xy = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    // AX cameras have centered projections. Use the scaled basis rows,
    // ignoring translation. Orthographic rays share one forward direction.
    let m = transpose(frame.clip);
    var ray = m[3].xyz;
    if all(ray == vec3f(0)) {
        ray = m[2].xyz;
    } else {
        let right = m[0].xyz;
        let up = m[1].xyz;
        ray += right * (xy.x / dot(right, right)) + up * (xy.y / dot(up, up));
    }
    return SkyVertex(vec4f(xy, 1, 1), ray);
}

@fragment fn sky_background(s: SkyVertex) -> @location(0) vec4f {
    return vec4f(environment(s.ray, 0.0), 1);
}

// AX mixes dielectric and metallic reflectance. Only the dielectric
// contribution uses its peak channel to attenuate the underlying paint.
struct Fresnel { f0: vec3f, attenuation: vec3f, f90: f32 }

// Analytic split-sum BRDF fit (Karis, Physically Based Shading on Mobile).
fn reflected_fraction(f0: vec3f, f90: f32, rough: f32, nv: f32) -> vec3f {
    let edge = min((1.0 - rough) * (1.0 - rough), exp2(-9.28 * nv));
    let grazing = 1.04 * (edge * (1.0 - rough) + 0.0425 - 0.0275 * rough);
    let scale = 1.04 - 0.572 * rough - grazing;
    let bias = grazing + 0.022 * rough - 0.04;
    return max(vec3f(0), f0 * scale + f90 * bias);
}

struct Instance {
    @location(2) offset_rough: vec4f, @location(3) base_metal: vec4f, @location(6) specular: f32,
    @location(10) x: vec3f, @location(11) y: vec3f, @location(12) z: vec3f,
    @location(13) factors: vec4f, @location(14) maps: vec4u, @location(15) flags_emissive: vec4u,
}
fn matrix(b: Instance) -> mat3x3f { return mat3x3f(b.x,b.y,b.z); }
struct Surface {
    @builtin(position) clip: vec4f,
    // Interpolate before adding the instance translation. Subtract the
    // same origin in both passes, even far from the world origin.
    @location(0) point: vec3f, @location(1) normal: vec3f,
    @location(2) @interpolate(flat) base_metal: vec4f,
    @location(3) @interpolate(flat) roughness: f32,
    @location(4) @interpolate(flat) specular: f32,
    @location(5) @interpolate(flat) factors: vec4f,
    @location(10) @interpolate(flat) maps: vec4u,
    @location(11) @interpolate(flat) flags_emissive: vec4u,
    @location(6) uv: vec2f, @location(7) tangent: vec4f, @location(8) color: vec4f,
    @location(9) @interpolate(flat) offset_sign: vec4f,
}
override casting: bool = false;
fn transform(p: vec3f, n: vec3f, d: Instance) -> Surface {
    let offset = d.offset_rough.xyz;
    let position = p + select(offset, offset - frame.eye, casting);
    return Surface(frame.clip * vec4f(position, 1), p, n, d.base_metal, d.offset_rough.w, d.specular,
                   d.factors, d.maps, d.flags_emissive, vec2f(0), vec4f(0), vec4f(1), vec4f(offset, 1));
}
@vertex fn vertex(d: Instance, @location(0) p: vec3f, @location(1) n: vec3f) -> Surface {
    return shaded(matrix(d)*p, matrix(d), n, vec4f(0), vec2f(0), vec4f(1), d);
}
@vertex fn surface(d: Instance, @location(0) p: vec3f, @location(1) n: vec3f,
                   @location(7) uv: vec2f, @location(8) tangent: vec4f, @location(9) color: vec4f) -> Surface {
    return shaded(matrix(d)*p, matrix(d), n, tangent, uv, color, d);
}
@vertex fn position_only(d: Instance, @location(0) p: vec3f) -> Surface {
    return transform(matrix(d)*p, vec3f(0), d);
}
@vertex fn skinned(d: Instance, @location(0) p: vec3f, @location(4) joints: vec4u,
                   @location(5) weights: vec4f, @builtin(instance_index) instance: u32) -> Surface {
    let base = instance * frame.joints;
    var point = vec3f(0);
    for (var i = 0u; i < 4u; i++) {
        point += weights[i] * (palettes[base + joints[i]] * vec4f(p, 1)).xyz;
    }
    return transform(matrix(d)*point, vec3f(0), d);
}
@vertex fn skinned_surface(d: Instance, @location(0) p: vec3f, @location(1) n: vec3f,
                           @location(4) joints: vec4u, @location(5) weights: vec4f,
                           @builtin(instance_index) instance: u32,
                           @location(7) uv: vec2f, @location(8) tangent: vec4f, @location(9) color: vec4f) -> Surface {
    let base = instance * frame.joints;
    var point = vec3f(0);
    var linear = mat3x3f();
    for (var i = 0u; i < 4u; i++) {
        let m = palettes[base + joints[i]];
        point += weights[i] * (m * vec4f(p, 1)).xyz;
        linear += weights[i] * mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz);
    }
    return shaded(matrix(d)*point, matrix(d)*linear, n, tangent, uv, color, d);
}
fn shaded(point: vec3f, linear: mat3x3f, n: vec3f, tangent: vec4f, uv: vec2f, color: vec4f,
          d: Instance) -> Surface {
    // Inverse transpose up to positive scale. Bound the cross products and
    // carry reflections into both the normal and the tangent handedness.
    let peak = max(max(abs(linear[0]), abs(linear[1])), abs(linear[2]));
    let a = linear * (1 / max(max(peak.x, peak.y), max(peak.z, 1e-30)));
    let cofactor = mat3x3f(cross(a[1],a[2]), cross(a[2],a[0]), cross(a[0],a[1]));
    let orientation = sign(dot(a[0], cofactor[0]));
    let normal = orientation * (cofactor * n);
    let t = a * tangent.xyz;
    var s = transform(point, normal * inverseSqrt(max(dot(normal,normal), 1e-30)), d);
    s.uv = uv; s.color = color;
    s.offset_sign.w = orientation;
    s.tangent = vec4f(t * inverseSqrt(max(dot(t,t), 1e-30)), tangent.w * orientation);
    return s;
}
// Surface packs four layer IDs and a pixel rectangle into one attribute.
fn halves(word: u32) -> vec2u { return vec2u(word & 65535u, word >> 16u); }
fn overrides(s: Surface) -> Factors {
    // Quad helpers need the same normal map across triangle edges.
    // Flat instance inputs avoid a per-fragment storage read for these lanes.
    if frame.mode == 2 {
        let ids = vec4u(halves(s.maps.x), halves(s.maps.y));
        return Factors(s.factors.x, s.factors.y, s.factors.z, s.flags_emissive.x,
                       ids.x, ids.y, ids.z, ids.w, bitcast<vec3f>(s.flags_emissive.yzw));
    }
    return Factors(1, 1, 0, 0u, 0u, 0u, 0u, 0u, vec3f(0));
}
fn geometric_normal(n: vec3f) -> vec3f {
    return n * inverseSqrt(max(dot(n, n), 1e-12));
}
@fragment fn fragment(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let f = overrides(s);
    return shade(s, f, vec4f(1), vec3f(1), geometric_normal(s.normal), f.light, transmission(f), default_settings, front);
}
@fragment fn authored_solid(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let f = overrides(s);
    return shade(s, f, vec4f(1), vec3f(1), geometric_normal(s.normal), f.light, transmission(f), settings(s), front);
}
fn normal_map(c: vec3f) -> vec3f {
    // Reserve exact zero in the two lateral lanes for conventional flat maps.
    return vec3f(select(2*c.xy-1, vec2f(0), round(255*c.xy) == vec2f(128)), 2*c.z-1);
}
// Thin glass uses linear red, including when it shares the color layer.
// One choice per installed layout. Color overrides can turn glass off.
override allows_transmission: bool = true;
fn transmission(f: Factors) -> f32 {
    return select(0., unpack2x16unorm(f.flags).y, allows_transmission);
}
fn transmission_map(f: Factors) -> u32 { return (f.flags >> 8u) & 15u; }
fn image_uv(s: Surface, rect: bool) -> vec2f {
    if !rect { return s.uv; }
    let origin = vec2f(halves(s.maps.z));
    let extent = vec2f(halves(s.maps.w));
    // Clamp in pixels. Each selected map normalizes by its own size.
    return origin + clamp(s.uv * extent, vec2f(0.5), extent - 0.5);
}
// Take derivatives before branching on a material's active maps. The
// hardware chooses the min or mag filter even with a single image level.
struct Sampling { uv: vec2f, dx: vec2f, dy: vec2f, rect: bool }
fn sampling(s: Surface) -> Sampling {
    let rect = frame.mode == 2 && s.maps.w != 0u;
    let uv = image_uv(s, rect);
    return Sampling(uv, dpdx(uv), dpdy(uv), rect);
}
struct Coordinates {
    base: Sampling, orm: Sampling, normal: Sampling,
    emissive: Sampling, glass: Sampling, occlusion: Sampling,
    tint: Sampling, strength: Sampling,
    shared_color: bool, shared_orm: bool, shared_tint: bool, shared_specular: bool,
}
fn common_uv(p: Sampling) -> Coordinates {
    return Coordinates(p, p, p, p, p, p, p, p, true, true, true, true);
}
fn same_uv(a: UvTransform, b: UvTransform) -> bool {
    return all(a.u == b.u) && all(a.v == b.v);
}
fn remap(p: Sampling, m: UvTransform) -> Sampling {
    let linear = transpose(mat2x2f(m.u.xy, m.v.xy));
    return Sampling(linear * p.uv + vec2f(m.u.z, m.v.z), linear * p.dx, linear * p.dy, false);
}
fn authored(s: Surface) -> Coordinates {
    let p = sampling(s);
    // Game replacement finishes and pixel rectangles select their own UVs.
    if (s.flags_emissive.x & 32u) == 0u || s.maps.w != 0u { return common_uv(p); }
    return Coordinates(remap(p, material.base), remap(p, material.orm),
                       remap(p, material.normal), remap(p, material.emissive),
                       remap(p, material.glass), remap(p, material.occlusion),
                       remap(p, material.tint), remap(p, material.strength),
                       same_uv(material.base, material.emissive),
                       same_uv(material.orm, material.occlusion),
                       same_uv(material.base, material.tint),
                       same_uv(material.tint, material.strength));
}
fn sample_layer(tex: texture_2d_array<f32>, layer: u32, p: Sampling) -> vec4f {
    let index = select(layer-1u, 0u, textureNumLayers(tex) == 1u);
    if p.rect {
        let size = vec2f(textureDimensions(tex));
        return textureSampleGrad(tex, repeat_sampler, p.uv / size, index, p.dx / size, p.dy / size);
    }
    return textureSampleGrad(tex, repeat_sampler, p.uv, index, p.dx, p.dy);
}
fn sample_color(tex: texture_2d_array<f32>, layer: u32, p: Sampling, nearest: bool) -> vec4f {
    let c = sample_layer(tex, layer, p);
    if !nearest { return c; }
    // A point sample can use the exact sRGB transfer. Some drivers'
    // sRGB texture views approximate it enough to alter lit HDR values.
    let rgb = select(pow((c.rgb+0.055)/1.055, vec3f(2.4)), c.rgb/12.92, c.rgb <= vec3f(0.04045));
    return vec4f(rgb, c.a);
}
fn base_sample(f: Factors, p: Sampling, nearest: bool) -> vec4f {
    if f.base != 0u { return sample_color(base_map, f.base, p, nearest); }
    return vec4f(1);
}
fn transmission_sample(f: Factors, p: Sampling) -> f32 {
    if !allows_transmission { return 0.; }
    let layer = transmission_map(f);
    if layer == 0u { return transmission(f); }
    return transmission(f) * sample_layer(glass_map, layer, p).r;
}
@fragment fn nearest(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return mapped_surface(s, front, true, common_uv(sampling(s)), default_settings);
}
@fragment fn mapped(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return mapped_surface(s, front, false, common_uv(sampling(s)), default_settings);
}
@fragment fn nearest_uv(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return mapped_surface(s, front, true, authored(s), settings(s));
}
@fragment fn mapped_uv(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return mapped_surface(s, front, false, authored(s), settings(s));
}
fn mapped_surface(s: Surface, front: bool, nearest: bool, p: Coordinates, authored_maps: Settings) -> vec4f {
    let f = overrides(s);
    let rgba = base_sample(f, p.base, nearest);
    var orm = vec3f(1);
    var light = f.light;
    var normal = geometric_normal(s.normal);
    if f.emissive != 0u {
        if f.emissive == f.base && p.shared_color { light *= rgba.rgb; }
        else { light *= sample_color(emission_map, f.emissive, p.emissive, nearest).rgb; }
    }
    if f.orm != 0u {
        orm = sample_layer(orm_map, f.orm, p.orm).rgb;
        let ao = (f.flags >> 12u) & 15u;
        if ao != 0u { orm.r = sample_layer(occlusion_map, ao, p.occlusion).r; }
        else if !p.shared_orm { orm.r = sample_layer(orm_map, f.orm, p.occlusion).r; }
        orm.r = mix(1.0, orm.r, authored_maps.occlusion_strength);
    }
    if f.normal != 0u {
        let decoded = normal_map(sample_layer(normal_texture, f.normal, p.normal).rgb);
        // Scale tangent-space XY after filtering. Normalization in the
        // tangent basis cancels the common divisor for large magnitudes.
        let scale = authored_maps.normal_scale;
        let divisor = max(1.0, abs(scale));
        let mapped = decoded * vec3f(scale / divisor, scale / divisor, 1 / divisor);
        // A flat texel stays flat even if its rescaled Z underflows.
        let direction = select(vec3f(0,0,1), mapped, scale != 0.0 && dot(mapped, mapped) > 0.0);
        let projected = s.tangent.xyz - normal * dot(normal, s.tangent.xyz);
        let t2 = dot(projected, projected);
        if t2 >= 1e-12 && dot(s.normal, s.normal) >= 1e-12 {
            let t = projected * inverseSqrt(t2);
            let b = sign(s.tangent.w) * cross(normal, t);
            normal = normalize(mat3x3f(t,b,normal) * direction);
        }
    }
    var spec = authored_maps;
    let ids = spec.maps;
    var tint = vec4f(1);
    if ids.x != 0u {
        if ids.x == f.base && p.shared_tint { tint = rgba; }
        else { tint = sample_color(tint_map, ids.x, p.tint, nearest); }
    }
    var strength = 1.0;
    if ids.y != 0u {
        if ids.y == ids.x && p.shared_specular { strength = tint.a; }
        else { strength = sample_layer(strength_map, ids.y, p.strength).a; }
    }
    spec.specular *= vec4f(tint.rgb, strength);
    return shade(s, f, rgba, orm, normal, light, transmission_sample(f, p.glass), spec, front);
}

fn coverage(s: Surface, f: Factors, sampled: f32, back: bool) -> f32 {
    // A culled face has zero coverage in both passes. Keep one discard per
    // fragment entry so FXC can compile textured materials on DX12.
    if back && (f.flags & 2u) != 0u { return 0; }
    if frame.mode == 0 || s.specular < 0 { return 1; }
    // VERTEX_COLOR still tints RGB. For OPAQUE_VERTICES use the known
    // alpha even at grazing angles and exact cutout thresholds.
    let vertex_alpha = (f.flags & (1u | 128u)) == 1u;
    let a = f.opacity * sampled * select(1., s.color.a, vertex_alpha);
    // glTF MASK includes equality, even at a zero cutoff.
    return select(a, step(s.factors.w, a), (f.flags & 8u) != 0u);
}

// Use the color pass vertex entries and coverage, without any BRDF work.
// Binary shadows cannot represent colored transmission. Only opaque,
// non-transmitting samples (including full metal) write shadow depth.
fn cast_depth(s: Surface, f: Factors, alpha: f32, through: f32, front: bool) {
    if (f.flags & 16u) != 0u || through > 0 || coverage(s, f, alpha, front == (s.offset_sign.w < 0)) < 1 { discard; }
}
@fragment fn cast_solid(s: Surface, @builtin(front_facing) front: bool) {
    let f = overrides(s);
    cast_depth(s, f, 1, transmission(f) * (1-s.base_metal.a), front);
}
@fragment fn cast_mapped(s: Surface, @builtin(front_facing) front: bool) {
    cast_maps(s, front, common_uv(sampling(s)));
}
@fragment fn cast_uv(s: Surface, @builtin(front_facing) front: bool) {
    cast_maps(s, front, authored(s));
}
fn cast_maps(s: Surface, front: bool, p: Coordinates) {
    let f = overrides(s);
    let weight = transmission_sample(f, p.glass);
    var metal = s.base_metal.a;
    if weight > 0 && f.orm != 0u { metal *= sample_layer(orm_map, f.orm, p.orm).b; }
    cast_depth(s, f, base_sample(f, p.base, false).a, weight * (1-metal), front);
}

fn visibility(position: vec3f, key: u32) -> f32 {
    if frame.shadow_start == 0u { return 1; }
    let match_key = grid[frame.shadow_start - 1u] == vec4u(key);
    if !any(match_key) { return 1; }
    let layer = dot(select(vec4u(0), vec4u(0,1,2,3), match_key), vec4u(1));
    let at = frame.shadow_start + 4u * layer;
    // Multiply directly to avoid a second live matrix in each light loop.
    let clip = mat4x4f(bitcast<vec4f>(grid[at]), bitcast<vec4f>(grid[at+1u]),
                       bitcast<vec4f>(grid[at+2u]), bitcast<vec4f>(grid[at+3u])) * vec4f(position, 1);
    if clip.w <= 0 || clip.z < 0 || any(abs(clip.xy) > clip.ww) { return 1; }
    let uv = clip.xy / clip.w * vec2f(0.5,-0.5) + 0.5;
    // A receiver beyond the last directional caster still sees that
    // caster. Empty texels clear to 1 and pass the less-equal comparison.
    return textureSampleCompareLevel(shadow_maps, shadow_compare, uv, i32(layer), min(clip.z/clip.w, 1.0));
}

const min_a2 = 0.08 * 0.08 * 0.08 * 0.08;
struct Brdf {
    n: vec3f, v: vec3f, nv: f32, base: vec3f, m: f32, a2: f32, reflection: Fresnel,
}
fn direct_light(b: Brdf, l: vec3f, radiance: vec3f) -> vec3f {
    let n = b.n; let v = b.v; let nv = b.nv;
    let base = b.base; let m = b.m; let a2 = b.a2; let f = b.reflection;
    let nl = clamp(dot(n,l), 0, 1);
    if nl == 0 { return vec3f(0); }
    let h = (l + v) * inverseSqrt(max(dot(l+v, l+v), 1e-10));
    let nh = clamp(dot(n,h), 0, 1);
    let vh = clamp(dot(v,h), 0, 1);
    let tangent = cross(n,h);
    // Use 1 − nh² after clamping, but avoid cancellation near the mirror peak.
    let sin2 = select(1.0, dot(tangent,tangent), nh > 0.0);
    let d = max(sin2 + nh*nh*a2, min_a2);
    let distribution = a2 / (3.14159265*d*d);
    let visibility = 0.5 / max(nl*sqrt(a2+(1-a2)*nv*nv) + nv*sqrt(a2+(1-a2)*nl*nl), 1e-6);
    let edge = pow(1-vh, 5);
    let fresnel = f.f0 + (f.f90-f.f0)*edge;
    let reflected = f.attenuation + (f.f90-f.attenuation)*edge;
    let diffuse = (1-reflected)*(1-m)*base/3.14159265;
    return radiance*nl*(diffuse + distribution*visibility*fresnel);
}
fn local_light(b: Brdf, s: Surface, index: u32) -> vec3f {
    let offset = 50u + 3u * index;
    let source = bitcast<vec4f>(grid[offset]);
    // Keep the two large translations in the same subtraction. With
    // plain subtraction RTX Vulkan can round offset + point first,
    // enough to shadow a 55 mm block with its own front face.
    let delta = fma(vec3f(-1), s.point, source.xyz - s.offset_sign.xyz);
    let d2 = dot(delta, delta);
    if d2 == 0 || d2 >= source.w * source.w { return vec3f(0); }
    let l = delta * inverseSqrt(d2);
    let ratio2 = d2 / source.w / source.w;
    var falloff = max(1.0 - ratio2 * ratio2, 0.0) / max(d2, 1e-6);
    let power = bitcast<vec4f>(grid[offset+1u]);
    if power.w >= 0.0 {
        let cone = bitcast<vec4f>(grid[offset+2u]);
        // Cosine interpolation via the squared chord from -L to the axis.
        let chord = l + cone.xyz;
        let angle = dot(chord, chord);
        if angle >= power.w { return vec3f(0); }
        if angle > cone.w {
            let edge = (power.w - angle) / (power.w - cone.w);
            falloff *= edge * edge;
        }
    }
    return visibility(-delta, 5u + index) * direct_light(b, l, power.rgb * falloff);
}
// Thin, parallel-sided glass has no displacement. Filter the same view's
// linear scene before exposure. Clamp samples to the active rectangle.
fn behind(pixel: vec2f, alpha: f32) -> vec3f {
    let extent = vec2f(halves(frame.viewport));
    let radius = min(4., alpha * extent.y / 540.);
    if radius < 0.001 { return textureLoad(backdrop, vec2i(pixel), 0).rgb; }
    let size = vec2f(textureDimensions(backdrop));
    // A radius up to four needs one or two bilinear pairs per side.
    // Walk the same 3x3 or 5x5 taps in row order without nested loops.
    let pairs = select(1, 2, radius > 2.);
    let taps = select(9, 25, radius > 2.);
    var sum = vec4f(0);
    var ij = vec2i(-pairs);
    for (var i = 0; i < taps; i++) {
        let x = vec2f(2*abs(ij)-1);
        let first = radius-(x-1);
        let second = max(vec2f(0), radius-x);
        let total = first + second;
        // The center has zero offset and a single unpaired weight.
        let offset = sign(vec2f(ij)) * (x + second/total);
        let weight = select(total, vec2f(1+radius), ij == vec2i(0));
        let p = clamp(pixel + offset, vec2f(0.5), extent-0.5);
        let color = textureSampleLevel(backdrop, sky_sampler, p/size, 0).rgb;
        sum += weight.x * weight.y * vec4f(color, 1);
        ij.x++;
        if ij.x > pairs { ij = vec2i(-pairs, ij.y + 1); }
    }
    return sum.rgb / sum.a;
}

fn shade(s: Surface, f: Factors, rgba: vec4f, orm: vec3f, normal: vec3f, light: vec3f, weight: f32, spec: Settings, front: bool) -> vec4f {
    let base = s.base_metal.rgb * rgba.rgb * select(vec3f(1), s.color.rgb, (f.flags & 1u) != 0u);
    let m = s.base_metal.a * orm.b;
    // Position-only and posed reliefs use the deformed face, not a constant +Z.
    // Differentiate only first-order interpolants, before any divergent return.
    let face = cross(dpdy(s.point), dpdx(s.point));
    let length2 = dot(s.normal, s.normal);
    // Mirroring the world also reverses winding. Reverse the fully mapped
    // normal on a two-sided back, and discard culled fragments before depth.
    let back = front == (s.offset_sign.w < 0);
    let unit = select(normal, -normal, back && (f.flags & 4u) != 0u);
    let dx = dpdxFine(unit); let dy = dpdyFine(unit);
    let opacity = coverage(s, f, rgba.a, back);
    if opacity == 0 { discard; }
    let flat = frame.mode == 0 || s.specular < 0;
    let unlit = flat || (f.flags & 64u) != 0u;
    let fog = frame.fog_range.y != 0.0;
    // Clear unlit surfaces need neither the eye ray nor lighting.
    let parallel = all(vec3f(frame.clip[0].w, frame.clip[1].w, frame.clip[2].w) == vec3f(0));
    var v: vec3f;
    var air: vec3f;
    var amount = 0.;
    if !unlit || fog {
        // Orthographic rays start on the eye plane, perspective rays at the eye.
        let to_eye = (frame.eye - s.offset_sign.xyz) - s.point;
        var ray = select(to_eye, -transpose(frame.clip)[2].xyz, parallel);
        if fog {
            // Distant orthographic far planes can underflow the squared length.
            let a = abs(ray);
            ray /= max(max(a.x, a.y), a.z);
        }
        v = normalize(ray);
        if fog {
            let start = frame.fog_range.x;
            amount = saturate((dot(to_eye, v) - start) / (frame.fog_range.y - start));
            air = unpack4x8unorm(frame.sky_fog).wzy;
        }
    }
    if unlit {
        var color = s.base_metal.rgb;
        if !flat { color = min(base * (1 + f.glow), vec3f(65504)); }
        if fog { color = mix(color, air, amount); }
        return vec4f(color * opacity, opacity);
    }
    let n = select(unit, face * inverseSqrt(max(dot(face,face), 1e-30)), length2 < 1e-12);
    let nv = max(dot(n,v), 0.0001);
    let roughness = s.roughness * orm.g;
    let alpha = roughness * roughness;

    let variance = min(0.18, 0.5*(dot(dx,dx)+dot(dy,dy)));
    // Floor the filtered lobe, not the authored roughness. In alpha² units the floor is 0.08⁴.
    let a2 = clamp(alpha*alpha + variance, min_a2, 1.0);
    // Fixed IOR 1.5. Tint only at normal incidence, strength through grazing.
    let strength = spec.specular.a;
    let dielectric = min(vec3f(1), 0.04 * s.specular * spec.specular.rgb) * strength;
    let f0 = mix(dielectric, base, m);
    let maximum = max(max(dielectric.r, dielectric.g), dielectric.b);
    let fresnel = Fresnel(f0, mix(vec3f(maximum), base, m), mix(strength, 1.0, m));
    // Transmission replaces diffuse light, leaving the GGX reflection intact.
    let diffuse = base * (1-weight);
    let brdf = Brdf(n, v, nv, diffuse, m, a2, fresnel);
    var direct = vec3f(0);
    for (var i = 0u; i < min(frame.count, 4u); i++) {
        let sun = frame.suns[i];
        direct += visibility(s.offset_sign.xyz + s.point, 1u + i) * direct_light(brdf, sun.toward, sun.radiance);
    }
    let local_words = min(frame.local_words, 4u);
    if local_words != 0u {
        let params = bitcast<vec4f>(grid[0]);
        let xy = min(vec2u(s.clip.xy * params.xy), vec2u(15,8));
        // Fragment position.w is the reciprocal of interpolated clip W.
        let slice = select((-log2(s.clip.w) - params.w) * params.z, s.clip.z * 24.0, parallel);
        let z = u32(clamp(slice, 0.0, 23.0));
        var ids = grid[1u+xy.x] & grid[17u+xy.y] & grid[26u+z];
        // Consume one light or advance one empty word, in ascending order.
        var first = 0u;
        while first < 32u * local_words {
            if ids.x == 0u {
                ids = ids.yzwx;
                first += 32u;
            } else {
                let index = first + firstTrailingBit(ids.x);
                direct += local_light(brdf, s, index);
                ids.x &= ids.x - 1u;
            }
        }
    }
    let emission = light + base * f.glow;
    let ao = f.ao * orm.r;
    var irradiance = frame.ambient;
    var reflection = vec3f(0);
    if (frame.sky_fog & 1u) != 0u {
        let last = f32(textureNumLevels(sky) - 1u);
        // GGX at roughness 1 and V=N samples the hemisphere uniformly.
        // Its cosine-weighted average approximates irradiance divided by pi.
        irradiance += environment(n, last);
        let filtered = sqrt(sqrt(a2));
        let radiance = environment(reflect(-v, n), filtered * last);
        reflection = radiance * reflected_fraction(fresnel.f0, fresnel.f90, filtered, nv);
    }
    let indirect_diffuse = irradiance * (1 - fresnel.attenuation) * (1-m) * diffuse;
    var transmitted = vec3f(0);
    if allows_transmission && weight > 0 && m < 1 {
        let reflected = reflected_fraction(fresnel.attenuation, fresnel.f90, sqrt(sqrt(a2)), nv);
        // The background already includes its air. Fog only the fraction
        // blocked by the pane, preserving the reflected part.
        air *= 1 - base * (1 - reflected) * (1-m) * weight;
        transmitted = behind(s.clip.xy, alpha) * base * (1 - reflected) * (1-m) * weight;
    }
    let additive = (f.flags & 16u) != 0u;
    // Additive light fades but blocks no background.
    var local = direct + emission + reflection + ao * indirect_diffuse;
    if fog { local = mix(local, select(air, vec3f(0), additive), amount); }
    let radiance = local + transmitted;
    return vec4f(min(radiance, vec3f(65504)) * opacity, select(opacity, 0., additive));
}
