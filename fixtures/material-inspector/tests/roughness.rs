//! Run with `cargo test -p material-inspector --test roughness -- --ignored` on a graphics host.
use ax_graphics::{Draw, HDR, Material, MeshRenderer, MeshView, Targets, texture};
use glam::{
    Vec3,
    camera::rh::{proj::directx::perspective, view::look_at_mat4},
};
use wgpu as w;

const VERTICES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vertices"));
const INDICES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/indices"));

#[test]
fn baked_smooth_sphere() {
    assert_eq!(VERTICES.len(), 65 * 33 * 24);
    assert_eq!(INDICES.len(), 64 * 31 * 6 * 4);
    let points: Vec<_> = VERTICES
        .chunks_exact(24)
        .map(|v| {
            // On a unit sphere the outward normal is the position.
            assert_eq!(&v[..12], &v[12..]);
            let p = Vec3::from_array(std::array::from_fn(|i| {
                f32::from_le_bytes(v[i * 4..][..4].try_into().unwrap())
            }));
            assert!((p.length_squared() - 1.).abs() <= 1e-6);
            p
        })
        .collect();
    for face in INDICES.chunks_exact(12) {
        let [a, b, c] = std::array::from_fn(|i| {
            let index = u32::from_le_bytes(face[i * 4..][..4].try_into().unwrap());
            points[index as usize]
        });
        assert!((b - a).cross(c - a).dot(a) > 0., "expected outward winding");
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn sphere_v1() {
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let info = adapter.get_info();
    println!(
        "sphere-v1 adapter={:?} backend={:?} type={:?} driver={:?} info={:?}",
        info.name, info.backend, info.device_type, info.driver, info.driver_info
    );
    // As in Console's surface::limits, mesh draws use one color attachment,
    // read-only palette and light buffers, and no storage textures.
    let request = w::DeviceDescriptor {
        required_limits: w::Limits {
            max_color_attachments: 1,
            max_dynamic_storage_buffers_per_pipeline_layout: 0,
            max_storage_buffers_per_shader_stage: 1,
            max_storage_buffers_in_vertex_stage: 1,
            max_storage_buffers_in_fragment_stage: 1,
            max_storage_textures_per_shader_stage: 0,
            max_storage_textures_in_vertex_stage: 0,
            max_storage_textures_in_fragment_stage: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&request)).unwrap();
    let (renderer, mesh) = MeshRenderer::smooth(&device, VERTICES, INDICES);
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
        let mesh_view = MeshView {
            eye,
            clip: perspective(38f32.to_radians(), 1., 0.1, 100.)
                * look_at_mat4(eye, Vec3::ZERO, Vec3::Y),
            lights: ax_graphics::Lights::direct(toward_light),
            lit,
        };
        renderer.render(
            &device,
            &mut encoder,
            &target,
            mesh_view,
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
