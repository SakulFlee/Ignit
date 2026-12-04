mod access;
mod commands;
mod executor;
mod merge;
mod param_function;
mod param_resource;
mod runner;
mod schedule;
#[allow(clippy::module_inception)]
mod system;

pub use access::ComponentAccess;
pub use commands::Commands;
pub use executor::{Executor, SnapshotExecutor};
pub use merge::Snapshot;
pub use param_resource::{Res, ResMut};
pub use schedule::{Schedule, SystemSet};
pub use system::{
    FunctionSystem, FunctionSystemMetadata, IntoSystem, LOW_PRIORITY_INTERVAL, System,
    WithInterval, low_priority, with_interval,
};

#[cfg(test)]
mod tests;
