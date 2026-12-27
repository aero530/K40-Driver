//! Configuration GUI for the Huion Keydial Remote K40.
//!
//! The GUI only talks to `k40d` over D-Bus. Everything that can be wrong lives in plain Rust:
//!
//! ```text
//! ui  --JSON command--> Session --Effect--> client (D-Bus thread)
//!  ^                       |  ^                 |
//!  +------ JSON view ------+  +----- Event -----+
//! ```
//!
//! [`gui`] is the window around that; [`ui`] draws the view with egui.

pub mod client;
#[cfg(all(feature = "gui", target_os = "linux"))]
pub mod gui;
pub mod model;
pub mod presets;
pub mod problems;
pub mod session;
pub mod shortcut;
#[cfg(all(feature = "gui", target_os = "linux"))]
pub mod ui;
