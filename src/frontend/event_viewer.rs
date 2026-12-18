//! Bounded, read-only event projection shared by terminal frontends.

pub mod capture;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod live;
