use super::*;

#[derive(Debug, Clone, PartialEq)]
pub enum SceneCommand {
    UploadTexture {
        resource_id: String,
        frame: TextureFrame,
    },
    UpdateTextureRegion {
        resource_id: String,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        rgba8: OwnedPixelBuffer,
    },
    UploadGlyph {
        resource_id: String,
        glyph: GlyphBitmap,
    },
    ReleaseResource {
        resource_id: String,
    },
    Sprite {
        id: String,
        texture_id: String,
        source: Option<RectI>,
        destination: RectI,
        opacity: f32,
        blend: BlendMode,
    },
    /// Per-draw filtering. Clamp bounds refer to texel centers inside the source rectangle.
    SampledSprite {
        texture_filter: TextureFilter2D,
        clamp_to_source: bool,
        id: String,
        texture_id: String,
        source: Option<RectI>,
        destination: RectI,
        opacity: f32,
        blend: BlendMode,
    },
    /// Crossfade between two textures by lerp-ing straight-alpha samples in
    /// premultiplied space. Unlike two alpha-over sprites, the midpoint gives
    /// equal weight to opaque colors from both sources.
    CrossfadeSprite {
        id: String,
        previous_texture_id: String,
        current_texture_id: String,
        source: Option<RectI>,
        destination: RectI,
        progress: f32,
        opacity: f32,
    },
    /// Crossfade quad variant with four screen-space corner positions: top-left,
    /// top-right, bottom-left, bottom-right. UVs are fixed (0,0), (1,0), (0,1), (1,1).
    CrossfadeQuad {
        id: String,
        previous_texture_id: String,
        current_texture_id: String,
        source: Option<RectI>,
        positions: [[f32; 2]; 4],
        progress: f32,
        opacity: f32,
    },
    GlyphRun {
        id: String,
        glyphs: Arc<[GlyphInstance]>,
        rgba: [u8; 4],
        opacity: f32,
        blend: BlendMode,
    },
    Mesh2D {
        id: String,
        vertices: Arc<[MeshVertex2D]>,
        indices: Arc<[u32]>,
        material: MeshMaterial2D,
        texture_id: Option<String>,
        texture_filter: TextureFilter2D,
        opacity: f32,
        blend: BlendMode,
    },
    /// Homogeneous triangles. Camera and pushed transforms act on XY with
    /// translation scaled by W; Z is never clipped and only participates in the
    /// depth test. Per-vertex colors and UVs interpolate perspective-correctly.
    ProjectiveMesh2D {
        id: String,
        vertices: Arc<[ProjectiveMeshVertex2D]>,
        indices: Arc<[u32]>,
        material: MeshMaterial2D,
        texture_id: Option<String>,
        texture_filter: TextureFilter2D,
        opacity: f32,
        blend: BlendMode,
        depth: MeshDepth2D,
    },
    MeshBatch2D {
        vertices: Arc<[MeshVertex2D]>,
        indices: Arc<[u32]>,
        draws: Arc<[MeshDraw2D]>,
        compositing: SceneCompositing2D,
    },
    Clear {
        rgba: [u8; 4],
    },
    Rect {
        id: String,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        rgba: [u8; 4],
    },
    Texture {
        id: String,
        frame: TextureFrame,
        destination: RectI,
        opacity: f32,
        blend: BlendMode,
    },
    VideoFrame {
        id: String,
        frame: TextureFrame,
        destination: RectI,
        opacity: f32,
        blend: BlendMode,
        presentation_time_ns: u64,
    },
    Glyph {
        id: String,
        glyph: GlyphBitmap,
        x: i32,
        y: i32,
        rgba: [u8; 4],
        opacity: f32,
        blend: BlendMode,
    },
    PushClip {
        rect: RectI,
    },
    PopClip,
    PushTransform {
        transform: Transform2D,
    },
    PopTransform,
    SetCamera {
        transform: Transform2D,
    },
    PushOpacity {
        opacity: f32,
    },
    PopOpacity,
    FilterGraph {
        graph: crate::FilterGraph,
    },
    /// Intersect a screen-space, repeating 8x8 binary coverage mask.
    /// Bit 63 covers pixel (0, 0), bit 0 covers (7, 7).
    PushPixelMask {
        bits: u64,
    },
    PopPixelMask,
    /// Reveal `frame` over the current scene through a luminance `mask`,
    /// reproducing the native minori transition driver. The mask must already
    /// be inverted like the native loader does: `Gradient` mixes per-pixel
    /// alpha `saturate(mask + phase - 256)` with `phase` in `0..=512`;
    /// `Threshold` sets fully revealed where `mask <= phase` with `phase` in
    /// `0..=256`. Both composite premultiplied over the existing scene.
    MaskReveal {
        id: String,
        frame: TextureFrame,
        mask: TextureFrame,
        destination: RectI,
        mode: MaskRevealMode,
        phase: f32,
        opacity: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskRevealMode {
    Gradient,
    Threshold,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GlyphInstance {
    pub resource_id: String,
    pub x: i32,
    pub y: i32,
    pub rotation_quadrants: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raster_placement: Option<GlyphRasterPlacement>,
}

/// Fractional offsets from the integer logical origin, in units of
/// 1 / scale_units logical pixels. The raster scale is scale_units / 256.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GlyphRasterPlacement {
    pub scale_units: u16,
    pub x_remainder: u16,
    pub y_remainder: u16,
}

impl GlyphRasterPlacement {
    pub fn logical_rect(self, rect: RectI) -> Result<[f32; 4], MediaError> {
        if !(128..=1024).contains(&self.scale_units)
            || self.x_remainder >= self.scale_units
            || self.y_remainder >= self.scale_units
        {
            return Err(MediaError::message(
                "ROUKAKU_MEDIA_GLYPH_PLACEMENT: invalid raster placement",
            ));
        }
        let units = f32::from(self.scale_units);
        Ok([
            rect.x as f32 + f32::from(self.x_remainder) / units,
            rect.y as f32 + f32::from(self.y_remainder) / units,
            rect.width as f32 * 256.0 / units,
            rect.height as f32 * 256.0 / units,
        ])
    }
}

pub type DrawCommand = SceneCommand;

impl SceneCommand {
    pub fn clear(rgba: [u8; 4]) -> Self {
        Self::Clear { rgba }
    }

    pub fn rect(
        id: impl Into<String>,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        rgba: [u8; 4],
    ) -> Self {
        Self::Rect {
            id: id.into(),
            x,
            y,
            width,
            height,
            rgba,
        }
    }
}

pub trait Renderer2DProvider {
    type Renderer: Renderer2D;

    fn descriptor(&self) -> RendererDescriptor;
    fn create(&self, request: RendererCreateRequest) -> Result<Self::Renderer, MediaError>;
}

pub trait Renderer2D {
    fn capture_frame(&mut self, commands: &[DrawCommand]) -> Result<CpuFrame, MediaError>;

    fn capture_hash(&mut self, commands: &[DrawCommand]) -> Result<Hash256, MediaError> {
        let frame = self.capture_frame(commands)?;
        Ok(frame_hash(
            frame.width,
            frame.height,
            frame.format,
            &frame.bytes,
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub struct CpuRendererProvider;

impl Renderer2DProvider for CpuRendererProvider {
    type Renderer = HeadlessRenderer;

    fn descriptor(&self) -> RendererDescriptor {
        RendererDescriptor {
            provider_id: "roukaku.renderer.headless".to_string(),
            backend: "headless-cpu".to_string(),
            headless: true,
            packaged_eligible: true,
            formats: vec![RenderTargetFormat::Rgba8Srgb],
            shader_model: "deterministic-cpu".to_string(),
        }
    }

    fn create(&self, request: RendererCreateRequest) -> Result<Self::Renderer, MediaError> {
        if request.width == 0 || request.height == 0 {
            return Err(MediaError::message("render target must be non-empty"));
        }
        Ok(HeadlessRenderer {
            request,
            textures: BTreeMap::new(),
            glyphs: BTreeMap::new(),
            texture_ids: HashSet::new(),
            glyph_ids: HashSet::new(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct HeadlessRenderer {
    pub(super) request: RendererCreateRequest,
    pub(super) textures: BTreeMap<String, TextureFrame>,
    pub(super) glyphs: BTreeMap<String, GlyphBitmap>,
    pub(super) texture_ids: HashSet<String>,
    pub(super) glyph_ids: HashSet<String>,
}
