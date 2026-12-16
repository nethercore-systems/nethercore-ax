struct Varyings {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) columns_source: vec4u,
    @location(1) @interpolate(flat) rows: vec4u,
    @location(2) @interpolate(flat) tint: vec4f,
}

@vertex fn vertex(@builtin(vertex_index) i: u32, @location(0) edges: vec4f,
                  @location(1) columns_source: vec4u, @location(2) rows: vec4u,
                  @location(3) rgba: u32) -> Varyings {
    let corners = array(0u,1u,2u,2u,1u,3u);
    let p = select(edges.xy, edges.zw, (vec2u(corners[i]) & vec2u(1,2)) != vec2u(0));
    return Varyings(vec4f(p,0,1), columns_source, rows, unpack4x8unorm(rgba).wzyx);
}

@group(0) @binding(0) var atlas: texture_2d<f32>;
@fragment fn fragment(v: Varyings) -> @location(0) vec4f {
    let source = vec2u(v.columns_source.w & 65535u, v.columns_source.w >> 16u);
    let pixel = vec2u(v.position.xy);
    var offset: vec2u;
    if v.columns_source.x >= 0x80000000u && v.columns_source.x != 0xffffffffu {
        let limit = vec2u(v.rows.w & 65535u, v.rows.w >> 16u);
        let first = vec2u(v.columns_source.x & 0x7fffffffu, v.rows.x);
        let base = bitcast<vec2f>(vec2u(v.columns_source.y, v.rows.y));
        let step = bitcast<vec2f>(vec2u(v.columns_source.z, v.rows.z));
        offset = min(limit, vec2u(base + vec2f(pixel - first) * step));
    } else {
        offset.x = dot(vec3u(pixel.xxx >= v.columns_source.xyz), vec3u(1));
        offset.y = dot(vec4u(pixel.yyyy >= v.rows), vec4u(1));
    }
    let color = textureLoad(atlas, source + offset, 0) * v.tint;
    return vec4f(color.rgb * color.a, color.a);
}
