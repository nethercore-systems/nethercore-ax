use mlua::{Function, Lua, Table};
use std::{env, fs, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    const RECIPE: &str = "../../authoring/primitives/sphere.luau";
    println!("cargo:rerun-if-changed={RECIPE}");
    let lua = Lua::new();
    let sphere: Function = lua.load(fs::read_to_string(RECIPE)?).eval()?;
    let mesh: Table = sphere.call((1.0, 64, 32))?;
    let vertices: Vec<[f32; 8]> = mesh.get("vertices")?;
    let indices: Vec<u32> = mesh.get("indices")?;
    assert_eq!(vertices.len(), 65 * 33);
    assert_eq!(indices.len(), 64 * 31 * 6);
    assert_eq!(mesh.get::<[f32; 6]>("bounds")?, [-1., -1., -1., 1., 1., 1.]);
    assert_eq!(mesh.get::<u32>("materialSlot")?, 0);
    assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
    for (row, ring) in vertices.chunks_exact(65).enumerate() {
        assert_eq!(&ring[0][..6], &ring[64][..6]);
        let v = row as f32 / 32.;
        assert_eq!(&ring[0][6..], &[0., v]);
        assert_eq!(&ring[64][6..], &[1., v]);
    }
    let out = env::var_os("OUT_DIR").unwrap();
    fs::write(
        Path::new(&out).join("vertices"),
        vertices
            .iter()
            .flat_map(|vertex| &vertex[..6])
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>(),
    )?;
    fs::write(
        Path::new(&out).join("indices"),
        indices
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    )?;
    Ok(())
}
