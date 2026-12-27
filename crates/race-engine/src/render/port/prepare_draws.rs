use super::*;

pub(super) struct StagedBuffers<'a> {
    pub(super) bytes: Buffer,
    pub(super) float_buffer: Buffer,
    pub(super) index_bytes: Buffer,
    pub(super) uploads: Option<wgpu::Buffer>,
    pub(super) uniform_groups: BTreeMap<u32, BindGroup>,
    pub(super) vertex_commits: BTreeMap<u32, [u64; 2]>,
    pub(super) index_commits: BTreeMap<u32, [u64; 2]>,
    pub(super) mesh_updates: MeshUpdates<'a>,
}

#[derive(Default)]
pub(super) struct MeshUpdates<'a> {
    vertices: BTreeMap<u32, Cow<'a, [f32]>>,
    indices: BTreeMap<u32, Cow<'a, [u8]>>,
}

fn restore_rows(rows: &[[u32; STRIDE]]) -> impl Iterator<Item = &[u32; STRIDE]> {
    // A maximum write replaces every earlier prefix for that mesh and stream.
    // Start at the last such write so only budgeted unions can become owned.
    let writes = rows.iter().enumerate().filter_map(|(i, r)| {
        let stream = match r[0] {
            3 | 8 => 3,
            4 | 9 => 4,
            _ => return None,
        };
        Some((i, (r[1], stream), r))
    });
    let mut last_max = BTreeMap::<_, (u32, usize)>::new();
    for (i, key, r) in writes.clone() {
        let best = last_max.entry(key).or_default();
        *best = (*best).max((r[3], i));
    }
    writes.filter_map(move |(i, key, r)| (i >= last_max[&key].1).then_some(r))
}

// Borrow the latest snapshot whenever it covers the whole updated prefix.
// Only a shorter write needs a separate union, retaining the earlier tail.
fn stage_prefix<'a, T: Copy>(prefix: &mut Cow<'a, [T]>, data: &'a [T]) {
    if data.len() >= prefix.len() {
        *prefix = Cow::Borrowed(data);
    } else {
        prefix.to_mut()[..data.len()].copy_from_slice(data);
    }
}

impl MeshUpdates<'_> {
    pub(super) fn commit(self, meshes: &mut BTreeMap<u32, Mesh>) {
        for (id, values) in self.vertices {
            meshes.get_mut(&id).unwrap().values[..values.len()].copy_from_slice(&values);
        }
        for (id, payload) in self.indices {
            let mesh = meshes.get_mut(&id).unwrap();
            for (i, b) in payload.chunks_exact(4).enumerate() {
                mesh.indices[i] = u32::from_le_bytes(b.try_into().unwrap());
            }
        }
    }
}

impl ImageRestore {
    fn patch(&mut self, size: [u32; 2], r: &[u32; STRIDE], bytes: &[u8]) -> Result<(), String> {
        let pixels = match self {
            ImageRestore::Raw { rgba, target, .. } => (!*target).then_some(rgba),
            ImageRestore::Encoded {
                layout,
                bytes,
                flip,
                base_rgba,
                ..
            } => {
                if base_rgba.is_none() {
                    *base_rgba = Some(rgba_mip(
                        layout[0],
                        &layout[10..13],
                        &bytes[..layout[12] as usize],
                        *flip,
                    )?);
                }
                base_rgba.as_mut()
            }
        };
        // Keep one bounded base-level image, never an accumulating dirty
        // journal. Aliases share it; other mips retain original contents.
        if let Some(rgba) = pixels {
            rgba.resize(size[0] as usize * size[1] as usize * 4, 0);
            for y in 0..r[5] as usize {
                let dst = ((r[3] as usize + y) * size[0] as usize + r[2] as usize) * 4;
                let src = r[6] as usize + y * r[7] as usize;
                rgba[dst..dst + r[4] as usize * 4]
                    .copy_from_slice(&bytes[src..src + r[4] as usize * 4]);
            }
        }
        Ok(())
    }
}

impl Port {
    pub(super) fn stage_buffers<'a>(
        &mut self,
        render_device: &RenderDevice,
        queue: &RenderQueue,
        rows: &mut Vec<[u32; STRIDE]>,
        floats: &'a [f32],
        bytes: &'a [u8],
        flags: u32,
        lowered: [f64; 2],
        semantic_bytes: usize,
    ) -> Result<StagedBuffers<'a>, String> {
        let device = render_device.wgpu_device();
        let mut float_data = floats.to_vec();
        let mut index_data = Vec::new();
        let mut mesh_updates = MeshUpdates::default();
        for r in restore_rows(rows) {
            let start = r[2] as usize;
            if r[0] == 3 || r[0] == 8 {
                stage_prefix(
                    mesh_updates.vertices.entry(r[1]).or_default(),
                    &floats[start..start + r[3] as usize],
                );
            } else {
                stage_prefix(
                    mesh_updates.indices.entry(r[1]).or_default(),
                    &bytes[start..start + r[3] as usize * 4],
                );
            }
        }
        // Draws still see every snapshot, including superseded prefixes.
        for r in rows.iter_mut() {
            if r[0] == 8 {
                r[0] = 3;
            }
            if r[0] == 4 || r[0] == 9 {
                let original = r[2] as usize;
                let payload = &bytes[original..original + r[3] as usize * 4];
                r[2] = index_data.len() as u32;
                index_data.extend_from_slice(payload);
                r[0] = 4;
            }
        }
        // A later short snapshot must not discard an earlier longer update.
        // Keep draw snapshots separate from the union committed for next frame
        // and device restoration. All retained mesh state belongs to Rust.
        let mut vertex_commits = BTreeMap::new();
        for (&id, prefix) in &mesh_updates.vertices {
            if let Cow::Owned(values) = prefix {
                let offset = float_data.len();
                float_data.extend_from_slice(values);
                vertex_commits.insert(id, [(offset * 4) as u64, (values.len() * 4) as u64]);
            }
        }
        let mut index_commits = BTreeMap::new();
        for (&id, prefix) in &mesh_updates.indices {
            if let Cow::Owned(payload) = prefix {
                let offset = index_data.len();
                index_data.extend_from_slice(payload);
                index_commits.insert(id, [offset as u64, payload.len() as u64]);
            }
        }
        // Clear/viewport values stay CPU-only; only actual vertex snapshots and
        // retained union commits belong in the GPU vertex arena.
        if flags & 1 != 0 {
            float_data = self.partition_vertices(rows, &float_data, &mut vertex_commits)?;
        }
        let float_bytes = if float_data.is_empty() {
            &[0; 4][..]
        } else {
            bytemuck::cast_slice(&float_data)
        };
        let index_slice = if index_data.is_empty() {
            &[0; 4][..]
        } else {
            &index_data
        };
        // CPU descriptors/index payloads never enter the retained UBO arena.
        // Dirty texture uploads are an ordered, frame-scoped copy source; a cold
        // atlas must not pin a multi-megabyte hot-frame uniform arena.
        let partitioned = if flags & 1 != 0 {
            Some(self.partition(rows, bytes)?)
        } else {
            None
        };
        // Only patch shared restore data after compaction accepts the frame.
        // Rewritten offsets address the same upload bytes the GPU will use.
        let upload_bytes = partitioned.as_ref().map_or(bytes, |p| p.1.as_slice());
        for r in rows.iter().filter(|r| r[0] == 5) {
            let image = &self.images[&r[1]];
            image
                .restore
                .lock()
                .unwrap()
                .patch(image.size, r, upload_bytes)?;
        }
        let uniform_bytes = partitioned.as_ref().map_or(bytes, |p| p.0.as_slice());
        let uploads = partitioned.as_ref().filter(|p| !p.1.is_empty()).map(|p| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Ordered dirty texture uploads"),
                contents: &p.1,
                usage: wgpu::BufferUsages::COPY_SRC,
            })
        });
        let upload_length = partitioned.as_ref().map_or(0, |p| p.1.len());
        let ([byte_buffer, float_buffer, index_bytes], allocs, writes) = if flags & 1 != 0 {
            let (buffers, metrics) = self.arena.upload(
                render_device,
                queue,
                uniform_bytes,
                float_bytes,
                index_slice,
            );
            (buffers, metrics[0], metrics[1])
        } else {
            let make = |label, contents, usage| {
                device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(label),
                        contents,
                        usage,
                    })
                    .into()
            };
            (
                [
                    make(
                        "M4 ordered uniform/index snapshots",
                        bytes,
                        wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_SRC,
                    ),
                    make(
                        "M4 ordered vertex snapshots",
                        float_bytes,
                        wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
                    ),
                    make(
                        "M4 index snapshots (GPU backend-safe)",
                        index_slice,
                        wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
                    ),
                ],
                0.,
                0.,
            )
        };
        self.submit_metrics = [
            lowered[0],
            lowered[1],
            semantic_bytes as f64,
            (uniform_bytes.len() + upload_length + float_bytes.len() + index_slice.len()) as f64,
            if flags & 1 == 0 {
                3.
            } else {
                f64::from(uploads.is_some())
            },
            allocs,
            writes,
            0.,
        ];
        Ok(StagedBuffers {
            bytes: byte_buffer,
            float_buffer,
            index_bytes,
            uploads,
            uniform_groups: BTreeMap::new(),
            vertex_commits,
            index_commits,
            mesh_updates,
        })
    }

    pub(super) fn prepare_draws(
        &mut self,
        device: &wgpu::Device,
        rows: &[[u32; STRIDE]],
        plan: &RenderPlan,
        flags: u32,
        byte_buffer: &Buffer,
        uniform_groups: &mut BTreeMap<u32, BindGroup>,
        vertex_commits: BTreeMap<u32, [u64; 2]>,
        index_commits: BTreeMap<u32, [u64; 2]>,
    ) -> (
        BTreeMap<u32, [u64; 2]>,
        BTreeMap<u32, [u64; 2]>,
        Vec<Option<Draw>>,
    ) {
        let mut vertices = BTreeMap::new();
        let mut indices = BTreeMap::new();
        let mut prepared = Vec::with_capacity(rows.len());
        for (row, r) in rows.iter().enumerate() {
            if r[0] != 1 {
                if r[0] == 3 {
                    vertices.insert(r[1], [r[2] as u64 * 4, r[3] as u64 * 4]);
                }
                if r[0] == 4 {
                    indices.insert(r[1], [r[2] as u64, r[3] as u64 * 4]);
                }
                prepared.push(None);
                continue;
            }
            let depth_format = image_depth_format(&self.images[&r[1]]);
            let key: Vec<u32> = std::iter::once(r[2])
                .chain(r[6..19].iter().copied())
                .chain(std::iter::once(u32::from(plan.raster_depth(row))))
                .chain(std::iter::once(u32::from(
                    depth_format == wgpu::TextureFormat::Depth16Unorm,
                )))
                .collect();
            let p = &self.programs[&r[2]];
            let pipeline = self
                .pipelines
                .entry(key)
                .or_insert_with(|| {
                    let component = |src, dst, equation| wgpu::BlendComponent {
                        src_factor: crate::world_gpu::blend(src),
                        dst_factor: crate::world_gpu::blend(dst),
                        operation: match equation {
                            1 => wgpu::BlendOperation::Subtract,
                            2 => wgpu::BlendOperation::ReverseSubtract,
                            3 => wgpu::BlendOperation::Min,
                            4 => wgpu::BlendOperation::Max,
                            _ => wgpu::BlendOperation::Add,
                        },
                    };
                    device
                        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                            label: Some("M4 original material raster state"),
                            layout: Some(&p.layout),
                            vertex: wgpu::VertexState {
                                module: &p.vertex,
                                entry_point: Some("main"),
                                compilation_options: Default::default(),
                                buffers: &[wgpu::VertexBufferLayout {
                                    array_stride: p.stride,
                                    step_mode: wgpu::VertexStepMode::Vertex,
                                    attributes: &p.attributes,
                                }],
                            },
                            fragment: Some(wgpu::FragmentState {
                                module: &p.fragment,
                                entry_point: Some("main"),
                                compilation_options: Default::default(),
                                targets: &[Some(wgpu::ColorTargetState {
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    blend: if r[6] != 0 {
                                        Some(wgpu::BlendState {
                                            color: component(r[7], r[8], r[17]),
                                            alpha: component(r[9], r[10], r[18]),
                                        })
                                    } else {
                                        None
                                    },
                                    write_mask: if r[16] != 0 {
                                        wgpu::ColorWrites::ALL
                                    } else {
                                        wgpu::ColorWrites::empty()
                                    },
                                })],
                            }),
                            primitive: wgpu::PrimitiveState {
                                front_face: if r[15] == 0 {
                                    wgpu::FrontFace::Cw
                                } else {
                                    wgpu::FrontFace::Ccw
                                },
                                cull_mode: match r[14] {
                                    0 => Some(wgpu::Face::Back),
                                    1 => Some(wgpu::Face::Front),
                                    _ => None,
                                },
                                ..Default::default()
                            },
                            depth_stencil: plan.raster_depth(row).then(|| {
                                wgpu::DepthStencilState {
                                    format: depth_format,
                                    depth_write_enabled: r[11] != 0 && r[13] != 0,
                                    depth_compare: if r[11] != 0 {
                                        crate::world_gpu::depth(r[12])
                                    } else {
                                        wgpu::CompareFunction::Always
                                    },
                                    stencil: Default::default(),
                                    bias: Default::default(),
                                }
                            }),
                            multisample: Default::default(),
                            multiview: None,
                            cache: None,
                        })
                        .into()
                })
                .clone();
            let groups = if flags & 1 != 0 {
                &mut self.arena.groups
            } else {
                &mut *uniform_groups
            };
            if !groups.contains_key(&r[2]) {
                self.submit_metrics[7] += 1.;
            }
            let uniforms = groups
                .entry(r[2])
                .or_insert_with(|| {
                    device
                        .create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("M4 draw uniforms"),
                            layout: &p.uniforms,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: byte_buffer,
                                    offset: 0,
                                    size: NonZeroU64::new(p.bytes),
                                }),
                            }],
                        })
                        .into()
                })
                .clone();
            let mut entries = vec![];
            for (i, read) in plan.samples(row).iter().enumerate() {
                let image = &self.images[&read.image];
                entries.push(wgpu::BindGroupEntry {
                    binding: i as u32 * 2,
                    resource: wgpu::BindingResource::TextureView(&image.view),
                });
                entries.push(wgpu::BindGroupEntry {
                    binding: i as u32 * 2 + 1,
                    resource: wgpu::BindingResource::Sampler(&image.sampler),
                });
            }
            let image_key: Vec<_> = std::iter::once(r[2])
                .chain(plan.samples(row).iter().map(|read| read.image))
                .collect();
            let images = self
                .image_groups
                .entry(image_key)
                .or_insert_with(|| {
                    device
                        .create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("M4 draw texture bindings"),
                            layout: &p.images,
                            entries: &entries,
                        })
                        .into()
                })
                .clone();
            prepared.push(Some(Draw {
                pipeline,
                uniforms,
                images,
                vertex: vertices.get(&r[3]).copied(),
                index: indices.get(&r[3]).copied(),
            }));
        }
        vertices.extend(vertex_commits);
        indices.extend(index_commits);
        (vertices, indices, prepared)
    }

    pub(super) fn prepare_panel_viewports(
        &self,
        device: &wgpu::Device,
        rows: &[[u32; STRIDE]],
        floats: &[f32],
    ) -> Result<(BTreeMap<usize, BindGroup>, u64), String> {
        let mut panel_viewports = BTreeMap::new();
        let scopes: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r[0] == 11 && r[8] == 2)
            .collect();
        if !scopes.is_empty() {
            let stride = device.limits().min_uniform_buffer_offset_alignment.max(16) as usize;
            let length = stride
                .checked_mul(scopes.len())
                .filter(|size| *size <= MAX_BYTES)
                .ok_or("Panel viewport buffer budget")?;
            let mut data = vec![0u8; length];
            for (slot, (_, r)) in scopes.iter().enumerate() {
                let value = crate::panel_viewport::transform(
                    [r[3], r[4], r[5], r[6]],
                    &floats[r[7] as usize..r[7] as usize + 6],
                )
                .map_err(fail)?;
                data[slot * stride..slot * stride + 16]
                    .copy_from_slice(bytemuck::cast_slice(&value));
            }
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Frame panel viewports"),
                contents: &data,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            for (slot, (index, _)) in scopes.iter().enumerate() {
                panel_viewports.insert(
                    *index,
                    crate::world_gpu::viewport_group(
                        device,
                        &self.viewport_layout,
                        &buffer,
                        (slot * stride) as u64,
                    ),
                );
            }
        }
        Ok((panel_viewports, scopes.len() as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at01_shared_full_snapshots_avoid_transient_mesh_clones() {
        // Scale down the shared input so a regression cannot exhaust memory.
        let floats = [1.0_f32; 4096];
        let full = floats.len() as u32;
        let mut rows = Vec::new();
        for (kind, count) in [(3, full), (8, 4), (3, full)] {
            for id in 1..=32 {
                let mut row = [0; STRIDE];
                row[..4].copy_from_slice(&[kind, id, 0, count]);
                rows.push(row);
            }
        }
        let mut prefixes = BTreeMap::new();
        let mut peak = 0;
        for r in restore_rows(&rows) {
            stage_prefix(prefixes.entry(r[1]).or_default(), &floats[..r[3] as usize]);
            let owned = prefixes
                .values()
                .filter(|v| matches!(v, Cow::Owned(_)))
                .count();
            peak = peak.max(owned);
        }
        assert_eq!(prefixes.len(), 32);
        assert_eq!(peak, 0);
    }

    // Red then blue on the base, blue then red in the cropped tail.
    fn as09_mips(kind: u32) -> (Vec<u32>, Vec<u8>, Vec<u8>) {
        let block = if kind == 1 { 8 } else { 16 };
        let layout = vec![
            kind, 4, 4, 2, 1001, 1002, 1008, 1006, 4, 2, 4, 4, block, 2, 2, block,
        ];
        let mut bytes = Vec::new();
        for rows in [[0, 0, 0x55, 0x55], [0x55, 0, 0, 0]] {
            match kind {
                2 => bytes.extend([0x11; 8]),
                3 => bytes.extend([17, 0, 0, 0, 0, 0, 0, 0]),
                _ => {}
            }
            bytes.extend([0, 0xf8, 0x1f, 0]);
            bytes.extend(rows);
        }
        let alpha = if kind == 1 { 255 } else { 17 };
        let red = [255, 0, 0, alpha];
        let blue = [0, 0, 255, alpha];
        let flipped = [blue.repeat(8), red.repeat(8), red.repeat(2), blue.repeat(2)].concat();
        (layout, bytes, flipped)
    }

    #[test]
    fn as09_bc_upload_flips_each_mip_like_rgba() {
        for kind in 1..=3 {
            let (layout, bytes, expected) = as09_mips(kind);
            let mut rgba = layout.clone();
            rgba[0] = 0;
            rgba[12] = 64;
            rgba[15] = 16;
            let original = [
                &expected[32..64],
                &expected[..32],
                &expected[72..],
                &expected[64..72],
            ]
            .concat();
            let (reference, _) = encoded_upload(&rgba, &original, true, None).unwrap();
            assert_eq!(reference.data, expected);
            let (source, _) = encoded_upload(&layout, &bytes, true, None).unwrap();
            assert_eq!(source.layout, reference.layout);
            assert_eq!(source.data, reference.data);
        }
    }

    #[test]
    fn as09_bc_patch_and_restore_keep_upload_coordinates() {
        for kind in 1..=3 {
            let (layout, bytes, mut expected) = as09_mips(kind);
            let mut recipe = ImageRestore::Encoded {
                layout,
                bytes,
                flip: true,
                srgb: false,
                base_rgba: None,
            };
            let mut row = [0; STRIDE];
            row[..8].copy_from_slice(&[5, 1, 1, 0, 1, 1, 0, 256]);
            for y in [0, 2] {
                row[3] = y;
                let pixel = [1, 2, 3, y as u8];
                recipe.patch([4, 4], &row, &pixel).unwrap();
                let start = y as usize * 16 + 4;
                expected[start..start + 4].copy_from_slice(&pixel);
                let ImageRestore::Encoded {
                    layout,
                    bytes,
                    flip,
                    base_rgba,
                    ..
                } = &recipe
                else {
                    unreachable!()
                };
                assert_eq!(base_rgba.as_deref().unwrap(), &expected[..64]);
                let (restored, overlay) =
                    encoded_upload(layout, bytes, *flip, base_rgba.as_deref()).unwrap();
                assert!(overlay.is_none());
                assert_eq!(restored.data, expected);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn offscreen_device() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn as09_rejected_uploads_preserve_shared_restore_and_pending_frame() {
        rejected_uploads(false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn at01_rejected_uploads_preserve_mesh_and_rebuild() {
        rejected_uploads(true);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn rejected_uploads(update_mesh: bool) {
        use bevy::render::renderer::WgpuWrapper;

        let (device, queue) = offscreen_device();
        let mut port = Port::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let (layout, bytes, mut expected) = as09_mips(1);
        let image = port
            .encoded_image(&device, &queue, &layout, &bytes, true, false, None)
            .unwrap();
        let alias = port.alias_image(&device, image, 1003, 1001).unwrap();
        let target = port
            .image(&device, &queue, 4, 4, &layout[4..8], &[], true)
            .unwrap();
        let values = [-0.0f32, 1., 2., 3., 4., 5.];
        let indices = [1, 0, 1];
        let mesh = port.geometry(&device, &values, &indices, 3).unwrap();
        let device = RenderDevice::from(device);
        let queue = RenderQueue(Arc::new(WgpuWrapper::new(queue)));
        let prepare = |port: &mut Port, commands: &[u32], floats: &[f32], bytes: &[u8]| {
            port.prepare(
                &device,
                &queue,
                commands,
                floats,
                bytes,
                target,
                &[],
                1,
                &BTreeSet::new(),
                &BTreeSet::new(),
                &BTreeMap::new(),
                &BTreeMap::new(),
                false,
            )
        };
        let mut row = [0; STRIDE];
        row[..8].copy_from_slice(&[5, image, 0, 0, 1, 1, 256, 256]);
        let mut input = [0; 512];
        input[256..260].copy_from_slice(&[1, 2, 3, 4]);
        prepare(&mut port, &row, &[], &input).unwrap();
        expected[..4].copy_from_slice(&input[256..260]);
        let frame = port.frame.as_ref().unwrap();
        let uploads = frame.uploads.clone().unwrap();
        let plan = frame.plan.summary();
        let commands = frame.commands.clone();
        assert_eq!(commands[0][6], 0);

        // Padding keeps the BC fixture tiny while two overlapping, individually
        // valid 36 MiB source ranges require 72 MiB after compaction.
        let size = 36 * 1024 * 1024;
        row[..8].copy_from_slice(&[5, alias, 0, 0, 4, 4, 0, size / 4]);
        let mut second = row;
        second[6] = 256;
        let input = vec![0; size as usize + 256];
        let mut rejected = Vec::new();
        if update_mesh {
            let mut vertices = [0; STRIDE];
            vertices[..4].copy_from_slice(&[8, mesh, 0, 3]);
            let mut elements = [0; STRIDE];
            elements[..4].copy_from_slice(&[9, mesh, 0, 2]);
            rejected.extend([vertices, elements]);
        }
        rejected.extend([row, second]);
        assert_eq!(
            prepare(&mut port, &rejected.concat(), &[0., 7., 8.], &input).unwrap_err(),
            "Compacted upload budget"
        );
        let frame = port.frame.as_ref().unwrap();
        assert_eq!(frame.commands, commands);
        assert_eq!(frame.uploads.as_ref(), Some(&uploads));
        assert_eq!(frame.plan.summary(), plan);
        let restore = port.images[&image].restore.lock().unwrap();
        let ImageRestore::Encoded { base_rgba, .. } = &*restore else {
            unreachable!()
        };
        assert_eq!(base_rgba.as_deref(), Some(&expected[..64]));
        drop(restore);
        let check_mesh = |port: &Port| {
            let retained = &port.meshes[&mesh];
            assert_eq!(
                bytemuck::cast_slice::<_, u32>(&retained.values),
                values.map(f32::to_bits)
            );
            assert_eq!(retained.indices, indices);
        };
        check_mesh(&port);
        let rebuilt = RestoreRecipe::capture(port)
            .rebuild(
                device.wgpu_device(),
                &queue,
                wgpu::TextureFormat::Rgba8Unorm,
            )
            .unwrap();
        check_mesh(&rebuilt);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn at01_full_then_short_updates_keep_draw_offsets_and_commit_union() {
        use bevy::render::renderer::WgpuWrapper;

        let (device, queue) = offscreen_device();
        let mut port = Port::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let target = port
            .image(&device, &queue, 4, 4, &[1001, 1001, 1006, 1006], &[], true)
            .unwrap();
        let program = port
            .program(
                &device,
                include_str!("../../frame-clear.vert.glsl"),
                include_str!("../../frame-clear.frag.glsl"),
                32,
                &[0, 3],
                0,
                &[],
            )
            .unwrap();
        let device = RenderDevice::from(device);
        let queue = RenderQueue(Arc::new(WgpuWrapper::new(queue)));
        let floats = [
            0., 0., 4., 4., 0., 1., 1., 2., 3., 4., 5., 6., 7., 8., 9., -1., -2., -3.,
        ];
        let mut bytes = [0; 256];
        for (chunk, index) in bytes.chunks_exact_mut(4).zip([2u32, 1, 2, 0, 0, 0]) {
            chunk.copy_from_slice(&index.to_le_bytes());
        }
        for flags in [0, 1] {
            let mesh = port
                .geometry(device.wgpu_device(), &[0.; 9], &[0; 3], 3)
                .unwrap();
            let update = |kind, offset, len| {
                let mut row = [0; STRIDE];
                row[..4].copy_from_slice(&[kind, mesh, offset, len]);
                row
            };
            let mut draw = [0; STRIDE];
            draw[..6].copy_from_slice(&[1, target, program, mesh, 0, 3]);
            draw[12] = 8;
            draw[21..25].copy_from_slice(&[0, 0, 4, 4]);
            let mut short = draw;
            short[5] = 1;
            let prepare = |port: &mut Port, commands: &[u32]| {
                port.prepare(
                    &device,
                    &queue,
                    commands,
                    &floats,
                    &bytes,
                    target,
                    &[],
                    flags,
                    &BTreeSet::new(),
                    &BTreeSet::new(),
                    &BTreeMap::new(),
                    &BTreeMap::new(),
                    false,
                )
                .unwrap();
            };
            let mut commands = [
                update(3, 6, 9),
                update(4, 0, 3),
                draw,
                update(8, 15, 3),
                update(9, 12, 1),
                short,
            ]
            .concat();
            prepare(&mut port, &commands);
            let frame = port.frame.as_ref().unwrap();
            let first = frame.prepared[2].as_ref().unwrap();
            let second = frame.prepared[5].as_ref().unwrap();
            let base = if flags == 0 { 24 } else { 0 };
            assert_eq!(first.vertex, Some([base, 36]));
            assert_eq!(first.index, Some([0, 12]));
            assert_eq!(second.vertex, Some([base + 36, 12]));
            assert_eq!(second.index, Some([12, 4]));
            assert_eq!(frame.vertices[&mesh], [base + 48, 36]);
            assert_eq!(frame.indices[&mesh], [16, 12]);
            assert_eq!(
                port.meshes[&mesh].values,
                [-1., -2., -3., 4., 5., 6., 7., 8., 9.]
            );
            assert_eq!(port.meshes[&mesh].indices, [0, 1, 2]);

            // Superseding the short updates only changes the restore source.
            commands.extend(update(3, 6, 9));
            commands.extend(update(4, 0, 3));
            prepare(&mut port, &commands);
            let frame = port.frame.as_ref().unwrap();
            let short = frame.prepared[5].as_ref().unwrap();
            assert_eq!(short.vertex, Some([base + 36, 12]));
            assert_eq!(short.index, Some([12, 4]));
            assert_eq!(frame.vertices[&mesh], [base, 36]);
            assert_eq!(frame.indices[&mesh], [16, 12]);
            assert_eq!(port.meshes[&mesh].values, floats[6..15]);
            assert_eq!(port.meshes[&mesh].indices, [2, 1, 2]);
        }
    }

    #[test]
    fn as09_bc_preserves_compressed_fast_path_and_single_mip_count() {
        let (mut layout, mut bytes, expected) = as09_mips(1);
        layout.truncate(13);
        layout[3] = 1;
        layout[9] = 3;
        bytes.truncate(8);
        let (plain, _) = encoded_upload(&layout, &bytes, false, None).unwrap();
        assert_eq!(plain.layout, layout);
        assert_eq!(plain.data, bytes);
        let (flipped, _) = encoded_upload(&layout, &bytes, true, None).unwrap();
        assert_eq!(flipped.layout[3], 1);
        assert_eq!(flipped.layout[9], 2);
        assert_eq!(flipped.data, expected[..64]);
    }

    #[test]
    fn as09_bc_budget_includes_decoded_tail() {
        let layout = [
            1, 4096, 4096, 2, 1001, 1001, 1008, 1006, 1, 0, 4096, 4096, 8388608, 2048, 2048,
            2097152,
        ];
        let bytes = vec![0; 8388608 + 2097152];
        assert_eq!(
            encoded_upload(&layout, &bytes, true, None).err().as_deref(),
            Some("M4 decoded texture budget")
        );
    }
}
