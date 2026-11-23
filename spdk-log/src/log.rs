use core::slice;
use std::{
    cell::UnsafeCell,
    ffi::CStr,
    fmt::Arguments,
    io::{Cursor, ErrorKind, Seek, Write},
    mem::{self, transmute},
    panic::Location,
    ptr::NonNull,
};

use spdk_sys::{
    spdk_log, spdk_log_clear_flag, spdk_log_flag, spdk_log_get_first_flag, spdk_log_get_level,
    spdk_log_get_next_flag, spdk_log_get_print_level,
    spdk_log_level::{self, *},
    spdk_log_set_flag, spdk_log_set_level, spdk_log_set_print_level,
};
use static_assertions::const_assert_eq;

const LOG_BUF_SIZE: usize = 1024;

thread_local! {
    static LOG_BUF: UnsafeCell<[u8; LOG_BUF_SIZE]> = const { UnsafeCell::new([0; LOG_BUF_SIZE]) };
}

/// A log component represents a specific subsystem or module within the SPDK logging system.
///
/// Log components are used to filter the more verbose [`info!`] and [`debug!`] log messages. They are
/// disabled by default and typically enabled via the SPDK `--logflag` command-line option. If any
/// log component is enabled, the log level is set to [`LogLevel::Debug`] for debug builds and
/// [`LogLevel::Info`] for release builds when the command-line arguments are parsed by
/// [`Runtime::from_cmdline`], [`runtime::Builder::from_cmdline`] or [`cli::Parser::parse`] methods.
///
/// To create a new log component, use the [`register_component!`] macro.
///
/// [`Runtime::from_cmdline`]: ../runtime/runtime/struct.Runtime.html#method.from_cmdline
/// [`runtime::Builder::from_cmdline`]: ../runtime/runtime/struct.Builder.html#method.from_cmdline
/// [`cli::Parser::parse`]: ../cli/trait.Parser.html#method.parse
/// [`register_component!`]: ../log/macro.register_component.html
/// [`info!`]: ../log/macro.info.html
/// [`debug!`]: ../log/macro.debug.html
#[repr(transparent)]
pub struct LogComponent {
    #[doc(hidden)]
    pub flag: spdk_log_flag,
}

unsafe impl Send for LogComponent {}
unsafe impl Sync for LogComponent {}

impl LogComponent {
    /// Creates a new log component with the given name.
    ///
    /// This function is used internally by the [`register_component!`] macro to create a new log
    /// component. It should not be called directly by user code.
    ///
    /// [`register_component!`]: ../log/macro.register_component.html
    #[doc(hidden)]
    pub const fn new(name: &'static CStr) -> Self {
        let mut this: Self = unsafe { mem::zeroed() };

        this.flag.name = name.as_ptr();

        this
    }

    /// Returns the name of the log component as a C string.
    #[inline(always)]
    pub fn name(&self) -> &CStr {
        unsafe { CStr::from_ptr(self.flag.name) }
    }

    /// Returns whether the log component is enabled.
    #[inline(always)]
    pub fn is_enabled(&self) -> bool {
        self.flag.enabled
    }

    /// Enables or disables the log component.
    pub fn enable(&self, enable: bool) {
        if enable {
            unsafe { spdk_log_set_flag(self.flag.name) };
        } else {
            unsafe { spdk_log_clear_flag(self.flag.name) };
        }
    }

    /// Returns the first registered log component, if any.
    fn first() -> Option<&'static Self> {
        // SAFETY: If `spdk_log_get_first_flag` returns a non-null pointer, it is safe to transmute
        // it to a reference to `Self` since the latter is a transparent wrapper around
        // `spdk_log_flag`.
        //
        // Log components are registered during program initialization and live for the duration of
        // the program's lifetime.
        NonNull::new(unsafe { spdk_log_get_first_flag() }).map(|ptr| unsafe { transmute(ptr) })
    }

    /// Returns the next registered log component, if any.
    fn next(&self) -> Option<&'static Self> {
        // SAFETY: If `spdk_log_get_next_flag` returns a non-null pointer, it is safe to transmute
        // it to a reference to `Self` since the latter is a transparent wrapper around
        // `spdk_log_flag`.
        //
        // Log components are registered during program initialization and live for the duration of
        // the program's lifetime.
        NonNull::new(unsafe { spdk_log_get_next_flag(&self.flag as *const _ as *mut _) })
            .map(|ptr| unsafe { transmute(ptr) })
    }
}

/// Registers a new log component with the SPDK logging system for use with [`info!`] and [`debug!`]
/// log messages.
///
/// Log components are used to filter the more verbose [`info!`] and [`debug!`] log messages. They are
/// disabled by default and typically enabled via the SPDK `--logflag` command-line option. If one
/// is enabled, the log level is set to [`LogLevel::Debug`] for debug builds and [`LogLevel::Info`]
/// for release builds.
///
/// [`info!`]: ../log/macro.info.html
/// [`debug!`]: ../log/macro.debug.html
#[macro_export]
macro_rules! register_component {
    ($name:ident) => {
        ::pastey::paste! {
            #[doc(hidden)]
            const [<SPDK_LOG_ $name:snake:upper _NAME>]: &CStr = unsafe {
                ::std::ffi::CStr::from_ptr(::std::concat!(::std::stringify!($name), "\0").as_ptr() as *const i8)
            };

            #[doc(hidden)]
            static mut [<SPDK_LOG_ $name:snake:upper>]: $crate::log::LogComponent = $crate::log::LogComponent::new(
                [<SPDK_LOG_ $name:snake:upper _NAME>]
            );

            #[doc(hidden)]
            #[::static_init::constructor]
            extern "C" fn [<register_ $name:snake:lower _component>]() {
                unsafe {
                    ::spdk_sys::spdk_log_register_flag(
                        [<SPDK_LOG_ $name:snake:upper _NAME>].as_ptr(),
                        &mut [<SPDK_LOG_ $name:snake:upper>].flag)
                };
            }

            #[doc(hidden)]
            #[inline(always)]
            pub fn $name() -> &'static $crate::log::LogComponent {
                unsafe { &[<SPDK_LOG_ $name:snake:upper>] }
            }
        }
    };
}

/// Enables or disables a log component.
#[macro_export]
macro_rules! enable_component {
    ($comp:path, $enable:expr) => {
        $comp().enable($enable);
    };
}

/// Enables or disables a log component by its name.
///
/// The `name` parameter may contain a single name or a glob pattern as expanded by [`fnmatch`] with
/// the `FNM_CASEFOLD` flag set. In the latter case all matching components will be enabled or
/// disabled accordingly. If the string `c"all"` is passed, all log components will be enabled or
/// disabled accordingly.
///
/// [`fnmatch`]: https://www.man7.org/linux/man-pages/man3/fnmatch.3.html
pub fn enable_component_by_name(name: &CStr, enable: bool) {
    if enable {
        unsafe { spdk_log_set_flag(name.as_ptr()) };
    } else {
        unsafe { spdk_log_clear_flag(name.as_ptr()) };
    }
}

/// An iterator over all registered log components.
pub struct LogComponents {
    next: Option<&'static LogComponent>,
}

impl LogComponents {
    /// Creates a new iterator over all registered log components.
    fn new() -> Self {
        Self {
            next: LogComponent::first(),
        }
    }
}

impl Default for LogComponents {
    fn default() -> Self {
        Self::new()
    }
}

impl Iterator for LogComponents {
    type Item = &'static LogComponent;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(current) = self.next.take() {
            self.next = current.next();
            return Some(current);
        }

        None
    }
}

/// Gets an iterator over all registered log components.
///
/// # Examples
///
/// ```rust,no_run
/// use spdk::log;
///
/// for component in log::components() {
///     println!(
///         "Log component \"{}\" is {}.",
///         component.name(),
///         if component.is_enabled() {
///             "enabled"
///         } else {
///             "disabled"
///         }
///     );
/// }
/// ```
pub fn components() -> LogComponents {
    LogComponents::new()
}

/// An enum representing the verbosity levels of the SPDK logger.
///
/// Each level has an integer value inversely proportional to its verbosity. Only log traces with a
/// level value lower or equal to the current verbosity threshold will be emitted by the logger;
/// level values greater than the threshold will be ignored.
///
/// The SPDK logger emits messages to two destinations: the system log and the standard error
/// output. Each logging destination has its own verbosity threshold. The current verbosity
/// threshold can be set for each using the [`set_syslog_level`] and [`set_stderr_level`] functions,
/// respectively. The default threadhold for each is [`Notice`].
///
/// The more verbose [`Info`] and [`Debug`] levels are filtered by log components in addition to the
/// verbosity level. See [`LogComponent`] for more details.
///
/// [`Debug`]: LogLevel::Debug
/// [`Info`]: LogLevel::Info
/// [`Notice`]: LogLevel::Notice
#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    /// A sentinal value indicating all logging should be disabled.
    Disabled = -1,

    /// The "error" level.
    ///
    /// It indicates an error condition causing the failure of an operation.
    Error = 0,

    /// The "warning" level.
    ///
    /// It indicates a warning condition that could result in degraded performance or functionality.
    Warn = 1,

    /// The "notice" level.
    ///
    /// It indicates a normal but significant information.
    #[default]
    Notice = 2,

    /// The "information" level.
    ///
    /// It indicates an informational but lower-priority message.
    Info = 3,

    /// The "debug" level.
    ///
    /// It indicates a verbose message useful for debugging.
    Debug = 4,
}

impl From<spdk_log_level> for LogLevel {
    fn from(value: spdk_log_level) -> Self {
        assert!(
            value >= SPDK_LOG_DISABLED && value <= SPDK_LOG_DEBUG,
            "invalid log level: {:?}",
            value
        );
        // SAFETY: The specified value is within the correct range for direct transmutation.
        unsafe { transmute(value as i8) }
    }
}

impl From<LogLevel> for spdk_log_level {
    fn from(value: LogLevel) -> Self {
        // SAFETY: `Type` has a 1:1 mapping to `spdk_log_level` values.
        unsafe { transmute(value as i32) }
    }
}

const_assert_eq!(LogLevel::Disabled as i32, SPDK_LOG_DISABLED as i32);
const_assert_eq!(LogLevel::Error as i32, SPDK_LOG_ERROR as i32);
const_assert_eq!(LogLevel::Warn as i32, SPDK_LOG_WARN as i32);
const_assert_eq!(LogLevel::Notice as i32, SPDK_LOG_NOTICE as i32);
const_assert_eq!(LogLevel::Info as i32, SPDK_LOG_INFO as i32);
const_assert_eq!(LogLevel::Debug as i32, SPDK_LOG_DEBUG as i32);

const LOG_MSG_TRUNCATED: &str = "...";

/// The internal logging function. It should only be called by one of the logging macros.
#[doc(hidden)]
pub fn __log(level: LogLevel, location: &'static Location<'static>, args: Arguments<'_>) {
    let msg = args.as_str().unwrap_or_else(|| {
        LOG_BUF.with(move |buf| {
            // SAFETY: The logging function is not re-entrant, so it is safe to obtain a mutable
            // reference to the buffer.
            let raw_msg = unsafe { buf.as_mut_unchecked().as_mut_slice() };
            let mut msg_writer = Cursor::new(&mut *raw_msg);

            msg_writer
                .write_fmt(args)
                .or_else(|e| {
                    assert!(
                        e.kind() == ErrorKind::WriteZero,
                        "unexpected log write error: {}",
                        e
                    );
                    assert!(
                        msg_writer.position() > LOG_MSG_TRUNCATED.len() as u64,
                        "not enough space to write truncation message"
                    );

                    msg_writer
                        .seek_relative(-(LOG_MSG_TRUNCATED.len() as i64))
                        .expect("cursor rewound");
                    msg_writer.write_all(LOG_MSG_TRUNCATED.as_bytes())
                })
                .expect("log message written");

            let msg_len = msg_writer.position() as usize;

            debug_assert!(
                msg_len <= raw_msg.len(),
                "log message length exceeds buffer size"
            );

            // SAFETY: We have verified that `msg_len` does not exceed the length of `raw_msg`, so
            // it is safe to create a slice of this length.
            let raw_msg = unsafe { slice::from_raw_parts(&raw_msg[0], msg_len) };

            // SAFETY: The formatted string was already written as UTF-8.
            unsafe { str::from_utf8_unchecked(raw_msg) }
        })
    });

    unsafe {
        spdk_log(
            level.into(),
            location.file_as_c_str().as_ptr(),
            location.line() as i32,
            c"".as_ptr(),
            c"%.*s\n".as_ptr(),
            msg.len(),
            msg.as_ptr(),
        )
    };
}

/// Returns the current `syslog` logging threshold.
///
/// Log level values above the current threshold are not emitted to `syslog`.
pub fn syslog_level() -> LogLevel {
    unsafe { spdk_log_get_level() }.into()
}

/// Sets the current `syslog` logging threshold.
///
/// Log level values above the current threshold are not emitted to `syslog`. Specify
/// [`LogLevel::Disabled`] to disable logging to `syslog`.
pub fn set_syslog_level(level: LogLevel) {
    unsafe { spdk_log_set_level(level.into()) };
}

/// Returns the current `stderr` logging threshold.
///
/// Log level values above the current threshold are not emitted to `stderr`.
pub fn stderr_level() -> LogLevel {
    unsafe { spdk_log_get_print_level() }.into()
}

/// Sets the current `stderr` logging threshold.
///
/// Log level values above the current threshold are not emitted to `stderr`. Specify
/// [`LogLevel::Disabled`] to disable logging to `stderr`.
pub fn set_stderr_level(level: LogLevel) {
    unsafe { spdk_log_set_print_level(level.into()) };
}

/// Returns whether the log at the specified level is enabled for either `syslog` or `stderr` and,
/// optionally, for the specified log component. If no component is specified, only the level
/// thresholds are checked.
#[macro_export]
macro_rules! log_enabled {
    ($lvl:expr) => {
        $lvl <= $crate::log::syslog_level() || $lvl <= $crate::log::stderr_level()
    };
    (component: $comp:path, $lvl:expr) => {
        $comp().is_enabled()
            && ($lvl <= $crate::log::syslog_level() || $lvl <= $crate::log::stderr_level())
    };
}

/// The standard logging macro.
///
/// It logs a message at the specified [`LogLevel`] with the [`format!`]-style argument list. The
/// message is only emitted if the log level is less than or equal to either the `syslog` or `stderr`
/// logging thresholds.
///
/// An optional log component can be specified using the `component:` syntax. If present, the log
/// message will only be emitted if the component is enabled.
#[macro_export]
macro_rules! log {
    ($lvl:expr, $fmt:expr) => {
        if $crate::log_enabled!($lvl) {
            #[cold]
            $crate::log::__log(
                $lvl,
                ::std::panic::Location::caller(),
                ::std::format_args!($fmt));
        }
    };
    ($lvl:expr, $fmt:expr, $($args:tt)*) => {
        if $crate::log_enabled!($lvl) {
            #[cold]
            $crate::log::__log(
                $lvl,
                ::std::panic::Location::caller(),
                ::std::format_args!($fmt, $($args)*));
        }
    };
    (component: $comp:path, $lvl:expr, $fmt:expr) => {
        if $crate::log_enabled!(component: $comp, $lvl) {
            #[cold]
            $crate::log::__log(
                $lvl,
                ::std::panic::Location::caller(),
                ::std::format_args!($fmt));
        }
    };
    (component: $comp:path, $lvl:expr, $fmt:expr, $($args:tt)*) => {
        if $crate::log_enabled!(component: $comp, $lvl) {
            #[cold]
            $crate::log::__log(
                $lvl,
                ::std::panic::Location::caller(),
                ::std::format_args!($fmt, $($args)*));
        }
    };
}

/// The error logging macro.
///
/// It logs a message at the [`LogLevel::Error`] level with the [`format!`]-style argument list. The
/// message is only emitted if the log level is greater than or equal to the `LogLevel::Error`.
#[macro_export]
macro_rules! error {
    ($fmt:expr) => {
        $crate::log!($crate::log::LogLevel::Error, $fmt);
    };
    ($fmt:expr, $($args:tt)*) => {
        $crate::log!($crate::log::LogLevel::Error, $fmt, $($args)*);
    };
}

/// The warning logging macro.
///
/// It logs a message at the [`LogLevel::Warn`] level with the [`format!`]-style argument list. The
/// message is only emitted if the log level is greater than or equal to the `LogLevel::Warn`.
#[macro_export]
macro_rules! warn {
    ($fmt:expr) => {
        $crate::log!($crate::log::LogLevel::Warn, $fmt);
    };
    ($fmt:expr, $($args:tt)*) => {
        $crate::log!($crate::log::LogLevel::Warn, $fmt, $($args)*);
    };
}

/// The notice logging macro.
///
/// It logs a message at the [`LogLevel::Notice`] level with the [`format!`]-style argument list. The
/// message is only emitted if the log level is greater than or equal to the `LogLevel::Notice`.
#[macro_export]
macro_rules! notice {
    ($fmt:expr) => {
        $crate::log!($crate::log::LogLevel::Notice, $fmt);
    };
    ($fmt:expr, $($args:tt)*) => {
        $crate::log!($crate::log::LogLevel::Notice, $fmt, $($args)*);
    };
}

/// The informational logging macro.
///
/// It logs a message for the specified log component at the [`LogLevel::Info`] level with the
/// [`format!`]-style argument list. The message is only emitted if the log level is greater than or
/// equal to the `LogLevel::Info` and the log component is enabled.
#[macro_export]
macro_rules! info {
    ($comp:path, $fmt:expr) => {
        $crate::log!(component: $comp, $crate::log::LogLevel::Info, $fmt);
    };
    ($comp:path, $fmt:expr, $($args:tt)*) => {
        $crate::log!(component: $comp, $crate::log::LogLevel::Info, $fmt, $($args)*);
    };
}

/// The debug logging macro.
///
/// It logs a message for the specified log component at the [`LogLevel::Debug`] level with the
/// [`format!`]-style argument list. The message is only emitted if the log level is greater than or
/// equal to the `LogLevel::Debug` and the log component is enabled.
#[macro_export]
macro_rules! debug {
    ($comp:path, $fmt:expr) => {
        #[cfg(debug_assertions)]
        $crate::log!(component: $comp, $crate::log::LogLevel::Debug, $fmt);
    };
    ($comp:path, $fmt:expr, $($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log!(component: $comp, $crate::log::LogLevel::Debug, $fmt, $($args)*);
    };
}
