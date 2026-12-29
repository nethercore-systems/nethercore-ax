struct Screen {
    position: vec2<f32>,
    uv: vec2<f32>,
    size: vec2<f32>,
}

@group(0) @binding(0) var ax_previous: texture_2d<f32>;
var<private> ax_origin: vec2<u32>;
var<private> ax_extent: vec2<u32>;

fn ax_input(uv: vec2<f32>) -> vec4<f32> {
    let local = clamp(uv, vec2<f32>(0), vec2<f32>(1)) * vec2<f32>(ax_extent);
    // Bound the integer address before adding the seat offset, even at UV 1.
    let pixel = min(vec2<u32>(local), ax_extent - 1u);
    return textureLoad(ax_previous, ax_origin + pixel, 0);
}
