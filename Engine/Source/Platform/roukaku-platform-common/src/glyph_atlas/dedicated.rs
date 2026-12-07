use super::*;

pub(super) type DedicatedTextures = BTreeMap<String, DedicatedGpuTexture>;

pub(super) fn uses_dedicated_texture(id: &str, resource: &AtlasResource) -> bool {
    // Internal transient draws and mask-reveal pairs keep their atlas lifetime.
    !id.starts_with("roukaku..")
        && matches!(resource, AtlasResource::Texture(texture)
            if texture.base.width >= 512 || texture.base.height >= 512)
}

pub(super) struct DedicatedGpuTexture {
    pub(super) texture: wgpu::Texture,
    pub(super) logical_width: u32,
    pub(super) logical_height: u32,
    groups: AtlasBindGroups,
}

impl DedicatedGpuTexture {
    pub(super) fn bind_group(
        &self,
        compositing: SceneCompositing2D,
        filter: TextureFilter2D,
    ) -> &wgpu::BindGroup {
        self.groups.select(compositing, filter)
    }
}

impl WgpuGlyphAtlasRenderer {
    fn bind_texture(
        &self,
        device: &wgpu::Device,
        texture: wgpu::Texture,
        logical_width: u32,
        logical_height: u32,
        owned_rgba: bool,
    ) -> DedicatedGpuTexture {
        let linear_view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: owned_rgba.then_some(wgpu::TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        });
        let encoded_view = texture.create_view(&Default::default());
        let bind = |view, sampler| {
            create_atlas_bind_group(
                device,
                &self.layout,
                view,
                &encoded_view,
                sampler,
                "roukaku-dedicated-texture",
            )
        };
        let groups = AtlasBindGroups {
            linear: bind(&linear_view, &self.linear_sampler),
            nearest: bind(&linear_view, &self.nearest_sampler),
            encoded_linear: bind(&encoded_view, &self.linear_sampler),
            encoded_nearest: bind(&encoded_view, &self.nearest_sampler),
        };
        DedicatedGpuTexture {
            texture,
            logical_width,
            logical_height,
            groups,
        }
    }

    pub(crate) fn set_external_texture(
        &mut self,
        device: &wgpu::Device,
        resource_id: String,
        texture: wgpu::Texture,
        logical_width: u32,
        logical_height: u32,
    ) {
        assert!(
            logical_width > 0 && logical_height > 0,
            "external texture logical dimensions must be nonzero"
        );
        let binding = self.bind_texture(device, texture, logical_width, logical_height, false);
        self.external_textures.insert(resource_id, binding);
    }

    pub(crate) fn remove_external_texture(&mut self, resource_id: &str) -> bool {
        self.external_textures.remove(resource_id).is_some()
    }

    pub(crate) fn clear_external_textures(&mut self) {
        self.external_textures.clear();
    }

    pub(crate) fn has_external_texture(&self, resource_id: &str) -> bool {
        self.external_textures.contains_key(resource_id)
    }

    pub(super) fn prepare_dedicated_uploads(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &AtlasResourceView<'_>,
    ) -> Result<(DedicatedTextures, u64), PlatformError> {
        let mut uploads = DedicatedTextures::new();
        let mut bytes = 0;
        let recovery = self.restore_dedicated_textures;
        let candidates = recovery
            .then(|| resources.iter())
            .into_iter()
            .flatten()
            .chain(
                (!recovery)
                    .then_some(resources.mutations)
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, resource)| resource.as_ref().map(|resource| (id, resource))),
            );
        for (id, resource) in candidates {
            if !uses_dedicated_texture(id, resource) || self.dedicated_textures.contains_key(id) {
                continue;
            }
            let AtlasResource::Texture(retained) = resource else {
                unreachable!()
            };
            let frame = &retained.base;
            if frame.width.max(frame.height) > device.limits().max_texture_dimension_2d {
                return Err(invalid("dedicated texture exceeds the device size limit"));
            }
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("roukaku-dedicated-texture"),
                size: extent(frame.width, frame.height),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
            });
            write_region(
                queue,
                &texture,
                [0, 0],
                extent(frame.width, frame.height),
                &frame.rgba8,
            );
            bytes += frame.rgba8.len() as u64;
            for patch in &retained.patches {
                write_region(
                    queue,
                    &texture,
                    [patch.x, patch.y],
                    extent(patch.width, patch.height),
                    &patch.rgba8,
                );
                bytes += patch.rgba8.len() as u64;
            }
            uploads.insert(
                id.clone(),
                self.bind_texture(device, texture, frame.width, frame.height, true),
            );
        }
        Ok((uploads, bytes))
    }
}

pub(super) fn write_dedicated_region(
    queue: &wgpu::Queue,
    texture: &DedicatedGpuTexture,
    upload: &TextureRegionUpload<'_>,
) {
    write_region(
        queue,
        &texture.texture,
        [upload.x, upload.y],
        extent(upload.width, upload.height),
        upload.rgba8,
    );
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn write_region(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    [x, y]: [u32; 2],
    size: wgpu::Extent3d,
    pixels: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 4),
            rows_per_image: Some(size.height),
        },
        size,
    );
}
