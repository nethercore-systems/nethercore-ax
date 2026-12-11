//! Run with `cargo test -p material-inspector --test roughness -- --ignored` on a graphics host.
use ax_graphics::{Draw, HDR, Lighting, Material, Mesh, MeshRenderer, Targets, texture};
use glam::{
    Vec3,
    camera::rh::{proj::directx::perspective, view::look_at_mat4},
};
use wgpu as w;

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn sphere_v1() {
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let info = adapter.get_info();
    println!(
        "sphere-v1 adapter={:?} backend={:?} driver={:?} info={:?}",
        info.name, info.backend, info.driver, info.driver_info
    );
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let mesh = Mesh::upload(
        &device,
        include_bytes!(concat!(env!("OUT_DIR"), "/vertices")),
        include_bytes!(concat!(env!("OUT_DIR"), "/indices")),
    );
    let renderer = MeshRenderer::new(&device);
    const SIZE: u32 = 128;
    let mut target = Targets::new(&device, [SIZE; 2]);
    let hdr = texture(
        &device,
        [SIZE; 2],
        HDR,
        w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
    );
    target.color = hdr.create_view(&Default::default());
    let result = device.create_buffer(&w::BufferDescriptor {
        label: None,
        size: u64::from(SIZE * SIZE * 8),
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let render = |material, lit, toward_light| {
        let eye = Vec3::Z * 4.;
        let mut encoder = device.create_command_encoder(&Default::default());
        let light = Lighting {
            eye,
            clip: perspective(38f32.to_radians(), 1., 0.1, 100.)
                * look_at_mat4(eye, Vec3::ZERO, Vec3::Y),
            toward_light,
            lit,
        };
        renderer.render(
            &device,
            &mut encoder,
            &target,
            light,
            &mesh,
            &[Draw::at(Vec3::ZERO, material)],
        );
        encoder.copy_texture_to_buffer(
            hdr.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &result,
                layout: w::TexelCopyBufferLayout {
                    bytes_per_row: Some(SIZE * 8),
                    ..Default::default()
                },
            },
            hdr.size(),
        );
        queue.submit([encoder.finish()]);
        let slice = result.slice(..);
        slice.map_async(w::MapMode::Read, |status| status.unwrap());
        device.poll(w::PollType::wait_indefinitely()).unwrap();
        let pixels = slice.get_mapped_range().unwrap().to_vec();
        result.unmap();
        assert!(
            pixels
                .chunks_exact(2)
                .all(|b| u16::from_le_bytes([b[0], b[1]]) & 0x7c00 != 0x7c00),
            "non-finite HDR channel"
        );
        pixels
    };
    let sun = Vec3::new(-0.4, 0.6, 0.7);
    let metal = |roughness| Material::new([1.; 3], roughness, 1.).unwrap();
    let mirror = render(metal(0.), true, sun);
    assert!(
        mirror == render(metal(0.), true, sun),
        "identical draw changed"
    );
    let rough = render(metal(0.05), true, sun);
    let changed = mirror
        .chunks_exact(8)
        .zip(rough.chunks_exact(8))
        .filter(|(a, b)| a[..6] != b[..6])
        .count();
    assert!(
        changed > 0,
        "distinct roughness values produced identical HDR RGB"
    );

    let swatch = Material::new([0.25, 0.5, 1.], 0.5, 0.).unwrap();
    let unlit = render(swatch, false, sun);
    let center = ((SIZE * SIZE / 2 + SIZE / 2) * 8) as usize;
    // Exact little-endian binary16 for (0.25, 0.5, 1, 1).
    assert_eq!(
        &unlit[center..center + 8],
        &[0, 0x34, 0, 0x38, 0, 0x3c, 0, 0x3c]
    );
    assert!(
        unlit == render(swatch, false, -sun),
        "unlit draw depended on the light"
    );
    println!(
        "sphere-v1 roughness_changed_pixels={changed} pixels={} repeat=exact unlit=exact finite=true",
        SIZE * SIZE
    );
}
