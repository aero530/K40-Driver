//! Userspace driver for the Huion Keydial Remote K40.
//!
//! The device only reports raw button and dial events and shows labels; every binding lives
//! here on the host. Data flow:
//!
//! ```text
//! Transport --events--> daemon loop --> Engine --> Sink (uinput)
//!     ^                     |
//!     +---- worker <--------+  (vendor mode, settings, group name and labels)
//! ```
//!
//! The worker owns all traffic to the device, so slow writes never delay key events.
//! Everything except [`usb`] and [`uinput`] is free of hardware access and tested with fakes.

pub mod config;
pub mod daemon;
pub mod dbus;
pub mod engine;
pub mod keys;
pub mod transport;
#[cfg(target_os = "linux")]
pub mod uinput;
#[cfg(target_os = "linux")]
pub mod usb;
pub mod worker;
