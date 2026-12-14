//! Owned sub-structs grouping `Maolan` fields by concern.

mod automation;
mod runtime;
mod state;
mod transport;

pub use state::*;
pub(crate) type MeterSnapshotData = (Vec<f32>, Vec<(String, Vec<f32>)>);
