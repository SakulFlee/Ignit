//! Light descriptors and GPU buffer packing.
//!
//! [`LightDescriptor`] defines a point, directional, or spot light source. The
//! ECS stores descriptors as components and packs them into 64-byte records
//! with [`LightDescriptor::to_buffer_data`] for the unified lighting buffer.
//!
//! ```
//! use cgmath::Vector3;
//! use ignit_light::LightDescriptor;
//!
//! let light = LightDescriptor::new_point(
//!     "lamp".to_string(),
//!     Vector3::new(0.0, 2.0, 0.0),
//!     Vector3::new(1.0, 0.9, 0.8),
//!     10.0,
//! );
//! assert_eq!(light.label(), "lamp");
//! assert_eq!(light.to_buffer_data().len(), 64);
//! ```
#![warn(missing_docs)]

mod descriptor;
pub use descriptor::*;
