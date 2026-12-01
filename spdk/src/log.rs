//! Logging facilities based on the Storage Performance Develepment Kit (SPDK) logger.
//!
//! SPDK-based programs use the facilities of this module to configure and log messages at various
//! priorities through the SPDK logger.
//!
//! # Usage
//!
//! Users log messages at specific priorities using the macros [`error!`], [`notice!`], [`warn!`],
//! [`info!`], and [`debug!`], listed in priority order from highest to lowest. The logging
//! threshold, represented by [`LogLevel`], determines the priority levels that will be emitted by
//! the logger. A log message at or below the threshold will be emitted by the logger. A generic
//! logging macro, [`log!`], is also provided for logging at arbitrary priority levels.
//!
//! The more verbose [`info!`] and [`debug!`] messages are filtered by log components in addition to
//! the verbosity level. A log component represents a specific subsystem or module with the SPDK
//! logging system. They are disabled by default and typically enabled via the SPDK `--logflag`
//! command-line option. See [`LogComponent`] for more details.
//!
//! Each of these macros also accepts [`format!`]-style arguments for constructing the log message.
pub use spdk_log::*;
