//! Run with `cargo test -p material-inspector --test roughness -- --ignored` on a graphics host.
use ax_graphics::{Draw, HDR, Lighting, Material, Mesh, MeshRenderer, Targets, texture};
use glam::{Mat4, Vec3};
use wgpu as w;

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn curved_low_roughness_is_not_a_plateau() {
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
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
    let render = |roughness| {
        let eye = Vec3::Z * 4.;
        let mut encoder = device.create_command_encoder(&Default::default());
        let light = Lighting {
            eye,
            clip: Mat4::perspective_rh(38f32.to_radians(), 1., 0.1, 100.)
                * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y),
            toward_light: Vec3::new(-0.4, 0.6, 0.7),
            lit: true,
        };
        renderer.render(
            &device,
            &mut encoder,
            &target,
            light,
            &mesh,
            &[Draw::at(
                Vec3::ZERO,
                Material::new([1.; 3], roughness, 1.).unwrap(),
            )],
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
        let pixels = slice.get_mapped_range().to_vec();
        result.unmap();
        assert!(
            pixels
                .chunks_exact(2)
                .all(|b| u16::from_le_bytes([b[0], b[1]]) & 0x7c00 != 0x7c00),
            "non-finite HDR channel"
        );
        pixels
    };
    assert!(
        render(0.) != render(0.05),
        "distinct authored roughness values produced identical HDR pixels"
    );
}
