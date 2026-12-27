//! Initial uniforms and fallback material textures.
use super::{
    identity_mat4, normalize3, DriftGlobalsUniform, DriftPbrConfig, ImageLease,
    ShadowGlobalsUniform,
};
use std::sync::Arc;
use wgpu::util::DeviceExt;

pub(super) struct NeutralTextures {
    pub(super) textures: Vec<wgpu::Texture>,
    pub(super) normal_orm: (wgpu::TextureView, wgpu::Sampler),
    pub(super) l1_or_detail: (wgpu::TextureView, wgpu::Sampler),
    pub(super) ibl: (wgpu::TextureView, wgpu::Sampler),
}

pub(super) fn create_neutral_textures(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    config: &DriftPbrConfig,
    loaded_images: &[Arc<ImageLease>],
) -> Result<NeutralTextures, &'static str> {
    let mut fallback_textures = Vec::new();
    let (norm_tex, norm_view, norm_samp) = create_rgba_1x1(
        device,
        queue,
        "Drift neutral NormalORM",
        [199, 128, 255, 128],
        wgpu::AddressMode::Repeat,
    );
    fallback_textures.push(norm_tex);

    let (l1_tex, l1_view, l1_samp) = create_rgba_1x1(
        device,
        queue,
        "Drift neutral L1/Detail",
        [128, 128, 128, 0],
        wgpu::AddressMode::Repeat,
    );
    fallback_textures.push(l1_tex);

    let (proc_ibl_tex, proc_ibl_view, proc_ibl_samp) =
        create_procedural_octahedral_ibl(device, queue, config.sun_direction);
    fallback_textures.push(proc_ibl_tex);

    let (ibl_view, ibl_samp) = if let Some(ibl_slot) = config.ibl_texture {
        let img = loaded_images
            .get(ibl_slot)
            .ok_or("Drift IBL slot missing")?;
        (&img.view, &img.sampler)
    } else {
        (&proc_ibl_view, &proc_ibl_samp)
    };
    Ok(NeutralTextures {
        textures: fallback_textures,
        normal_orm: (norm_view, norm_samp),
        l1_or_detail: (l1_view, l1_samp),
        ibl: (ibl_view.clone(), ibl_samp.clone()),
    })
}

pub(super) fn create_globals(
    device: &wgpu::Device,
    config: &DriftPbrConfig,
    radiance_scale: f32,
) -> (wgpu::Buffer, wgpu::Buffer) {
    let init_globals = DriftGlobalsUniform {
        eye_to_sun_clip: identity_mat4(),
        eye_to_world: identity_mat4(),
        sun_dir_and_time: [
            config.sun_direction[0],
            config.sun_direction[1],
            config.sun_direction[2],
            0.0,
        ],
        sun_color_and_shadow_radius: [
            config.sun_color[0],
            config.sun_color[1],
            config.sun_color[2],
            config.shadow_radius,
        ],
        fog_color_and_density: config.fog_color_density,
        fog_height_and_inscatter: config.fog_height_inscatter,
        camera_pos_and_exposure: [0.0, 0.0, 0.0, config.exposure_bloom[0]],
        water_and_wind: config.water_wind,
        atmosphere_and_storage: [
            config.fog_start_meters,
            radiance_scale,
            config.exposure_bloom[3],
            0.0,
        ],
        sky_diffuse_sh: config.sky_diffuse_sh.unwrap_or_default(),
    };
    let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Drift globals uniform"),
        contents: bytemuck::bytes_of(&init_globals),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });

    let init_shadow_globals = ShadowGlobalsUniform {
        eye_to_sun_clip: identity_mat4(),
    };
    let shadow_globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Drift shadow globals uniform"),
        contents: bytemuck::bytes_of(&init_shadow_globals),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    (globals_buffer, shadow_globals_buffer)
}

fn create_rgba_1x1(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    rgba: [u8; 4],
    address: wgpu::AddressMode,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &rgba,
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (tex, view, sampler)
}

fn oct_decode(u: f32, v: f32) -> [f32; 3] {
    let px = u * 2.0 - 1.0;
    let pz = v * 2.0 - 1.0;
    let mut y = 1.0 - px.abs() - pz.abs();
    let mut x = px;
    let mut z = pz;
    if y < 0.0 {
        let ox = x;
        let oz = z;
        x = (1.0 - oz.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        z = (1.0 - ox.abs()) * if oz >= 0.0 { 1.0 } else { -1.0 };
        y = -y.abs();
    }
    normalize3([x, y, z], [0.0, 1.0, 0.0])
}

/// Generates a 6-mip (`64x64`..`2x2`) Octahedral RGBM prefiltered environment map
/// with sky dome gradient, warm horizon bounce, sun specular lobe, and ground albedo.
fn create_procedural_octahedral_ibl(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    sun_dir: [f32; 3],
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let base_dim = 64u32;
    let mips = 6u32;
    let sun = normalize3(sun_dir, [0.449, 0.818, 0.359]);
    let mut all_bytes = Vec::new();
    for mip in 0..mips {
        let dim = (base_dim >> mip).max(2);
        let rough = mip as f32 / (mips - 1) as f32;
        for py in 0..dim {
            let v = (py as f32 + 0.5) / dim as f32;
            for px in 0..dim {
                let u = (px as f32 + 0.5) / dim as f32;
                let dir = oct_decode(u, v);
                let up = dir[1];
                let (mut r, mut g, mut b) = if up >= 0.0 {
                    let t = up.powf(0.65);
                    (
                        0.58 * (1.0 - t) + 0.19 * t,
                        0.72 * (1.0 - t) + 0.44 * t,
                        0.92 * (1.0 - t) + 0.84 * t,
                    )
                } else {
                    let g_t = (-up).clamp(0.0, 1.0);
                    (
                        0.32 * (1.0 - g_t) + 0.21 * g_t,
                        0.34 * (1.0 - g_t) + 0.20 * g_t,
                        0.36 * (1.0 - g_t) + 0.19 * g_t,
                    )
                };
                // Blur upper/lower hemisphere across high roughness mips
                let avg = [0.34, 0.46, 0.62];
                let blur = rough * rough * 0.72;
                r = r * (1.0 - blur) + avg[0] * blur;
                g = g * (1.0 - blur) + avg[1] * blur;
                b = b * (1.0 - blur) + avg[2] * blur;

                // Sun lobe prefiltered by roughness
                let sun_dot = (dir[0] * sun[0] + dir[1] * sun[1] + dir[2] * sun[2]).max(0.0);
                let exp = 2.0 + (1.0 - rough).powi(3) * 96.0;
                let lobe = sun_dot.powf(exp) * (1.0 - rough * 0.78) * 1.45;
                r += lobe * 1.35;
                g += lobe * 1.22;
                b += lobe * 1.02;

                // Encode sqrt(hdr) / 6.0 into RGBM
                let sr = r.max(0.0).sqrt();
                let sg = g.max(0.0).sqrt();
                let sb = b.max(0.0).sqrt();
                let max_c = sr.max(sg).max(sb).max(1e-4);
                let m = (max_c / 6.0).clamp(1.0 / 255.0, 1.0);
                let denom = m * 6.0;
                all_bytes.push(((sr / denom).clamp(0.0, 1.0) * 255.0).round() as u8);
                all_bytes.push(((sg / denom).clamp(0.0, 1.0) * 255.0).round() as u8);
                all_bytes.push(((sb / denom).clamp(0.0, 1.0) * 255.0).round() as u8);
                all_bytes.push((m * 255.0).round() as u8);
            }
        }
    }

    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("Drift procedural 6-mip Octahedral IBL"),
            size: wgpu::Extent3d {
                width: base_dim,
                height: base_dim,
                depth_or_array_layers: 1,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &all_bytes,
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Drift Octahedral IBL trilinear sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (tex, view, sampler)
}
