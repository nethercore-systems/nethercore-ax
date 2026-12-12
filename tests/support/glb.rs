//! Pack the ordinary pickup fixture without using the importer.
pub fn pack(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut bytes = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
    for (tag, chunk, pad) in [
        (b"JSON", json.trim_end().as_bytes(), b' '),
        (b"BIN\0", bin, 0),
    ] {
        let len = chunk.len().next_multiple_of(4);
        bytes.extend((len as u32).to_le_bytes());
        bytes.extend(tag);
        bytes.extend(chunk);
        bytes.resize(bytes.len() + len - chunk.len(), pad);
    }
    let len = bytes.len() as u32;
    bytes[8..12].copy_from_slice(&len.to_le_bytes());
    bytes
}

pub fn pickup() -> String {
    include_str!("../../examples/pickup/mesh.gltf").replace(r#""uri": "mesh.bin", "#, "")
}
