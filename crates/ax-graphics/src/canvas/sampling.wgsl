fn ax_texel(pixel: vec2u, columns_source: vec4u, rows: vec4u) -> vec2u {
    var offset: vec2u;
    if columns_source.x == 0x80000000u {
        offset.x = ax_data[columns_source.y + pixel.x - columns_source.z];
    } else {
        offset.x = dot(vec3u(pixel.xxx >= columns_source.xyz), vec3u(1));
    }
    if rows.x == 0x80000000u {
        offset.y = ax_data[rows.y + pixel.y - rows.z];
    } else {
        offset.y = dot(vec4u(pixel.yyyy >= rows), vec4u(1));
    }
    return offset;
}
