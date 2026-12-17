//! Core utilities shared across the Ignit engine.
//!
//! Provides the asset cache, logging setup and in-memory log capture, mip-level
//! helpers, quaternion angle extraction, the [`or::Or`] result-like enum, and small
//! wgpu helpers. The crate re-exports `ignit_file_manager` for compatibility.
//!
//! Use [`cache::Cache`] to retain descriptor-keyed GPU resources with
//! reference-counted eviction, [`logging::init`] once at startup, and
//! [`mip_level::max_mip_level`] when sizing textures.
//!
//! ```
//! use ignit_core::mip_level::max_mip_level;
//!
//! assert_eq!(max_mip_level(1), 1);
//! assert_eq!(max_mip_level(8), 4);
//! ```
#![warn(missing_docs)]

/// Time- and reference-count-based asset cache.
pub mod cache;
/// Platform logging setup and in-memory log capture.
pub mod logging;
/// Mip-level count helpers.
pub mod mip_level;
/// A two-variant union used for either-of results.
pub mod or;
/// Quaternion rotation-angle conversion helpers.
pub mod quaternion;
/// Small wgpu utility helpers.
pub mod wgpu_util;

pub use ignit_file_manager as file_manager;
