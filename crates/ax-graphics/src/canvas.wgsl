struct Varyings {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) dst: vec4f,
    @location(1) @interpolate(flat) region: vec4u,
    @location(2) @interpolate(flat) tint: vec4f,
}

@vertex fn vertex(@builtin(vertex_index) i: u32, @location(0) edges: vec4f,
                  @location(1) dst: vec4f, @location(2) region: vec4u,
                  @location(3) rgba: u32) -> Varyings {
    let corners = array(0u,1u,2u,2u,1u,3u);
    let p = select(edges.xy, edges.zw, (vec2u(corners[i]) & vec2u(1,2)) != vec2u(0));
    return Varyings(vec4f(p,0,1), dst, region, unpack4x8unorm(rgba).wzyx);
}

@group(0) @binding(0) var atlas: texture_2d<f32>;
@fragment fn fragment(v: Varyings) -> @location(0) vec4f {
    let uv = (v.position.xy - v.dst.xy) / v.dst.zw;
    let size = v.region.zw;
    let texel = min(vec2u(max(uv,vec2f(0)) * vec2f(size)), size - 1u);
    let color = textureLoad(atlas, v.region.xy + texel, 0) * v.tint;
    return vec4f(color.rgb * color.a, color.a);
}
