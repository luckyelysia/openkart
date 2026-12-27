//! Ordered uploads for a view within its current resource generation.
#[cfg(target_os = "macos")]
use super::uploads;
use super::{
    asset_leases, interleave_into, prepare_dense_uniforms,
    uniform_publication::{stage_uniform_row, uniform_base_row, uniform_prefix_current},
    DeviceAssets, GeometryLease, GpuWorld,
};
use crate::{
    gpu_publication::{Domains, Publication, Token},
    world_scene::RenderScene,
};

impl GpuWorld {
    pub fn update(
        &mut self,
        model: &RenderScene<'_>,
        queue: &wgpu::Queue,
        gpu_generation: u64,
        publication: Option<Publication>,
        #[cfg(target_os = "macos")] staging: (&wgpu::Device, &mut uploads::Uploads),
    ) -> Result<(), &'static str> {
        #[cfg(target_os = "macos")]
        let writes = &mut uploads::Writer {
            device: staging.0,
            queue,
            uploads: staging.1,
        };
        #[cfg(not(target_os = "macos"))]
        let writes = queue;
        let token = Token {
            revision: model.view.revision,
            resource_generation: model.view.resource_generation,
        };
        // Only a successful view publication advances Token. Writer-domain
        // notifications may precede a partial failure and cannot publish it.
        if !self.publication.needs_prepare(gpu_generation, token) {
            return Ok(());
        }
        // A new token can change order, batch keys or uniform offsets. Failed
        // updates also invalidate old queues, while retaining their capacity.
        self.prepared_phases = 0;
        for phase in &mut self.phases {
            phase.items.clear();
        }
        let required = self
            .domain_cursor
            .required(gpu_generation, token, publication);
        self.validate_sources(model, gpu_generation, required)?;

        #[cfg(feature = "diagnostics")]
        let texture_refresh_trace = crate::diagnostics::span(14);
        if let (Some(gpu), Some(blur)) = (&mut self.blur, model.instance.blur) {
            gpu.plan = blur.plan.clone();
        }
        if let Some(drift) = &mut self.drift_ext {
            drift.update(model, queue);
        }
        if required.intersects(Domains::TEXTURE) {
            self.upload_textures(model, queue)?;
        }

        #[cfg(feature = "diagnostics")]
        drop(texture_refresh_trace);
        let mut uniform_staging = None;
        if required.intersects(Domains::UNIFORMS) {
            #[cfg(feature = "diagnostics")]
            let uniform_stage_trace = crate::diagnostics::span(15);
            let staged = self.stage_uniforms(model)?;
            #[cfg(feature = "diagnostics")]
            drop(uniform_stage_trace);
            uniform_staging = Some(staged);
        }
        #[cfg(feature = "diagnostics")]
        let geometry_upload_trace = crate::diagnostics::span(16);
        // Membership is fixed for this resource generation, in original index
        // order. Actor/morph/bank registration happens before sealing; late FX
        // registration and event expansion must advance resource_generation.
        // This replaces the old full scan with its cached GPU-dynamic predicate.
        // Domain notifications skip unrelated output classes; within affected
        // classes the original ordered accepted-prefix checks remain mandatory.
        if required.intersects(Domains::GEOMETRY | Domains::PALETTE)
            && self.initial_geometry != Some(token)
        {
            self.upload_geometry(model, required, writes)?;
        }
        #[cfg(feature = "diagnostics")]
        drop(geometry_upload_trace);
        #[cfg(feature = "diagnostics")]
        let _uniform_finish_trace = crate::diagnostics::span(17);
        if required.intersects(Domains::GEOMETRY | Domains::ORDER) {
            for (i, d) in model.instance.draws.iter().enumerate() {
                self.draws[i] = (d.geometry, d.first, d.count);
            }
        }
        // Expand with the original arithmetic before splitting exact words into
        // camera/object/material banks. Per-draw projections and texture
        // inheritance remain addressable; only identical packed rows share slots.
        if let Some((was_current, changed)) = uniform_staging {
            // Exact equality includes row count and a successful prior upload.
            // The draw-to-slot mapping and fog selection still publish below.
            let uploaded = self.parameters.stage_and_upload(
                writes,
                &self.uniform_values,
                was_current && changed.is_none(),
            )?;
            #[cfg(feature = "diagnostics")]
            crate::diagnostics::upload_writes(
                0,
                model.instance.draws.len() * 512,
                uploaded.uploaded_bytes.iter().sum(),
                uploaded
                    .uploaded_bytes
                    .iter()
                    .filter(|bytes| **bytes != 0)
                    .count(),
            );
            #[cfg(not(feature = "diagnostics"))]
            let _ = uploaded;
            self.uniform_current = true;
            std::mem::swap(&mut self.uniform_slots, &mut self.uniform_staged_slots);
            self.fog_profiles.accept();
        }
        if required.intersects(Domains::ORDER | Domains::TRANSFORM) {
            self.order.clone_from(&model.view.order);
            self.flips.clone_from(&model.view.flips);
        }
        self.initial_geometry = None;
        self.revision = model.view.revision;
        self.domain_cursor
            .prepared(gpu_generation, token, publication);
        self.publication.prepared(gpu_generation, token);
        Ok(())
    }

    fn validate_sources(
        &self,
        model: &RenderScene<'_>,
        gpu_generation: u64,
        required: Domains,
    ) -> Result<(), &'static str> {
        // Resource-generation changes rebuild the view. Within one generation
        // a static source is immutable: never ACK new columns with an old
        // allocation merely because its metadata is still ready.
        if required.intersects(Domains::GEOMETRY | Domains::PALETTE) {
            if model.instance.geometries.len() != self.geometries.len() {
                return Err("Native geometry membership changed without resource generation");
            }
            for (lease, source) in self.geometries.iter().zip(model.instance.geometries) {
                if let GeometryLease::Standard(lease) = lease {
                    if !lease.matches(source, gpu_generation) {
                        return Err(
                            "Immutable MeshAllocator source changed without resource generation",
                        );
                    }
                }
            }
        }
        if required.intersects(Domains::TEXTURE) {
            if model.assets.textures.len() != self.textures.len() {
                return Err("Native image membership changed without resource generation");
            }
            for (index, binding) in self.textures.iter().enumerate() {
                let texture = model.texture(index).ok_or("Texture publication missing")?;
                if !DeviceAssets::binding_target_matches(binding, texture.borrowed_target) {
                    return Err("Borrowed target changed without resource generation");
                }
                if let Some(source) = asset_leases::immutable_image_source(
                    &model.assets.textures,
                    model.instance.dynamic_textures,
                    model.instance.texture_overrides,
                    index,
                ) {
                    if !DeviceAssets::binding_source_matches(binding, source) {
                        return Err(
                            "Immutable GpuImage source changed without resource generation",
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn upload_textures(
        &mut self,
        model: &RenderScene<'_>,
        queue: &wgpu::Queue,
    ) -> Result<(), &'static str> {
        for (index, (image, revision)) in &mut self.dynamic_images {
            let current = *model
                .instance
                .dynamic_textures
                .get(index)
                .ok_or("Coating GPU texture revision missing")?;
            if *revision != current {
                let source = model.texture(*index).ok_or("Texture publication missing")?;
                if source.borrowed_target.is_some() {
                    return Err("Borrowed Port target cannot accept CPU texture uploads");
                }
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: image,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &source.data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(source.layout[1] * 4),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: source.layout[1],
                        height: source.layout[2],
                        depth_or_array_layers: 1,
                    },
                );
                *revision = current;
            }
        }
        Ok(())
    }

    fn stage_uniforms(
        &mut self,
        model: &RenderScene<'_>,
    ) -> Result<(bool, Option<std::ops::Range<usize>>), &'static str> {
        // Preserve complete ordered texture validation before coating/row
        // expansion. Scratch slots do not replace the accepted GPU mapping
        // until the original queue publication succeeds.
        prepare_dense_uniforms(
            &model.view.order,
            |draw| model.instance.materials[model.instance.draws[draw].material].values[0] as i32,
            &mut self.resolved,
            &mut self.uniform_inheritance,
            &mut self.uniform_staged_slots,
            &mut self.uniform_draws,
        )?;
        if let Some(drift) = &mut self.drift_ext {
            drift.prepare_draw_groups(model, &self.uniform_draws, &self.resolved);
        }
        // Only visible unique draw rows are shader-addressable. Hidden old tail
        // data need not be zeroed because no accepted binding points to it.
        // Duplicated draws keep the old shared-row semantics and cannot grow
        // the publication beyond the sealed GPU capacity of model.instance.draws.len().
        let words = self.uniform_draws.len() * 128;
        let was_current =
            uniform_prefix_current(self.uniform_current, self.uniform_values.len(), words);
        self.uniform_current = false;
        self.uniform_values.resize(words, 0.);
        let mut changed = None;
        let rotation = [
            1.,
            0.,
            0.,
            0.,
            0.,
            6.123233995736766e-17,
            1.,
            0.,
            0.,
            -1.,
            6.123233995736766e-17,
            0.,
            0.,
            0.,
            0.,
            1.,
        ];
        for (slot, i) in self.uniform_draws.iter().enumerate() {
            let mut expanded = [0f32; 128];
            self.expand_uniform(model, *i, &rotation, &mut expanded)?;
            let material = model.instance.draws[*i].material;
            expanded[124..128].copy_from_slice(model.view.toon_tints.get(*i).unwrap_or(&[0.; 4]));
            self.fog_profiles.stage(
                *i,
                if self.fog_variants == 2 {
                    self.material_fog_modes[material]
                } else {
                    None
                },
                &expanded,
            );
            stage_uniform_row(
                &mut self.uniform_values,
                slot * 128,
                &expanded,
                &mut changed,
            );
        }
        Ok((was_current, changed))
    }

    fn expand_uniform(
        &self,
        model: &RenderScene<'_>,
        i: usize,
        rotation: &[f64; 16],
        expanded: &mut [f32; 128],
    ) -> Result<(), &'static str> {
        let base = uniform_base_row(&model.view.uniforms, i, self.uniform_inheritance[i]);
        expanded[..64].copy_from_slice(&base);
        expanded[96] = model.view.viewport[0] as f32;
        expanded[97] = model.view.viewport[1] as f32;
        if base[60] == 5. || base[60] == 8. || base[60] == 9. {
            for k in 0..16 {
                expanded[64 + k] = model.view.draw_world[i][k] as f32;
            }
        }
        if base[60] == 8. || base[60] == 9. {
            let material = model.instance.draws[i].material;
            let maps = model
                .instance
                .drift_pbr
                .as_ref()
                .and_then(|config| config.material_maps.get(material));
            expanded[104..108].copy_from_slice(&[
                model.view.camera_world[12] as f32,
                model.view.camera_world[13] as f32,
                model.view.camera_world[14] as f32,
                if maps.is_some_and(|slots| slots.reflection >= 0) {
                    1.
                } else {
                    0.
                },
            ]);
            expanded[110] = maps.map_or(0., |slots| slots.emissive_strength);
            if base[50] == 2. {
                let subsurface = maps.and_then(|slots| slots.subsurface).unwrap_or([1.0; 4]);
                expanded[100..104].copy_from_slice(&subsurface);
            }
        }
        if [1., 7.].contains(&base[60]) {
            let material = &model.instance.materials[model.instance.draws[i].material];
            let world = *model
                .view
                .coating_world
                .get(i)
                .ok_or("Coating matrix publication missing")?;
            let client = if material.values[26] == 1.
                && model.instance.draws[i]
                    .source
                    .scene()
                    .is_some_and(|source| source < model.instance.source_count)
            {
                model.view.draw_client[i]
            } else {
                openkart_simulation::app_runtime::matrix_multiply(*rotation, world)
            };
            for k in 0..16 {
                expanded[64 + k] = client[k] as f32;
            }
            if let Some(coating) =
                &model.instance.materials[model.instance.draws[i].material].coating
            {
                let inverse = openkart_simulation::app_runtime::matrix_inverse(client);
                for k in 0..16 {
                    expanded[80 + k] = inverse[k] as f32;
                }
                expanded[100..104].copy_from_slice(&[
                    coating[2] as f32,
                    coating[3] as f32,
                    coating[4] as f32,
                    coating[1] as f32,
                ]);
                expanded[104..108].copy_from_slice(&[
                    model.view.camera_world[12] as f32,
                    -model.view.camera_world[14] as f32,
                    model.view.camera_world[13] as f32,
                    coating[0] as f32,
                ]);
                expanded[108..110].copy_from_slice(&[coating[5] as f32, coating[6] as f32]);
            }
        }
        Ok(())
    }

    fn upload_geometry(
        &mut self,
        model: &RenderScene<'_>,
        required: Domains,
        #[cfg(not(target_os = "macos"))] writes: &wgpu::Queue,
        #[cfg(target_os = "macos")] writes: &mut uploads::Writer<'_>,
    ) -> Result<(), &'static str> {
        for &i in &self.dynamic_geometries {
            let g = &model.instance.geometries[i];
            let gpu = self.geometries[i].custom()?;
            if g.vertices.len() / 9 > g.vertex_capacity || g.indices.len() > g.index_capacity {
                return Err("Dynamic actor geometry capacity");
            }
            // GPU skin uses its immutable rest/attribute buffer, so the
            // per-frame CPU-interleaved vertices were computed but unused.
            if required.intersects(Domains::GEOMETRY) && g.skin.is_none() {
                let target = &gpu.vertices;
                let columns = [g.vertices.revision(), g.normals.revision()];
                let bytes = g.vertices.len() / 9 * 12 * 4;
                if self
                    .geometry_uploads
                    .matches_revision(i, 1, columns, bytes, target.size())
                {
                    #[cfg(feature = "diagnostics")]
                    crate::diagnostics::upload(1, bytes, 0);
                } else if bytes != 0 {
                    interleave_into(g, &mut self.vertex_scratch);
                    let vertices = bytemuck::cast_slice(&self.vertex_scratch);
                    let write = !self.geometry_uploads.matches(i, 1, vertices, target.size());
                    if write {
                        writes.write_buffer(target, 0, vertices);
                        self.geometry_uploads.accept(i, 1, vertices, target.size());
                    }
                    self.geometry_uploads
                        .accept_revision(i, 1, columns, bytes, target.size());
                    #[cfg(feature = "diagnostics")]
                    crate::diagnostics::upload(
                        1,
                        vertices.len(),
                        if write { vertices.len() } else { 0 },
                    );
                }
            }
            if required.intersects(Domains::GEOMETRY) && !g.indices.is_empty() {
                let target = &gpu.indices;
                let indices = bytemuck::cast_slice(&g.indices);
                let columns = [g.indices.revision(), Some(0)];
                let write = !self.geometry_uploads.matches_revision(
                    i,
                    2,
                    columns,
                    indices.len(),
                    target.size(),
                ) && !self.geometry_uploads.matches(i, 2, indices, target.size());
                if write {
                    writes.write_buffer(target, 0, indices);
                    self.geometry_uploads.accept(i, 2, indices, target.size());
                }
                self.geometry_uploads
                    .accept_revision(i, 2, columns, indices.len(), target.size());
                #[cfg(feature = "diagnostics")]
                crate::diagnostics::upload(2, indices.len(), if write { indices.len() } else { 0 });
            }
            if required.intersects(Domains::PALETTE) {
                if let (Some(skin), Some(data)) = (&gpu.skin, &g.skin) {
                    let palette = bytemuck::cast_slice(&data.palette);
                    let columns = [data.palette.revision(), Some(0)];
                    let write =
                        !self.geometry_uploads.matches_revision(
                            i,
                            3,
                            columns,
                            palette.len(),
                            skin.palette.size(),
                        ) && !self
                            .geometry_uploads
                            .matches(i, 3, palette, skin.palette.size());
                    if write {
                        writes.write_buffer(&skin.palette, 0, palette);
                        self.geometry_uploads
                            .accept(i, 3, palette, skin.palette.size());
                    }
                    self.geometry_uploads.accept_revision(
                        i,
                        3,
                        columns,
                        palette.len(),
                        skin.palette.size(),
                    );
                    #[cfg(feature = "diagnostics")]
                    crate::diagnostics::upload(
                        3,
                        palette.len(),
                        if write { palette.len() } else { 0 },
                    );
                }
            }
            // Optimization note (world-geometry-revisions): the exact accepted-byte
            // cache is bounded to 2MiB actual Vec capacity/4096 entries per
            // GpuWorld, preserving original prefix-write order and retries.
            // Column writer stamps now skip unchanged vertex/normal, index
            // and palette prefixes after the original capacity validation.
            // Changed/unknown stamps retain exact accepted-byte checks;
            // material metadata still uses exact parameter row publication.
            // More selective callback/material writer tracking has gain
            // NOT_MEASURED; retain partial writes, retries and overflow fallback.
        }
        Ok(())
    }
}
