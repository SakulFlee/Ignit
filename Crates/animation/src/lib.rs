//! Animation clips, skeletons, and CPU skinning for Ignit.
//!
//! This crate provides the CPU-side animation data model used by the glTF
//! importer and the runtime animation system:
//!
//! - [`AnimationClip`], [`AnimationChannel`], and [`AnimationSampler`] store
//!   sampled keyframes for a node's translation, rotation, or scale.
//! - [`SkeletonDescriptor`] and [`Skeleton`] hold joint hierarchy data,
//!   evaluate local and world transforms, and blend one or more
//!   [`AnimationLayer`]s.
//! - [`SkinData`] transforms rest-pose vertices with the skeleton's skinning
//!   matrices on the CPU.
//!
//! Use this crate when importing glTF animation data, advancing an animation
//! player, crossfading between clips with [`Skeleton::apply_clips`], or
//! skinning meshes without relying on GPU skinning.
//!
//! ```
//! use cgmath::Vector3;
//! use ignit_animation::{
//!     AnimationChannel, AnimationClip, AnimationPath, AnimationSampler, AnimationValue,
//!     Interpolation,
//! };
//!
//! let clip = AnimationClip::new(
//!     "Rise",
//!     vec![AnimationChannel {
//!         node_index: 0,
//!         path: AnimationPath::Translation,
//!         sampler: AnimationSampler::new(
//!             vec![0.0, 1.0],
//!             vec![
//!                 AnimationValue::Vec3(Vector3::new(0.0, 0.0, 0.0)),
//!                 AnimationValue::Vec3(Vector3::new(0.0, 1.0, 0.0)),
//!             ],
//!             Interpolation::Linear,
//!         ),
//!     }],
//! );
//!
//! assert_eq!(clip.duration, 1.0);
//! ```
#![warn(missing_docs)]

mod clip;
pub use clip::*;

mod skeleton;
pub use skeleton::*;

mod skin;
pub use skin::*;
