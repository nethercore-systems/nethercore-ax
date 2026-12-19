struct Quad { @builtin(position) p:vec4f, @location(0) uv:vec2f }
@vertex fn vertex(@builtin(vertex_index) i:u32) -> Quad {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Quad(vec4f(uv*vec2f(2,-2)+vec2f(-1,1), 0, 1), uv);
}
// Each rectangle covers exactly one Game view. Use its own source edges
// even when rounding puts the split at a different fraction of the image.
@vertex fn region(@builtin(vertex_index) i:u32, @location(0) dst:vec4f, @location(1) src:vec4f) -> Quad {
    let corner = array<u32, 6>(0, 1, 2, 2, 1, 3)[i];
    let upper = vec2<bool>((corner & 1u) != 0u, (corner & 2u) != 0u);
    let p = select(dst.xy, dst.zw, upper);
    return Quad(vec4f(p*vec2f(2,-2)+vec2f(-1,1), 0, 1), select(src.xy, src.zw, upper));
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
