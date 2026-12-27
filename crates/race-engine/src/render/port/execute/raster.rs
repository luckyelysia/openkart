use super::*;

impl Port {
    /// Encode the clear and compatible draws, returning the first unconsumed row.
    pub(super) fn encode_raster_batch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        world: &bevy::prelude::World,
        f: &Frame,
        mut i: usize,
        attachment: &render_plan::AttachmentStep,
        target_id: u32,
        image: &Image,
    ) -> usize {
        let r = &f.commands[i];
        let clear = r[0] == 0;
        // Full-target clear is fast. Scoped clears are submitted as ordinary
        // solid/depth draws by the host, preserving its original clip.
        let color = if attachment.color == AttachmentLoad::Clear {
            let c = &f.values[r[3] as usize..r[3] as usize + 4];
            wgpu::LoadOp::Clear(wgpu::Color {
                r: c[0] as f64,
                g: c[1] as f64,
                b: c[2] as f64,
                a: c[3] as f64,
            })
        } else {
            wgpu::LoadOp::Load
        };
        let depth = if attachment.depth == AttachmentLoad::Clear {
            wgpu::LoadOp::Clear(1.)
        } else {
            wgpu::LoadOp::Load
        };
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("M4 ordered view/pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &image.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: color,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: f.plan.raster_depth(i).then(|| {
                wgpu::RenderPassDepthStencilAttachment {
                    view: image.depth.as_ref().unwrap(),
                    depth_ops: Some(wgpu::Operations {
                        load: depth,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        if clear {
            i += 1;
        }
        let mut pass = TrackedRenderPass::new(world.resource::<RenderDevice>(), pass);
        let mut last_index = None;
        let mut last_viewport = None;
        let mut last_scissor = None;
        while i < f.commands.len() {
            let r = &f.commands[i];
            if r[0] == 3 || r[0] == 4 {
                i += 1;
                continue;
            }
            if r[0] != 1 || r[1] != target_id {
                break;
            }
            if r[5] != 0 && r[23] != 0 && r[24] != 0 {
                let draw = f.prepared[i].as_ref().unwrap();
                let m = &self.meshes[&r[3]];
                let v = &f.values[r[20] as usize..r[20] as usize + 6];
                let (index, index_offset, index_size) = draw
                    .index
                    .map_or((&m.index, 0, m.index.size()), |[offset, size]| {
                        (&f.index_bytes, offset, size)
                    });
                // Bevy 0.17 tracks the index buffer ID and offset, but not the
                // slice length. Invalidate only when those two keys collide.
                if last_index.is_some_and(|(id, offset, size)| {
                    id == index.id() && offset == index_offset && size != index_size
                }) {
                    pass.wgpu_pass();
                }
                pass.set_render_pipeline(&draw.pipeline);
                let viewport: [u32; 6] = std::array::from_fn(|j| v[j].to_bits());
                if last_viewport != Some(viewport) {
                    pass.set_viewport(v[0], v[1], v[2], v[3], v[4], v[5]);
                    last_viewport = Some(viewport);
                }
                let scissor = [r[21], r[22], r[23], r[24]];
                if last_scissor != Some(scissor) {
                    pass.set_scissor_rect(r[21], r[22], r[23], r[24]);
                    last_scissor = Some(scissor);
                }
                pass.set_bind_group(0, &draw.uniforms, &[r[19]]);
                pass.set_bind_group(1, &draw.images, &[]);
                let (vertex, offset, size) = draw
                    .vertex
                    .map_or((&m.vertex, 0, m.vertex.size()), |[offset, size]| {
                        (&f.floats, offset, size)
                    });
                pass.set_vertex_buffer(0, vertex.slice(offset..offset + size));
                pass.set_index_buffer(
                    index.slice(index_offset..index_offset + index_size),
                    index_offset,
                    wgpu::IndexFormat::Uint32,
                );
                last_index = Some((index.id(), index_offset, index_size));
                pass.draw_indexed(r[4]..r[4] + r[5], 0, 0..1);
            }
            i += 1;
        }
        i
    }
}
