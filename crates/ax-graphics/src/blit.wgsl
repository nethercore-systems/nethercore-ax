struct Quad { @builtin(position) p:vec4f, @location(0) uv:vec2f }
@vertex fn vertex(@builtin(vertex_index) i:u32) -> Quad {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Quad(vec4f(uv*vec2f(2,-2)+vec2f(-1,1), 0, 1), uv);
}
// Each rectangle covers exactly one Game view. Use its own source edges
// even when rounding puts the split at a different fraction of the image.
@vertex fn strip(@builtin(vertex_index) i:u32, @location(0) edges:vec4f) -> Quad {
    let corner = array<u32, 6>(0, 1, 2, 2, 1, 3)[i];
    let ends = select(edges.xz, edges.yw, (corner & 1u) != 0u);
    let y = f32(corner >> 1u);
    return Quad(vec4f(ends.x*2-1, 1-2*y, 0, 1), vec2f(ends.y,y));
}
@group(0) @binding(0) var image:texture_2d<f32>;
fn pixel(uv:vec2f) -> vec4f {
    let size = textureDimensions(image);
    return textureLoad(image, vec2i(min(vec2u(uv*vec2f(size)),size-1u)), 0);
}
@fragment fn display(q:Quad) -> @location(0) vec4f { return pixel(q.uv); }
@fragment fn tonemap(q:Quad) -> @location(0) vec4f {
    let rgb = pixel(q.uv).rgb;
    return vec4f(rgb/(1+rgb),1);
}
