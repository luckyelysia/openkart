//! Local sun shadow map, caster bindings and pipeline variants.
use super::{samp_entry, tex_entry, ImageLease, Layouts, ShadowGlobalsUniform, SHADOW_MAP_DIM};
use bevy::render::render_resource::BindGroup;
use std::{num::NonZeroU64, sync::Arc};

pub(super) fn create_shadow_map(
    device: &wgpu::Device,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Drift 2048x2048 Local Sun Shadow Map"),
        size: wgpu::Extent3d {
            width: SHADOW_MAP_DIM,
            height: SHADOW_MAP_DIM,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Drift PCF comparison sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Nearest,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    (shadow_texture, shadow_view, shadow_sampler)
}

pub(super) struct ShadowBindings {
    pub(super) globals: wgpu::BindGroup,
    pub(super) images: Vec<BindGroup>,
    pub(super) white: BindGroup,
}

// The caster pass only samples alpha. Binding the full material would sample
// the shadow map while the same pass writes to it.
pub(super) fn create_bindings(
    device: &wgpu::Device,
    shared_layouts: &Layouts,
    shadow_globals_buffer: &wgpu::Buffer,
    white_image: &ImageLease,
    loaded_images: &[Arc<ImageLease>],
) -> (ShadowBindings, wgpu::PipelineLayout) {
    let shadow_img_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Drift shadow alpha-cutout image layout"),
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
        ],
    });
    let shadow_globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Drift shadow globals layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(
                    std::mem::size_of::<ShadowGlobalsUniform>() as u64
                ),
            },
            count: None,
        }],
    });
    let shadow_globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Drift shadow globals group"),
        layout: &shadow_globals_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: shadow_globals_buffer.as_entire_binding(),
        }],
    });
    let shadow_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Drift shadow pipeline layout"),
        bind_group_layouts: &[
            &shadow_img_layout,
            &shared_layouts.uniforms,
            &shared_layouts.skin,
            &shadow_globals_layout,
        ],
        push_constant_ranges: &[],
    });
    let shadow_white_group = device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Drift shadow white group"),
            layout: &shadow_img_layout,
            entries: &[
                tex_entry(0, &white_image.view),
                samp_entry(1, &white_image.sampler),
            ],
        })
        .into();
    let shadow_image_groups = loaded_images
        .iter()
        .map(|img| {
            device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Drift shadow image group"),
                    layout: &shadow_img_layout,
                    entries: &[tex_entry(0, &img.view), samp_entry(1, &img.sampler)],
                })
                .into()
        })
        .collect();
    (
        ShadowBindings {
            globals: shadow_globals_group,
            images: shadow_image_groups,
            white: shadow_white_group,
        },
        shadow_pipe_layout,
    )
}

pub(super) struct ShadowPipelines {
    pub(super) static_opaque: wgpu::RenderPipeline,
    pub(super) skinned_opaque: wgpu::RenderPipeline,
    pub(super) static_masked: wgpu::RenderPipeline,
    pub(super) skinned_masked: wgpu::RenderPipeline,
}

pub(super) fn create_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> ShadowPipelines {
    ShadowPipelines {
        static_opaque: create_shadow_pipeline(device, layout, shader, false, false),
        skinned_opaque: create_shadow_pipeline(device, layout, shader, true, false),
        static_masked: create_shadow_pipeline(device, layout, shader, false, true),
        skinned_masked: create_shadow_pipeline(device, layout, shader, true, true),
    }
}

fn create_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    skinned: bool,
    masked: bool,
) -> wgpu::RenderPipeline {
    let base_attrs = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x4,3=>Float32x3];
    let skin_attrs = wgpu::vertex_attr_array![4=>Float32x3,5=>Float32x3,6=>Float32x4];
    let buffers = if skinned {
        vec![
            wgpu::VertexBufferLayout {
                array_stride: 48,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &base_attrs,
            },
            wgpu::VertexBufferLayout {
                array_stride: 40,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &skin_attrs,
            },
        ]
    } else {
        vec![wgpu::VertexBufferLayout {
            array_stride: 48,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &base_attrs,
        }]
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Drift local sun shadow pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if skinned {
                "shadow_vertex_gpu"
            } else {
                "shadow_vertex"
            }),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(if masked {
                "shadow_fragment_masked"
            } else {
                "shadow_fragment_opaque"
            }),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::LessEqual,
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.0,
                clamp: 0.0,
            },
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}
