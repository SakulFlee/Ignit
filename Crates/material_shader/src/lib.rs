//! Material shader descriptors, compiled programs, and forward/G-buffer pipelines.
//!
//! [`MaterialShaderDescriptor`] implements
//! [`ShaderDescriptor`]: it lists root WGSL
//! node names resolved through an
//! [`ignit_shader_preprocessor::NodeRegistry`] with a
//! [`ignit_shader_preprocessor::ShaderBuilder`], appends optional raw source
//! (vertex/fragment entrypoints), declares bind-group [`VariableType`](ignit_shader_core::VariableType)
//! resources, and configures pipeline state such as topology, culling, alpha
//! mode, and render queue.
//!
//! [`ShaderProgram`] owns the compiled module, pipeline layouts, and shared
//! material bind-group layout. [`MaterialShader`] realizes one material
//! instance with its variables, bind group, and cached forward or G-buffer
//! pipeline from [`PipelineCache`]. [`make_world_bind_group_layout`] builds the
//! common group 0 layout shared by every material.
//!
//! ```
//! use ignit_material_shader::{
//!     AlphaMode, MaterialShaderDescriptor, RenderQueue,
//! };
//!
//! let descriptor = MaterialShaderDescriptor::default();
//! assert_eq!(descriptor.alpha_mode, AlphaMode::Opaque);
//! assert_eq!(descriptor.render_queue, RenderQueue::Opaque);
//! ```

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use ignit_shader_core::{ShaderDescriptor, ShaderError, Variables};
use wgpu::{BindGroup, Device, Queue, RenderPipeline, TextureFormat};

mod world_bind_group;
pub use world_bind_group::make_world_bind_group_layout;

mod descriptor;
pub use descriptor::*;

mod cache;
pub use cache::*;

mod program;
pub use program::*;

mod pipeline_cache;
pub use pipeline_cache::*;

static PIPELINES_CREATED: AtomicU64 = AtomicU64::new(0);

/// Returns the cumulative number of material render pipelines created.
pub fn pipelines_created() -> u64 {
    PIPELINES_CREATED.load(Ordering::Relaxed)
}

mod vertex_stage_layout;
pub use vertex_stage_layout::*;

/// A realized material instance: a compiled shader program plus its bind group
/// and a cached forward pipeline.
#[derive(Debug)]
pub struct MaterialShader {
    program: Arc<ShaderProgram>,
    pipeline: Arc<RenderPipeline>,
    gbuffer_pipeline: Option<Arc<RenderPipeline>>,
    backface_depth_pipeline: Option<Arc<RenderPipeline>>,
    bind_group: Option<BindGroup>,
    variables: Option<Variables>,
}

impl MaterialShader {
    /// Creates a realized material without sharing a pipeline cache.
    ///
    /// Prefer [`MaterialShader::from_descriptor_with_cache`] when a
    /// device-wide cache is available.
    pub fn from_descriptor(
        descriptor: &MaterialShaderDescriptor,
        surface_format: Option<TextureFormat>,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, Box<dyn Error>> {
        let mut pipeline_cache = PipelineCache::default();
        Self::from_descriptor_with_cache(
            descriptor,
            surface_format,
            device,
            queue,
            &mut pipeline_cache,
            None,
        )
    }

    /// Creates a realized material using a shared pipeline cache.
    pub fn from_descriptor_with_cache(
        descriptor: &MaterialShaderDescriptor,
        surface_format: Option<TextureFormat>,
        device: &Device,
        queue: &Queue,
        pipeline_cache: &mut PipelineCache,
        gbuffer_color_formats: Option<&[TextureFormat]>,
    ) -> Result<Self, Box<dyn Error>> {
        let color_format = surface_format.unwrap_or(TextureFormat::Rgba8UnormSrgb);
        let program = Arc::new(ShaderProgram::from_descriptor(descriptor, device)?);
        let variables = descriptor.realize_variables(device, queue)?;

        let bind_group = if let (Some(layout), Some(variables)) =
            (program.material_bind_group_layout(), variables.as_ref())
        {
            descriptor.bind_group_with_layout(layout, variables, device)?
        } else {
            None
        };

        let pipeline = pipeline_cache.forward_pipeline(&program, color_format, device);
        let gbuffer_pipeline = gbuffer_color_formats
            .and_then(|formats| pipeline_cache.gbuffer_pipeline(&program, formats, device));
        // Only opaque deferred geometry has a well-defined closed back surface.
        // Masked cutouts would leave their full mesh in the depth pass, and
        // blended materials never deferred in the first place.
        let backface_depth_pipeline = (gbuffer_pipeline.is_some()
            && program.alpha_mode() == AlphaMode::Opaque)
            .then(|| pipeline_cache.backface_depth_pipeline(&program, device));

        Ok(Self {
            program,
            pipeline,
            gbuffer_pipeline,
            backface_depth_pipeline,
            bind_group,
            variables,
        })
    }

    /// Forward-render pipeline for this material instance.
    pub fn pipeline(&self) -> &RenderPipeline {
        &self.pipeline
    }

    /// Deferred G-buffer pipeline, when the material provides a G-buffer
    /// fragment entrypoint and G-buffer formats were supplied.
    pub fn gbuffer_pipeline(&self) -> Option<&RenderPipeline> {
        self.gbuffer_pipeline.as_deref()
    }

    /// Depth-only back-face pipeline used by the reflection trace to derive
    /// surface thickness from the opposite side of closed geometry.
    ///
    /// Only opaque deferred-capable materials have this pipeline.
    pub fn backface_depth_pipeline(&self) -> Option<&RenderPipeline> {
        self.backface_depth_pipeline.as_deref()
    }

    /// Returns the shared compiled program backing this material.
    pub fn program(&self) -> &ShaderProgram {
        &self.program
    }

    /// Returns a shared handle to the compiled program.
    pub fn program_arc(&self) -> &Arc<ShaderProgram> {
        &self.program
    }

    /// Whether this material can build a dedicated depth-only shadow
    /// pipeline.
    pub fn has_shadow_variant(&self) -> bool {
        self.program.has_shadow_variant()
    }

    /// Builds a depth-only shadow pipeline for this material.
    ///
    /// Group 0 is the material bind group and group 1 is the per-light matrix
    /// layout. Returns `None` when the material has no shadow variant.
    pub fn create_shadow_pipeline(
        &self,
        light_matrix_layout: &wgpu::BindGroupLayout,
        device: &Device,
    ) -> Option<RenderPipeline> {
        self.program
            .create_shadow_pipeline(light_matrix_layout, device)
    }

    /// Alpha mode declared by the material descriptor.
    pub fn alpha_mode(&self) -> AlphaMode {
        self.program.alpha_mode()
    }

    /// Render queue selected for this material.
    pub fn render_queue(&self) -> RenderQueue {
        self.program.render_queue()
    }

    /// Whether this material casts shadows.
    pub fn cast_shadows(&self) -> bool {
        self.program.cast_shadows()
    }

    /// Whether this material samples shadow maps.
    pub fn receive_shadows(&self) -> bool {
        self.program.receive_shadows()
    }

    /// Realized material bind group (group 1), if the descriptor declares
    /// variables.
    pub fn bind_group(&self) -> Option<&BindGroup> {
        self.bind_group.as_ref()
    }

    /// Realized material variables held alive for the bind group, if any.
    pub fn variables(&self) -> Option<&Variables> {
        self.variables.as_ref()
    }
}
