use cgmath::Vector3;

/// Maximum number of shadow map slots available in one frame.
pub const MAX_SHADOW_SLOTS: u32 = 16;
/// [`ShadowSlotData::shadow_type`] value for a directional cascade slot.
pub const SHADOW_TYPE_DIRECTIONAL_CASCADE: u32 = 0;
/// [`ShadowSlotData::shadow_type`] value for a spot-light slot.
pub const SHADOW_TYPE_SPOT: u32 = 1;
/// [`ShadowSlotData::shadow_type`] value for a point-light cube slot.
pub const SHADOW_TYPE_POINT: u32 = 2;
/// Default shadow map resolution (in pixels) for 2D cascades and spot maps.
pub const DEFAULT_SHADOW_RESOLUTION: u32 = 1024;
/// Point-light cube faces stay at or below this size. Six faces per light make
/// larger maps far more expensive than their visual benefit.
pub const MAX_CUBE_SHADOW_RESOLUTION: u32 = 1024;
/// Default number of cascades for a directional shadow caster.
pub const DEFAULT_CASCADE_COUNT: u32 = 4;
/// Default blend factor between uniform and logarithmic cascade splits.
pub const DEFAULT_CASCADE_SPLIT_LAMBDA: f32 = 0.75;
/// Default shadow bias — matches Blender's scale (~0.001). Scenes can
/// override via ShadowCaster.bias. The bias is used both for the
/// depth-comparison offset (`slope_scaled_bias` in the fragment shader)
/// and for the world-space normal‑bias offset that prevents self‑shadowing.
pub const DEFAULT_SHADOW_BIAS: f32 = 0.0005;

/// Per-slot GPU data (112 bytes, matches WGSL ShadowSlot).
/// 16 slots × 112 bytes + 16 bytes header = 1808 bytes before the light lookup.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct ShadowSlotData {
    /// Light view-projection matrix (or light position for point lights).
    pub light_view_proj: [[f32; 4]; 4], // offset 0,   size 64
    /// Shadow map kind: one of [`SHADOW_TYPE_DIRECTIONAL_CASCADE`],
    /// [`SHADOW_TYPE_SPOT`], or [`SHADOW_TYPE_POINT`].
    pub shadow_type: u32, // offset 64,  size 4
    /// Array-layer index (2D array layer or 6-face cube index).
    pub layer_index: u32, // offset 68,  size 4
    /// Cascade split depth for directional cascades, or far plane otherwise.
    pub cascade_split_depth: f32, // offset 72,  size 4
    /// Depth-compare bias for this caster.
    pub bias: f32, // offset 76,  size 4
    /// Index of the light in the GPU `light_store` array.
    pub light_index: u32, // offset 80,  size 4
    /// Near clip plane used when constructing [`Self::light_view_proj`].
    pub near_plane: f32, // offset 84,  size 4
    /// Resolution this map was rasterized at inside its array layer.
    pub resolution: u32, // offset 88,  size 4
    /// UV scale from the full light frustum to the rendered viewport.
    pub uv_scale: f32, // offset 92,  size 4
    /// View depth where this cascade starts blending into the next one.
    ///
    /// Equal to [`Self::cascade_split_depth`] when no blend band applies.
    pub cascade_blend_start: f32, // offset 96, size 4
    /// World-space size of one shadow texel at unit distance for perspective
    /// maps, or directly at the receiver for orthographic cascades.
    pub texel_world_scale: f32, // offset 100, size 4
    /// Padding to the 16-byte WGSL array stride.
    pub padding: [f32; 2], // offset 104, size 8
} // total: 112 bytes

impl ShadowSlotData {
    /// View this slot's 112-byte GPU payload as a byte slice.
    pub fn as_bytes(&self) -> &[u8] {
        let size = std::mem::size_of::<Self>();
        unsafe { std::slice::from_raw_parts(self as *const Self as *const u8, size) }
    }
}

/// Number of light-store indices the shadow lookup covers.
pub const MAX_SHADOW_LIGHTS: u32 = 256;

/// Uniform buffer payload: slots array, header, and per-light slot lookup.
/// WGSL struct ShadowData mirrors this layout exactly.
/// Total: 112*16 + 16 + 2*64*16 = 3856 bytes.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct ShadowGpuData {
    /// Per-slot shadow data for every active and inactive slot.
    pub slots: [ShadowSlotData; MAX_SHADOW_SLOTS as usize], // offset 0, size 1792
    /// `header[0]` is the active slot count, `header[1]` is the PCF tap count;
    /// the rest is 16-byte alignment padding.
    pub header: [u32; 4], // offset 1792, size 16
    /// First slot index per light, packed as vec4 to match the uniform layout.
    pub first_slot: [[u32; 4]; 64], // offset 1808
    /// Number of consecutive slots per light, packed as vec4.
    pub slot_count: [[u32; 4]; 64], // offset 2832
} // total: 3856 bytes

impl Default for ShadowGpuData {
    fn default() -> Self {
        Self::new()
    }
}

impl ShadowGpuData {
    /// Creates zeroed shadow data with no active slots and the default PCF tap count.
    pub fn new() -> Self {
        // Keep the initial tap count in sync with the default PCF quality.
        Self {
            slots: [ShadowSlotData {
                light_view_proj: [[0.0; 4]; 4],
                shadow_type: 0,
                layer_index: 0,
                cascade_split_depth: 0.0,
                bias: 0.0,
                light_index: 0,
                near_plane: 0.1,
                resolution: DEFAULT_SHADOW_RESOLUTION,
                uv_scale: 1.0,
                cascade_blend_start: 0.0,
                texel_world_scale: 1.0,
                padding: [0.0; 2],
            }; MAX_SHADOW_SLOTS as usize],
            // [active slot count, pcf_taps, ..]; 16 taps matches the default quality.
            header: [0, 16, 0, 0],
            first_slot: [[0; 4]; 64],
            slot_count: [[0; 4]; 64],
        }
    }

    /// View this uniform payload as a byte slice for GPU upload.
    pub fn as_bytes(&self) -> &[u8] {
        let size = std::mem::size_of::<Self>();
        unsafe { std::slice::from_raw_parts(self as *const Self as *const u8, size) }
    }

    /// Rebuilds the per-light first-slot/count lookup for `slot_count` slots.
    pub fn rebuild_light_lookup(&mut self, slot_count: u32) {
        self.header[0] = slot_count;
        self.first_slot = [[0; 4]; 64];
        self.slot_count = [[0; 4]; 64];

        for slot in 0..slot_count.min(MAX_SHADOW_SLOTS) as usize {
            let light = self.slots[slot].light_index as usize;
            if light < MAX_SHADOW_LIGHTS as usize {
                let (word, lane) = (light / 4, light % 4);
                if self.slot_count[word][lane] == 0 {
                    self.first_slot[word][lane] = slot as u32;
                }
                self.slot_count[word][lane] += 1;
            }
        }
    }

    /// First slot and slot count for one light-store index.
    pub fn light_slots(&self, light: usize) -> (u32, u32) {
        if light >= MAX_SHADOW_LIGHTS as usize {
            return (0, 0);
        }
        let (word, lane) = (light / 4, light % 4);
        (self.first_slot[word][lane], self.slot_count[word][lane])
    }

    /// Number of shadow slots currently in use.
    pub fn active_slot_count(&self) -> u32 {
        self.header[0]
    }

    /// Compute total layer count needed across all slots.
    pub fn total_layers(&self) -> u32 {
        let mut max_layer = 0u32;
        for slot in self.slots.iter().take(self.active_slot_count() as usize) {
            max_layer = max_layer.max(slot.layer_index + 1);
        }
        max_layer
    }
}

/// ECS component: attached to a light entity to make it cast shadows.
#[derive(Debug, Clone)]
pub struct ShadowCaster {
    /// Whether this light casts shadows.
    pub enabled: bool,
    /// Requested shadow map resolution in pixels, clamped by the renderer.
    pub resolution: u32,
    /// Depth-compare bias applied to this caster's shadow maps.
    pub bias: f32,
    /// Number of CSM cascades (directional lights only; ignored for
    /// point and spot lights, which always use one shadow slot each).
    pub cascade_count: u32,
    /// Blend between uniform and logarithmic cascade splits (0.0–1.0).
    pub cascade_split_lambda: f32,
}

impl Default for ShadowCaster {
    fn default() -> Self {
        Self {
            enabled: true,
            resolution: DEFAULT_SHADOW_RESOLUTION,
            bias: DEFAULT_SHADOW_BIAS,
            cascade_count: DEFAULT_CASCADE_COUNT,
            cascade_split_lambda: DEFAULT_CASCADE_SPLIT_LAMBDA,
        }
    }
}

/// Per-light shadow info extracted each frame for the render pass.
pub struct ShadowLightInfo {
    /// Light kind: `0` point, `1` directional, `2` spot (matches the light store).
    pub light_type: u32,
    /// Normalized light direction (directional and spot lights).
    pub direction: Vector3<f32>,
    /// World-space light position (point and spot lights).
    pub position: Vector3<f32>,
    /// Shadow settings copied from the entity's [`ShadowCaster`].
    pub caster: ShadowCaster,
    /// Spot light outer cone angle (radians). 0 for non-spot lights.
    pub outer_cone_angle: f32,
    /// Index of this light in the GPU `light_store` array.
    pub light_store_index: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_slot_size() {
        assert_eq!(std::mem::size_of::<ShadowSlotData>(), 112);
    }

    #[test]
    fn light_lookup_groups_consecutive_slots() {
        let mut data = ShadowGpuData::new();
        data.slots[0].light_index = 2;
        data.slots[1].light_index = 2;
        data.slots[2].light_index = 5;

        data.rebuild_light_lookup(3);

        assert_eq!(data.light_slots(2), (0, 2));
        assert_eq!(data.light_slots(5), (2, 1));
        assert_eq!(data.light_slots(1), (0, 0));
        assert_eq!(data.active_slot_count(), 3);
    }

    #[test]
    fn shadow_gpu_data_size() {
        assert_eq!(std::mem::size_of::<ShadowGpuData>(), 3856);
    }

    #[test]
    fn shadow_gpu_data_new_slots_zeroed() {
        let data = ShadowGpuData::new();
        assert_eq!(data.active_slot_count(), 0);
        assert_eq!(data.slots[0].shadow_type, 0);
        assert_eq!(data.slots[15].shadow_type, 0);
    }
}
