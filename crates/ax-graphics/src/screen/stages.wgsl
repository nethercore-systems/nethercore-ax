
struct AxTriangle { @builtin(position) p: vec4<f32> }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> AxTriangle {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return AxTriangle(vec4<f32>(p * vec2<f32>(2,-2) + vec2<f32>(-1,1), 0, 1));
}

@fragment fn fragment(triangle: AxTriangle) -> @location(0) vec4<f32> {
    ax_origin = vec2<u32>(ax_data[0], ax_data[1]);
    ax_extent = min(vec2<u32>(ax_data[2], ax_data[3]), textureDimensions(ax_previous) - ax_origin);
    ax_base = 4u;
    let position = triangle.p.xy - vec2<f32>(ax_origin);
    let size = vec2<f32>(ax_extent);
    let rgb = screen(Screen(position, position / size, size)).rgb;
    // The display target also clamps to UNORM before storage. A screen is opaque.
    let positive = select(vec3<f32>(0), rgb, rgb >= vec3<f32>(0));
    return vec4<f32>(min(positive, vec3<f32>(65504)), 1);
}
