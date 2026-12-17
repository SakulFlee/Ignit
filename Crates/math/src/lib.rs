//! # Math Module
//!
//! Generic mathematical helpers shared across the engine: transforms and
//! wgpu/WebGPU clip-space projection matrices.
//!
//! Use [`Transform`] and [`Transform2D`] to represent scene object placement,
//! [`perspective_wgpu`] / [`ortho_wgpu`] when building camera projections for
//! wgpu clip space, and [`Mode`] when applying camera-relative offsets.
//!
//! ```
//! use cgmath::{Deg, Rad, Vector2, Vector3};
//! use ignit_math::{Transform2D, perspective_wgpu};
//!
//! let moved = Transform2D::from_translation(Vector2::new(2.0, 3.0))
//!     .transform_point(Vector2::new(1.0, 1.0));
//! assert_eq!(moved, Vector2::new(3.0, 4.0));
//!
//! let _projection = perspective_wgpu(Rad::from(Deg(60.0)), 16.0 / 9.0, 0.1, 100.0, false);
//! # let _ = Vector3::<f32>::new(0.0, 0.0, 0.0);
//! ```

mod mode;
pub use mode::*;

mod projection;
pub use projection::*;

mod transform;
pub use transform::*;

mod transform2d;
pub use transform2d::*;
