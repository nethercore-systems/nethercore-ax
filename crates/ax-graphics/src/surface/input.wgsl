struct Surface {
    local_position: vec3<f32>, world_position: vec3<f32>,
    uv: vec2<f32>, screen_uv: vec2<f32>, color: vec4<f32>,
    tangent: vec3<f32>, bitangent: vec3<f32>, view: vec3<f32>,
    albedo: vec3<f32>, alpha: f32,
    normal: vec3<f32>, roughness: f32,
    emission: vec3<f32>, metallic: f32,
    specular: f32, occlusion: f32,
}

// All directions point away from the surface, in world space. The standard
// response includes the cosine but no light color, attenuation or visibility.
struct Light {
    direction: vec3<f32>, view: vec3<f32>, normal: vec3<f32>,
    albedo: vec3<f32>, roughness: f32, metallic: f32, specular: f32,
    standard: vec3<f32>,
}
