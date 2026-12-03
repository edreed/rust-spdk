//! Support for the SPDK `ublk` target.
//!
//! # Examples
//!
//! The following example demonstrates how to create a ublk target, attach a malloc bdev to it, and clean up afterwards.
//!
//! ```rust,no_run
#![doc = include_str!("../../examples/ublk.rs")]
//! ```
#![cfg(feature = "ublk")]
#![cfg_attr(docsrs, doc(cfg(feature = "ublk")))]
mod target;

pub use target::Target;
