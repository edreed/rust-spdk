//! Support for the SPDK [Acceleration Framework].
//!
//! The Acceleration Framework provides a framework for abstracting acceleration capabilities
//! implemented through plug-in modules and low-level libraries. The SPDK provides several plug-in
//! modules for hardware acceleration engines. It also provides a default software implementation
//! enabling use of the framework even in the absence of hardware acceleration.
//!
//! Hardware accelerators are configured through JSON-RPC commands issued prior to subsystem
//! initialization. Enabling and configuring a hardware accelerator requires that the
//! `--wait-for-rpc` option be passed on the command-line to the SPDK application or the
//! [`runtime::Builder::wait_for_rpc`] method be called with the `wait` parameter set to `true.` For
//! details on configuring hardware accelerators, refer to the [Acceleration Framework]
//! documentation.
//!
//! If no hardware accelerators are configured, the framework will fall back to the default software
//! implementation.
//!
//! [Acceleration Framework]: https://spdk.io/doc/accel_fw.html
//! [`runtime::Builder::wait_for_rpc`]: crate::runtime::Builder::wait_for_rpc
#![cfg(feature = "accel")]
#![cfg_attr(docsrs, doc(cfg(feature = "accel")))]
mod accelerator;
mod compress;

pub use accelerator::Accelerator;
pub use compress::CompressionAlgorithm;
