//! Small, runnable companions to the blog series; not a production queue library.
pub mod list;
pub mod mpsc;
pub mod spsc;

// Separate frequently written counters on the x86-64 machine used in the report.
// This is an experiment parameter, not a universal CPU cache-line size.
#[repr(align(64))]
pub(crate) struct Padded<T>(pub T);
