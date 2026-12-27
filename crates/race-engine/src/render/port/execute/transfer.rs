use super::*;

pub(super) fn upload(
    encoder: &mut wgpu::CommandEncoder,
    f: &Frame,
    image: &Image,
    r: &[u32; STRIDE],
) {
    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: f.uploads.as_ref().unwrap_or(&f.bytes),
            layout: wgpu::TexelCopyBufferLayout {
                offset: r[6] as u64,
                bytes_per_row: Some(r[7]),
                rows_per_image: Some(r[5]),
            },
        },
        wgpu::TexelCopyTextureInfo {
            texture: &image.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: r[2],
                y: r[3],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: r[4],
            height: r[5],
            depth_or_array_layers: 1,
        },
    );
}

pub(super) fn copy(encoder: &mut wgpu::CommandEncoder, a: &Image, b: &Image, r: &[u32; STRIDE]) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &a.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: r[3],
                y: r[4],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: &b.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: r[7],
                y: r[8],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: r[5],
            height: r[6],
            depth_or_array_layers: 1,
        },
    );
}

impl Port {
    pub(super) fn commit_mesh_updates(&self, encoder: &mut wgpu::CommandEncoder, f: &Frame) {
        for (id, [offset, size]) in &f.vertices {
            if *size != 0 {
                encoder.copy_buffer_to_buffer(
                    &f.floats,
                    *offset,
                    &self.meshes[id].vertex,
                    0,
                    *size,
                );
            }
        }
        for (id, [offset, size]) in &f.indices {
            if *size != 0 {
                encoder.copy_buffer_to_buffer(
                    &f.index_bytes,
                    *offset,
                    &self.meshes[id].index,
                    0,
                    *size,
                );
            }
        }
    }
}
