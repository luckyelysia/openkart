//! HDR target selection, dual-Kawase bloom and optional contact occlusion.
use super::ContactOcclusion;
use std::num::NonZeroU64;

pub(super) fn hdr_target_format(
    float_features: wgpu::TextureFormatFeatures,
) -> (wgpu::TextureFormat, f32) {
    let float_hdr = float_features
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
        && float_features.flags.contains(
            wgpu::TextureFormatFeatureFlags::FILTERABLE
                | wgpu::TextureFormatFeatureFlags::BLENDABLE,
        );
    // Keep the same linear resolve on GPU backend contexts without a blendable float target.
    if float_hdr {
        (wgpu::TextureFormat::Rgba16Float, 1.0)
    } else {
        (wgpu::TextureFormat::Rgba8Unorm, 0.25)
    }
}

pub(super) struct BloomPipelines {
    pub(super) layout: wgpu::BindGroupLayout,
    pub(super) sampler: wgpu::Sampler,
    pub(super) threshold_down: wgpu::RenderPipeline,
    pub(super) down: wgpu::RenderPipeline,
    pub(super) up: wgpu::RenderPipeline,
    pub(super) composite: wgpu::RenderPipeline,
    pub(super) composite_over: wgpu::RenderPipeline,
}

pub(super) fn create_bloom(
    device: &wgpu::Device,
    post_shader: &wgpu::ShaderModule,
    hdr_format: wgpu::TextureFormat,
) -> BloomPipelines {
    let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Drift Kawase bloom bind layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(16),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let bloom_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Drift Kawase bloom pipeline layout"),
        bind_group_layouts: &[&bloom_layout],
        push_constant_ranges: &[],
    });
    let bloom_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Drift Kawase bloom linear sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });

    let bloom_threshold_down = create_bloom_pipeline(
        device,
        &bloom_pipe_layout,
        post_shader,
        "bloom_threshold_downsample_fs",
        hdr_format,
        None,
    );
    let bloom_down = create_bloom_pipeline(
        device,
        &bloom_pipe_layout,
        post_shader,
        "bloom_downsample_fs",
        hdr_format,
        None,
    );
    let bloom_up = create_bloom_pipeline(
        device,
        &bloom_pipe_layout,
        post_shader,
        "bloom_upsample_fs",
        hdr_format,
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        }),
    );
    let bloom_composite = create_bloom_pipeline(
        device,
        &bloom_pipe_layout,
        post_shader,
        "bloom_composite_fs",
        wgpu::TextureFormat::Rgba8Unorm,
        None,
    );
    let bloom_composite_over = create_bloom_pipeline(
        device,
        &bloom_pipe_layout,
        post_shader,
        "bloom_composite_fs",
        wgpu::TextureFormat::Rgba8Unorm,
        Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
    );

    BloomPipelines {
        layout: bloom_layout,
        sampler: bloom_sampler,
        threshold_down: bloom_threshold_down,
        down: bloom_down,
        up: bloom_up,
        composite: bloom_composite,
        composite_over: bloom_composite_over,
    }
}

pub(super) fn create_contact_occlusion(
    device: &wgpu::Device,
    post_shader: &wgpu::ShaderModule,
    hdr_format: wgpu::TextureFormat,
) -> ContactOcclusion {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Drift contact occlusion depth"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(64),
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Drift contact occlusion pipeline layout"),
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = create_bloom_pipeline(
        device,
        &pipeline_layout,
        post_shader,
        "contact_occlusion_fs",
        hdr_format,
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        }),
    );
    ContactOcclusion {
        layout,
        pipeline,
        nearest: device.create_sampler(&wgpu::SamplerDescriptor::default()),
        projection: None,
    }
}

fn create_bloom_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &'static str,
    format: wgpu::TextureFormat,
    blend_state: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("bloom_quad_vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: blend_state,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::hdr_target_format;
    use wgpu::{
        TextureFormat, TextureFormatFeatureFlags as Flags, TextureFormatFeatures,
        TextureUsages as Usages,
    };

    #[test]
    fn float_hdr_requires_a_filterable_blendable_render_target_and_texture() {
        let usages = Usages::RENDER_ATTACHMENT | Usages::TEXTURE_BINDING;
        let flags = Flags::FILTERABLE | Flags::BLENDABLE;
        let target = |allowed_usages, flags| {
            hdr_target_format(TextureFormatFeatures {
                allowed_usages,
                flags,
            })
        };

        assert_eq!(target(usages, flags), (TextureFormat::Rgba16Float, 1.0));
        for (allowed_usages, supported_flags) in [
            (Usages::RENDER_ATTACHMENT, flags),
            (Usages::TEXTURE_BINDING, flags),
            (usages, Flags::FILTERABLE),
            (usages, Flags::BLENDABLE),
        ] {
            assert_eq!(
                target(allowed_usages, supported_flags),
                (TextureFormat::Rgba8Unorm, 0.25)
            );
        }
    }
}
