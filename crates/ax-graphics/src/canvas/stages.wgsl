// The instance and scissor are the ordinary Bitmap's. Its source word
// addresses the region and material in this draw's read-only lookup.
struct AxVaryings {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) columns: vec4u,
    @location(1) @interpolate(flat) rows: vec4u,
    @location(2) color: vec4f,
    @location(3) local_uv: vec4f,
    @location(4) moved: f32,
}

@vertex fn vertex(@builtin(vertex_index) i: u32, @location(0) edges: vec4f,
                  @location(1) columns: vec4u, @location(2) rows: vec4u,
                  @location(3) rgba: u32) -> AxVaryings {
    let corners = array(0u,1u,2u,2u,1u,3u);
    let corner = vec2f((vec2u(corners[i]) & vec2u(1,2)) != vec2u(0));
    let index = columns.w;
    ax_base = ax_data[index+3u];
    let start = bitcast<vec2f>(vec2u(ax_data[index+4u],ax_data[index+5u]));
    let size = bitcast<vec2f>(vec2u(ax_data[index+6u],ax_data[index+7u]));
    let local = start + corner * size;
    let v = canvas_vertex(Canvas(local,local,unpack4x8unorm(rgba).wzyx));
    // Keep geometry inside the projected rectangle. The host owns the scissor.
    let at = clamp(corner + (v.position-local)/size, vec2f(0), vec2f(1));
    let p = mix(edges.xy, edges.zw, at);
    let moved = any(v.position != local) || any(v.uv != local);
    return AxVaryings(vec4f(p,0,1), columns, rows, v.color,
                      vec4f(v.position,v.uv), select(0.0,1.0,moved));
}

@group(0) @binding(0) var ax_atlas: texture_2d<f32>;
@fragment fn fragment(v: AxVaryings) -> @location(0) vec4f {
    let index = v.columns.w;
    ax_base = ax_data[index+3u];
    let packed = ax_data[index];
    let source = vec2u(packed & 65535u, packed >> 16u);
    var offset: vec2u;
    if v.moved == 0.0 {
        offset = ax_texel(vec2u(v.position.xy),v.columns,v.rows);
    } else {
        let size = vec2u(ax_data[index+1u],ax_data[index+2u]);
        offset = min(vec2u(clamp(v.local_uv.zw,vec2f(0),vec2f(1))*vec2f(size)), size-vec2u(1));
    }
    let color = textureLoad(ax_atlas, source+offset, 0) * v.color;
    let c = clamp(canvas_fragment(Canvas(v.local_uv.xy,v.local_uv.zw,color)), vec4f(0),vec4f(1));
    return vec4f(c.rgb*c.a,c.a);
}
