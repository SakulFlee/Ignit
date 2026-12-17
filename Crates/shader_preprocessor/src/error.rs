/// Errors produced while registering nodes or assembling shader source.
#[derive(Debug)]
pub enum ShaderPreprocessorError {
    /// A requested node name is not registered in the [`crate::NodeRegistry`].
    UnknownNode {
        /// Name of the missing node.
        name: String,
    },
    /// Two distinct nodes were registered under the same name.
    ConflictingNodeName {
        /// Conflicting node name.
        name: String,
    },
    /// Resolving a node followed a circular dependency chain.
    DependencyCycle {
        /// Node participating in the cycle.
        name: String,
    },
    /// Reading an external shader source file failed.
    Fs(ignit_file_manager::FsError),
}
