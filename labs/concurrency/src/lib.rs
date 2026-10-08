//! Concurrent list and bounded queue experiments with correctness tests.
pub mod delivery;
pub mod list;
pub mod mpsc;
pub mod reclaim;
pub mod spsc;

// Separate frequently written counters on the x86-64 machine used in the report.
// This is an experiment parameter, not a universal CPU cache-line size.
#[repr(align(64))]
pub(crate) struct Padded<T>(pub T);
