use super::*;
use crate::scene_filters::SceneFilters;

/// Renders scenes into a host target using the host's device and queue.
pub struct WgpuSharedSceneRenderer {
    scene: WgpuGlyphAtlasRenderer,
    filters: SceneFilters,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
}

impl WgpuSharedSceneRenderer {
    /// The target format must match the format of the views passed to render.
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let (layout, sampler, pipeline) = pipeline(device, target_format);
        Self {
            scene: WgpuGlyphAtlasRenderer::new(device),
            filters: SceneFilters::default(),
            layout,
            sampler,
            pipeline,
        }
    }

    /// Registers a filterable, single-sampled 2D texture with TEXTURE_BINDING
    /// usage on the renderer's device. The texture's native format controls
    /// sampling (including sRGB decoding). Logical dimensions must be nonzero
    /// and define the coordinate space for sprite source rectangles.
    ///
    /// The binding survives until removal, replacement, or a scene release.
    /// The host can keep its own texture handle and submit GPU writes on the
    /// same queue before rendering.
    pub fn set_external_texture(
        &mut self,
        device: &wgpu::Device,
        resource_id: impl Into<String>,
        texture: wgpu::Texture,
        logical_width: u32,
        logical_height: u32,
    ) {
        self.scene.set_external_texture(
            device,
            resource_id.into(),
            texture,
            logical_width,
            logical_height,
        );
    }

    pub fn remove_external_texture(&mut self, resource_id: &str) -> bool {
        self.scene.remove_external_texture(resource_id)
    }

    pub fn clear_external_textures(&mut self) {
        self.scene.clear_external_textures();
    }

    pub fn has_external_texture(&self, resource_id: &str) -> bool {
        self.scene.has_external_texture(resource_id)
    }

    /// Submits the scene and presents it into a frame-sized, single-sampled
    /// render attachment. The host can call this on its UI render thread.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &SceneFrame,
        target: &wgpu::TextureView,
    ) -> Result<(), PlatformError> {
        let mut encoder = device.create_command_encoder(&Default::default());
        self.render_with_encoder(device, queue, frame, target, &mut encoder)?;
        queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Submits scene and filter passes on the supplied queue, then records the
    /// final target pass into the host encoder. Submit upstream texture writes
    /// before calling this method, and submit the host encoder before rendering
    /// another frame with this renderer.
    pub fn render_with_encoder(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &SceneFrame,
        target: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), PlatformError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(invalid(
                "shared_scene.render",
                "scene dimensions must be nonzero",
            ));
        }
        SceneFilters::validate(frame)?;
        let prepared = self.scene.render(device, queue, frame)?;
        let texture = self
            .filters
            .render(device, queue, frame, &prepared.texture, None)?;
        let bind_group = create_frame_bind_group(device, &self.layout, &self.sampler, &texture);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("roukaku-shared-scene-target"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.scene.commit(prepared);
        Ok(())
    }
}
