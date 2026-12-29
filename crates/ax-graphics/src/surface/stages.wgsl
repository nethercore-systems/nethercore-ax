
const ax_painted = true;

// Keep the camera constant across color and light projections. Neither the
// dimensions nor the contents of a shadow map are exposed to the material.
fn ax_paint(s: MeshVertex, p: Paint) -> Paint {
    let world = s.point + s.offset_sign.xyz;
    let clip = ax_data.clip * vec4<f32>(world, 1);
    let screen = clip.xy * vec2<f32>(0.5, -0.5) / max(clip.w, 1e-8) + 0.5;
    let parallel = all(transpose(ax_data.clip)[3].xyz == vec3<f32>(0));
    let ray = select((ax_data.eye - s.offset_sign.xyz) - s.point, -transpose(ax_data.clip)[2].xyz, parallel);
    // Orthographic far planes can make the unscaled squared length underflow.
    let scale = max(max(abs(ray.x), abs(ray.y)), abs(ray.z));
    let view = normalize(ray / max(scale, 1e-30));
    let face = cross(dpdy(s.point), dpdx(s.point));
    let n = select(p.normal, geometric_normal(face), dot(s.normal,s.normal) < 1e-12);
    let t = geometric_normal(s.tangent.xyz - n * dot(s.tangent.xyz, n));
    let b = sign(s.tangent.w) * cross(n, t);
    let v = surface(Surface(s.local_position, world, s.uv, screen, s.color, t, b, view,
                            p.albedo, p.opacity, n, p.roughness, p.emission, p.metallic, p.specular, p.occlusion));
    var result = p;
    result.albedo = saturate(v.albedo);
    // A hook cannot turn an opaque pipeline into an unsorted transparent one.
    if ax_data.blended != 0u || (s.flags_emissive.x & 8u) != 0u { result.opacity = saturate(v.alpha); }
    let length2 = dot(v.normal, v.normal);
    result.normal = select(n, normalize(v.normal), length2 >= 1e-12 && any(v.normal != n));
    result.roughness = saturate(v.roughness);
    result.metallic = saturate(v.metallic);
    result.specular = saturate(v.specular);
    result.occlusion = saturate(v.occlusion);
    result.emission = clamp(v.emission, vec3<f32>(0), vec3<f32>(65504));
    return result;
}

// Re-evaluate the same sampled finish before the host's binary caster test.
fn ax_depth(s: MeshVertex, p: Paint, front: bool) {
    cast_depth(s, overrides(s), p.opacity, p.transmission * (1-p.metallic), front);
}
@fragment fn ax_solid(s: MeshVertex, @builtin(front_facing) front: bool) {
    ax_depth(s, solid(s, front, default_settings), front);
}
@fragment fn ax_authored(s: MeshVertex, @builtin(front_facing) front: bool) {
    ax_depth(s, solid(s, front, settings(s)), front);
}
@fragment fn ax_nearest(s: MeshVertex, @builtin(front_facing) front: bool) {
    ax_depth(s, mapped_surface(s, front, true, common_uv(sampling(s)), default_settings), front);
}
@fragment fn ax_mapped(s: MeshVertex, @builtin(front_facing) front: bool) {
    ax_depth(s, mapped_surface(s, front, false, common_uv(sampling(s)), default_settings), front);
}
@fragment fn ax_nearest_uv(s: MeshVertex, @builtin(front_facing) front: bool) {
    ax_depth(s, mapped_surface(s, front, true, authored(s), settings(s)), front);
}
@fragment fn ax_mapped_uv(s: MeshVertex, @builtin(front_facing) front: bool) {
    ax_depth(s, mapped_surface(s, front, false, authored(s), settings(s)), front);
}
