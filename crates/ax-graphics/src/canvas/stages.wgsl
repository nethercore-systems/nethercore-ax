// The instance and scissor are the ordinary Bitmap's. Its source word
// addresses the region and material in this draw's read-only lookup.
struct AxVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) columns: vec4<u32>,
    @location(1) @interpolate(flat) rows: vec4<u32>,
    @location(2) color: vec4<f32>,
    @location(3) local_uv: vec4<f32>,
    @location(4) moved: f32,
}

@vertex fn vertex(@builtin(vertex_index) i: u32, @location(0) edges: vec4<f32>,
                  @location(1) columns: vec4<u32>, @location(2) rows: vec4<u32>,
                  @location(3) rgba: u32) -> AxVaryings {
    let corners = array(0u,1u,2u,2u,1u,3u);
    let corner = vec2<f32>((vec2<u32>(corners[i]) & vec2<u32>(1,2)) != vec2<u32>(0));
    let index = columns.w;
    ax_base = ax_data[index+3u];
    let start = bitcast<vec2<f32>>(vec2<u32>(ax_data[index+4u],ax_data[index+5u]));
    let size = bitcast<vec2<f32>>(vec2<u32>(ax_data[index+6u],ax_data[index+7u]));
    let local = start + corner * size;
    let v = canvas_vertex(Canvas(local,local,unpack4x8unorm(rgba).wzyx));
    // Keep geometry inside the projected rectangle. The host owns the scissor.
    let at = clamp(corner + (v.position-local)/size, vec2<f32>(0), vec2<f32>(1));
    let p = mix(edges.xy, edges.zw, at);
    let moved = any(v.position != local) || any(v.uv != local);
    return AxVaryings(vec4<f32>(p,0,1), columns, rows, v.color,
                      vec4<f32>(v.position,v.uv), select(0.0,1.0,moved));
}

@group(0) @binding(0) var ax_atlas: texture_2d<f32>;
@fragment fn fragment(v: AxVaryings) -> @location(0) vec4<f32> {
    let index = v.columns.w;
    ax_base = ax_data[index+3u];
    let packed = ax_data[index];
    let source = vec2<u32>(packed & 65535u, packed >> 16u);
    var offset: vec2<u32>;
    if v.moved == 0.0 {
        offset = ax_texel(vec2<u32>(v.position.xy),v.columns,v.rows);
    } else {
        let size = vec2<u32>(ax_data[index+1u],ax_data[index+2u]);
        offset = min(vec2<u32>(clamp(v.local_uv.zw,vec2<f32>(0),vec2<f32>(1))*vec2<f32>(size)), size-vec2<u32>(1));
    }
    let color = textureLoad(ax_atlas, source+offset, 0) * v.color;
    let c = clamp(canvas_fragment(Canvas(v.local_uv.xy,v.local_uv.zw,color)), vec4<f32>(0),vec4<f32>(1));
    return vec4<f32>(c.rgb*c.a,c.a);
}
