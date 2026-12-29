fn ax_direct(b: Brdf, l: vec3<f32>, radiance: vec3<f32>, nl: f32, lobes: vec3<f32>) -> vec3<f32> {
    let standard = nl * lobes;
    let response = light(Light(l, b.v, b.n, b.albedo, b.roughness, b.m, b.specular, standard));
    return radiance * max(response, vec3<f32>(0));
}
