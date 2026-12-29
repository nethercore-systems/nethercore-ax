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
fn texel(uv:vec2f) -> vec2i {
    let size = textureDimensions(image);
    return vec2i(min(vec2u(uv*vec2f(size)),size-1u));
}
@fragment fn display(q:Quad) -> @location(0) vec4f { return textureLoad(image,texel(q.uv),0); }
fn mapped(rgb:vec3f) -> vec4f {
    return vec4f(rgb/(1+rgb),1);
}
@fragment fn tonemap(q:Quad) -> @location(0) vec4f {
    return mapped(textureLoad(image,texel(q.uv),0).rgb);
}

// Inputs belong to one view. Forward clears even the spare row or column
// of a rounded split below white. Nothing outside the view contributes.
fn bright(p:vec2i) -> vec3f {
    if any(p < vec2i(0)) || any(p >= vec2i(textureDimensions(image))) {
        return vec3f(0);
    }
    return max(textureLoad(image,p,0).rgb-1,vec3f(0));
}
fn spread(p:vec2i, offset:vec2i) -> vec3f {
    let side = vec2i(-offset.y,offset.x);
    return bright(p+offset)+bright(p-offset)+bright(p+side)+bright(p-side);
}
@fragment fn bloom(q:Quad) -> @location(0) vec4f {
    let p = texel(q.uv);
    let rgb = textureLoad(image,p,0).rgb;
    let glow = 4*spread(p,vec2i(1,0))+2*spread(p,vec2i(1,1))+spread(p,vec2i(2,0));
    return mapped(rgb+glow/256);
}
