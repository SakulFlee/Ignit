//! Conversion of authoring assets into runtime glTF files.
//!
//! `Assets/Sources` is an explicit request to convert; `Assets/Models` contains
//! finished runtime assets and is never touched here.

mod blender;
mod convert;
mod job;

use std::path::Path;

/// Default directory scanned for conversion inputs.
pub const SOURCES_DIR: &str = "Assets/Sources";

/// Default directory receiving converted glTF files.
pub const MODELS_DIR: &str = "Assets/Models";

pub use convert::{ConvertOptions, ensure_converted, run};

/// Warns when an obviously unconverted authoring file was placed in the runtime
/// asset directory.
pub fn warn_about_sources_in_models(models_dir: &Path) {
    if !models_dir.is_dir() {
        return;
    }

    let mut entries = vec![models_dir.to_path_buf()];
    while let Some(directory) = entries.pop() {
        let Ok(read_dir) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                entries.push(path);
                continue;
            }
            let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
                continue;
            };
            if job::AUTHORING_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()) {
                println!(
                    "Warning: '{}' is an authoring asset inside the runtime asset directory. \
                     Move it to Assets/Sources if it should be converted.",
                    path.display()
                );
            }
        }
    }
}
