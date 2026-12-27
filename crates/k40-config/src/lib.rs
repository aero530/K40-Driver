//! Configuration GUI for the Huion Keydial Remote K40.
//!
//! The GUI only talks to `k40d` over D-Bus. Everything that can be wrong lives in plain Rust:
//!
//! ```text
//! QML --JSON command--> Session --Effect--> client (D-Bus thread)
//!  ^                       |  ^                 |
//!  +------ JSON view ------+  +----- Event -----+
//! ```
//!
//! [`backend`] is the Qt side of that: one object passing the strings back and forth.

#[cfg(all(feature = "gui", target_os = "linux"))]
pub mod backend;
pub mod client;
#[cfg(all(feature = "gui", target_os = "linux"))]
pub mod gui;
pub mod model;
pub mod presets;
pub mod problems;
pub mod session;
pub mod shortcut;
