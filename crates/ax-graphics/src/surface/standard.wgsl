// Preserve the original order of multiplication on ordinary materials.
fn ax_direct(b: Brdf, l: vec3<f32>, radiance: vec3<f32>, nl: f32, lobes: vec3<f32>) -> vec3<f32> {
    return radiance * nl * lobes;
}
