use super::*;

impl WgpuGlyphAtlasRenderer {
    pub(super) fn render_internal(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &SceneFrame,
        apply_mutations: bool,
        atlas_upload_query: Option<(&wgpu::QuerySet, u32, u32)>,
        timestamp_query: Option<(&wgpu::QuerySet, u32, u32)>,
    ) -> Result<PreparedRender, PlatformError> {
        let profile_cpu = timestamp_query.is_some();
        let profile_allocations = profile_cpu || tracing::enabled!(tracing::Level::DEBUG);
        let allocation_snapshot = || {
            if profile_allocations {
                roukaku_observability::thread_allocation_snapshot()
            } else {
                roukaku_observability::ThreadAllocationSnapshot {
                    allocated_bytes: 0,
                    allocation_count: 0,
                }
            }
        };
        let command_started = profile_cpu.then(Instant::now);
        let engine_allocation_before = allocation_snapshot();
        validate_scene_resource_payloads(&frame.commands)?;
        let resource_validation_allocation = allocation_snapshot();
        let mut walked = walk::WalkedScene::new(
            self.atlas.is_none(),
            self.default_compositing,
            profile_allocations,
        );
        let command_setup_allocation = allocation_snapshot();
        walked.consume(
            &self.resources,
            frame,
            &self.external_textures,
            apply_mutations,
        )?;
        let walk::WalkedScene {
            render_mutations,
            committed_mutations,
            resources_changed,
            quad_runs,
            draw_runs,
            run_ids,
            drawn_resources,
            upload_texture_count,
            texture_region_uploads,
            upload_glyph_count,
            release_resource_count,
            transient_texture_count,
            transient_glyph_count,
            mesh_command_allocation_bytes,
            mesh_command_allocation_count,
            ..
        } = walked;
        let command_walk_allocation = allocation_snapshot();
        let resource_view = AtlasResourceView::new(&self.resources, &render_mutations);
        if !render_mutations.is_empty() {
            validate_resource_budget(&resource_view)?;
        }
        let command_ns = profiled_elapsed_ns(command_started)?;
        let command_allocation_after = allocation_snapshot();
        let command_allocation_bytes = command_allocation_after
            .allocated_bytes
            .saturating_sub(engine_allocation_before.allocated_bytes);
        let command_allocation_breakdown = [
            resource_validation_allocation
                .allocated_bytes
                .saturating_sub(engine_allocation_before.allocated_bytes),
            command_setup_allocation
                .allocated_bytes
                .saturating_sub(resource_validation_allocation.allocated_bytes),
            command_walk_allocation
                .allocated_bytes
                .saturating_sub(command_setup_allocation.allocated_bytes),
            command_allocation_after
                .allocated_bytes
                .saturating_sub(command_walk_allocation.allocated_bytes),
        ];
        if command_allocation_bytes > 0
            && self.last_command_allocation_breakdown != Some(command_allocation_breakdown)
            && self.command_allocation_diagnostics_emitted < 32
        {
            self.command_allocation_diagnostics_emitted += 1;
            tracing::debug!(
                event = "platform.wgpu.scene.command_allocation",
                total_bytes = command_allocation_bytes,
                resource_validation_bytes = command_allocation_breakdown[0],
                command_setup_bytes = command_allocation_breakdown[1],
                command_walk_bytes = command_allocation_breakdown[2],
                resource_budget_bytes = command_allocation_breakdown[3],
                quad_runs = quad_runs.len(),
                quad_runs_spilled = quad_runs.spilled(),
                draw_primitives = draw_runs.len(),
                draw_primitives_spilled = draw_runs.spilled(),
                run_ids = run_ids.len(),
                run_ids_spilled = run_ids.spilled(),
                drawn_resources = drawn_resources.len(),
                drawn_resources_spilled = drawn_resources.spilled(),
                render_mutations = render_mutations.len(),
                committed_mutations = committed_mutations.len(),
                upload_texture_count,
                upload_glyph_count,
                release_resource_count,
                transient_texture_count,
                transient_glyph_count,
                mesh_command_allocation_bytes,
                mesh_command_allocation_count,
                "WGPU scene command allocation profile changed"
            );
        }
        self.last_command_allocation_bytes = command_allocation_bytes;
        self.last_command_allocation_breakdown = Some(command_allocation_breakdown);

        let atlas_started = profile_cpu.then(Instant::now);
        let (dedicated_uploads, dedicated_bytes) =
            self.prepare_dedicated_uploads(device, queue, &resource_view)?;
        let atlas_resources =
            AtlasResourceView::new(&self.resources, &render_mutations).atlas_only();
        let atlas_regions: SmallVec<[_; 16]> = texture_region_uploads
            .iter()
            .copied()
            .filter(|upload| atlas_resources.contains_key(upload.resource_id))
            .collect();
        let atlas_changed = resources_changed
            && (self.atlas.is_none()
                || render_mutations.iter().any(|(id, resource)| {
                    resource
                        .as_ref()
                        .or_else(|| self.resources.get(id))
                        .is_some_and(|resource| !uses_dedicated_texture(id, resource))
                }));
        let (atlas_update, upload_bytes) = if atlas_changed || atlas_upload_query.is_some() {
            if atlas_upload_query.is_some() {
                device
                    .poll(wgpu::PollType::Poll)
                    .map_err(|_| invalid("glyph atlas staging ring polling failed"))?;
            }
            let staging_index = self.atlas_staging_index;
            let result = update_gpu_atlas(
                AtlasUpdateContext {
                    device,
                    queue,
                    layout: &self.layout,
                    linear_sampler: &self.linear_sampler,
                    nearest_sampler: &self.nearest_sampler,
                    staging_belt: &mut self.atlas_staging_belts[staging_index],
                    timestamp_query: atlas_upload_query,
                },
                self.atlas.as_ref(),
                &self.resources,
                &atlas_resources,
                &atlas_regions,
                &mut self.atlas_upload_pixels,
            );
            if atlas_upload_query.is_some() {
                self.atlas_staging_index = 0;
            }
            result?
        } else {
            (PreparedAtlasUpdate::None, 0)
        };
        let atlas_ns = profiled_elapsed_ns(atlas_started)?;
        let atlas_allocation_after = allocation_snapshot();
        self.last_atlas_allocation_bytes = atlas_allocation_after
            .allocated_bytes
            .saturating_sub(command_allocation_after.allocated_bytes);
        self.last_upload_bytes = upload_bytes + dedicated_bytes;
        let (active_atlas, mut placement_view) = match &atlas_update {
            PreparedAtlasUpdate::None => {
                let atlas = self
                    .atlas
                    .as_ref()
                    .ok_or_else(|| invalid("glyph atlas is unavailable"))?;
                (atlas, AtlasPlacementView::committed(&atlas.packed))
            }
            PreparedAtlasUpdate::Replace(atlas) => {
                (atlas, AtlasPlacementView::committed(&atlas.packed))
            }
            PreparedAtlasUpdate::Mutate(mutation) => {
                let atlas = self
                    .atlas
                    .as_ref()
                    .ok_or_else(|| invalid("incremental atlas update has no base atlas"))?;
                (
                    atlas,
                    AtlasPlacementView::pending(&atlas.packed, &mutation.placements),
                )
            }
        };
        let mut standalone: SmallVec<[(&str, &DedicatedGpuTexture); 16]> = SmallVec::new();
        for (id, texture) in self.dedicated_textures.iter().chain(&dedicated_uploads) {
            if !self.external_textures.contains_key(id)
                && !matches!(render_mutations.get(id), Some(None))
            {
                standalone.push((id, texture));
            }
        }
        for (id, texture) in &self.external_textures {
            if !matches!(render_mutations.get(id), Some(None)) {
                standalone.push((id, texture));
            }
        }
        standalone.sort_unstable_by_key(|&(id, _)| id);
        placement_view.dedicated = &standalone;
        let geometry_started = profile_cpu.then(Instant::now);
        self.vertex_bytes.clear();
        self.draw_batches.clear();
        build_vertices(
            frame,
            &quad_runs,
            &draw_runs,
            &placement_view,
            &mut self.vertex_bytes,
            &mut self.draw_batches,
        )?;
        let compositing = self
            .draw_batches
            .first()
            .map(|batch| batch.compositing)
            .unwrap_or_default();
        if self
            .draw_batches
            .iter()
            .any(|batch| batch.compositing != compositing)
        {
            return Err(invalid(
                "a scene frame cannot mix linear and encoded compositing batches",
            ));
        }
        for batch in &self.draw_batches {
            if let BatchPipeline::Projective(blend, depth) = batch.pipeline {
                self.pipelines
                    .prepare_projective(device, batch.compositing, blend, depth);
            }
        }
        let geometry_ns = profiled_elapsed_ns(geometry_started)?;
        let engine_allocation_after = allocation_snapshot();
        self.last_geometry_allocation_bytes = engine_allocation_after
            .allocated_bytes
            .saturating_sub(atlas_allocation_after.allocated_bytes);
        self.last_engine_allocation_bytes = engine_allocation_after
            .allocated_bytes
            .saturating_sub(engine_allocation_before.allocated_bytes);
        self.last_engine_allocation_count = engine_allocation_after
            .allocation_count
            .saturating_sub(engine_allocation_before.allocation_count);
        for upload in &texture_region_uploads {
            if let Some(texture) = self.dedicated_textures.get(upload.resource_id)
                && resource_view.contains_key(upload.resource_id)
            {
                dedicated::write_dedicated_region(queue, texture, upload);
                self.last_upload_bytes += upload.rgba8.len() as u64;
            }
        }
        let vertex_upload_started = profile_cpu.then(Instant::now);
        if !self.vertex_bytes.is_empty() {
            let required = self.vertex_bytes.len() as u64;
            let mut vertex_buffer_recreated = false;
            if self.vertex_capacity < required {
                let capacity = required
                    .max(4096)
                    .checked_next_power_of_two()
                    .ok_or_else(|| invalid("glyph vertex buffer capacity overflowed"))?;
                self.vertex_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("roukaku-glyph-vertex-buffer"),
                    size: capacity,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                self.vertex_capacity = capacity;
                vertex_buffer_recreated = true;
            }
            if vertex_upload_required(
                &self.vertex_bytes,
                &self.uploaded_vertex_bytes,
                vertex_buffer_recreated,
            ) {
                queue.write_buffer(
                    self.vertex_buffer
                        .as_ref()
                        .ok_or_else(|| invalid("glyph vertex buffer is unavailable"))?,
                    0,
                    &self.vertex_bytes,
                );
                self.last_upload_bytes = self
                    .last_upload_bytes
                    .checked_add(required)
                    .ok_or_else(|| invalid("GPU upload byte counter overflowed"))?;
                self.uploaded_vertex_bytes.clear();
                self.uploaded_vertex_bytes
                    .extend_from_slice(&self.vertex_bytes);
            }
        }
        let vertex_upload_ns = profiled_elapsed_ns(vertex_upload_started)?;
        let render_submit_started = profile_cpu.then(Instant::now);
        if self.output.as_ref().is_none_or(|output| {
            output.width != frame.width
                || output.height != frame.height
                || output.compositing != compositing
        }) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("roukaku-glyph-output"),
                size: wgpu::Extent3d {
                    width: frame.width,
                    height: frame.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: scene_target_format(compositing),
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            self.output = Some(CachedOutput {
                width: frame.width,
                height: frame.height,
                compositing,
                view: texture.create_view(&Default::default()),
                texture,
            });
        }
        let output = self
            .output
            .as_ref()
            .ok_or_else(|| invalid("glyph output texture is unavailable"))?;
        let depth_view = self
            .draw_batches
            .iter()
            .any(|batch| batch.pipeline.depth_tested())
            .then(|| DepthTarget::view(&mut self.depth_target, device, frame.width, frame.height));
        // A render pass either has a depth attachment or not, and every
        // pipeline must agree, so consecutive depth-tested batches get their
        // own pass. The depth buffer is cleared once and shared by the scene.
        let mut segments: SmallVec<[(usize, usize, bool); 4]> = SmallVec::new();
        for (index, batch) in self.draw_batches.iter().enumerate() {
            let depth_tested = batch.pipeline.depth_tested();
            match segments.last_mut() {
                Some((_, end, depth)) if *depth == depth_tested => *end = index + 1,
                _ => segments.push((index, index + 1, depth_tested)),
            }
        }
        if segments.is_empty() {
            segments.push((0, 0, false));
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("roukaku-glyph-render-encoder"),
        });
        let clear = frame.clear_rgba;
        let clear_channel = |channel: u8| match compositing {
            SceneCompositing2D::LinearSrgb => f64::from(srgb_byte_to_linear(channel)),
            SceneCompositing2D::EncodedSrgb => f64::from(channel) / 255.0,
        };
        let last_segment = segments.len() - 1;
        let mut depth_cleared = false;
        for (segment_index, &(start, end, depth_tested)) in segments.iter().enumerate() {
            let color_load = if segment_index == 0 {
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: clear_channel(clear[0]),
                    g: clear_channel(clear[1]),
                    b: clear_channel(clear[2]),
                    a: f64::from(clear[3]) / 255.0,
                })
            } else {
                wgpu::LoadOp::Load
            };
            let depth_stencil_attachment = match (&depth_view, depth_tested) {
                (Some(view), true) => {
                    let load = if depth_cleared {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(1.0)
                    };
                    depth_cleared = true;
                    Some(wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations {
                            load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    })
                }
                _ => None,
            };
            let timestamp_writes = timestamp_query.and_then(|(query_set, beginning, end_index)| {
                let beginning = (segment_index == 0).then_some(beginning);
                let end_index = (segment_index == last_segment).then_some(end_index);
                (beginning.is_some() || end_index.is_some()).then_some(
                    wgpu::RenderPassTimestampWrites {
                        query_set,
                        beginning_of_pass_write_index: beginning,
                        end_of_pass_write_index: end_index,
                    },
                )
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("roukaku-glyph-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: color_load,
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment,
                timestamp_writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let Some(vertex_buffer) = &self.vertex_buffer else {
                continue;
            };
            for batch in &self.draw_batches[start..end] {
                let bind_group = |page: usize, mask_page| {
                    let atlas_pages = active_atlas.packed.pages.len();
                    if page >= atlas_pages {
                        standalone[page - atlas_pages]
                            .1
                            .bind_group(batch.compositing, batch.texture_filter)
                    } else {
                        active_atlas.bind_group(
                            page,
                            mask_page,
                            batch.compositing,
                            batch.texture_filter,
                        )
                    }
                };
                let mask_page = if matches!(batch.pipeline, BatchPipeline::Mask(_)) {
                    batch.secondary_page
                } else {
                    batch.page
                };
                pass.set_bind_group(0, bind_group(batch.page, mask_page), &[]);
                if batch.pipeline == BatchPipeline::Crossfade {
                    pass.set_bind_group(
                        1,
                        bind_group(batch.secondary_page, batch.secondary_page),
                        &[],
                    );
                }
                pass.set_pipeline(self.pipelines.select_batch(batch));
                pass.set_scissor_rect(
                    batch.clip.x as u32,
                    batch.clip.y as u32,
                    batch.clip.width,
                    batch.clip.height,
                );
                pass.set_vertex_buffer(0, vertex_buffer.slice(batch.byte_offset..));
                pass.draw(0..batch.vertex_count, 0..1);
            }
        }
        drop(standalone);
        let command_buffer = encoder.finish();
        let render_encode_ns = profiled_elapsed_ns(render_submit_started)?;
        let queue_submit_started = profile_cpu.then(Instant::now);
        queue.submit([command_buffer]);
        let queue_submit_ns = profiled_elapsed_ns(queue_submit_started)?;
        self.last_draw_calls = self.draw_batches.len() as u64;
        let render_submit_ns = profiled_elapsed_ns(render_submit_started)?;
        Ok((
            output.texture.clone(),
            committed_mutations,
            atlas_update,
            GlyphCpuProfile {
                command_ns,
                atlas_ns,
                geometry_ns,
                vertex_upload_ns,
                render_encode_ns,
                queue_submit_ns,
                render_submit_ns,
            },
            dedicated_uploads,
        ))
    }
}
