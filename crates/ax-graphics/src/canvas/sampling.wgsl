fn ax_texel(pixel: vec2<u32>, columns_source: vec4<u32>, rows: vec4<u32>) -> vec2<u32> {
    var offset: vec2<u32>;
    if columns_source.x == 0x80000000u {
        offset.x = ax_data[columns_source.y + pixel.x - columns_source.z];
    } else {
        offset.x = dot(vec3<u32>(pixel.xxx >= columns_source.xyz), vec3<u32>(1));
    }
    if rows.x == 0x80000000u {
        offset.y = ax_data[rows.y + pixel.y - rows.z];
    } else {
        offset.y = dot(vec4<u32>(pixel.yyyy >= rows), vec4<u32>(1));
    }
    return offset;
}
