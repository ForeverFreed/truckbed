//! Library management: interpreting folders, scanning, probing and watching.

pub mod manager;
pub mod naming;
pub mod probe;
pub mod scan;
pub mod watch;

#[cfg(test)]
mod tests;

pub use manager::{
    IndexPhase, IndexStatus, IndexStop, LibraryManager, MetadataRefresher, NoMetadata, Phase,
    Progress, ScanOptions, TaskStatus,
};
pub use probe::Prober;
pub use watch::LibraryWatcher;
