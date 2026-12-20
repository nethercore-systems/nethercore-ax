//! Rebuild deliberately edited records independently of the export writer.
pub fn encode(raw: &[u8], level: i32) -> Vec<u8> {
    let mut encoder = zstd::bulk::Compressor::new(level).unwrap();
    encoder.include_checksum(true).unwrap();
    encoder.window_log(21).unwrap();
    encoder.compress(raw).unwrap()
}

pub fn script_end(cart: &[u8]) -> usize {
    let n = |at| u32::from_le_bytes(cart[at..at + 4].try_into().unwrap()) as usize;
    20 + n(8) + n(12)
}

pub fn edit(cart: &mut Vec<u8>, at: usize, change: impl FnOnce(&mut [u8])) {
    let size = u32::from_le_bytes(cart[at - 4..at].try_into().unwrap()) as usize;
    let mut raw = zstd::stream::decode_all(&cart[at..at + size]).unwrap();
    change(&mut raw);
    let frame = encode(&raw, 1);
    cart[at - 4..at].copy_from_slice(&(frame.len() as u32).to_le_bytes());
    cart.splice(at..at + size, frame);
}
