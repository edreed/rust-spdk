use std::{
    cell::Cell,
    env,
    ffi::{CStr, CString, c_void},
    future::Future,
    mem::{MaybeUninit, size_of, transmute},
    os::raw::{c_char, c_int},
    ptr::{addr_of_mut, null},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

use event_listener::{Event, listener};
use spdk_sys::{
    SPDK_APP_PARSE_ARGS_SUCCESS, spdk_app_opts, spdk_app_opts_init, spdk_app_parse_args,
    spdk_app_shutdown_cb, spdk_app_start, spdk_app_stop,
};
use static_init::dynamic;
use ternary_rs::if_else;

use crate::{
    Result,
    errors::{EINVAL, Errno},
    runtime::{Reactor, reactors},
    task::{LocalTask, RcTask},
    thread::{self, App, Thread},
};

/// Builds a runtime using the Application Framework component of the
/// [SPDK Event Framework][SPEF].
///
/// `Builder` implements a fluent-style interface enabling custom configuration
/// through chaining function calls. The `Runtime` object is constructed by
/// calling the [`build`] method.
///
/// [SPEF]: https://spdk.io/doc/event.html
/// [`build`]: method@Self::build
#[repr(transparent)]
pub struct Builder(spdk_app_opts);

#[dynamic]
static ARGV_CSTRING: Vec<CString> = env::args().map(|a| CString::new(a).unwrap()).collect();

#[dynamic]
static APP_NAME: CString = CString::new(
    env::current_exe()
        .unwrap()
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_string(),
)
.unwrap();

impl Builder {
    /// Returns a new builder with default values.
    pub fn new() -> Self {
        let mut opts = MaybeUninit::uninit();

        unsafe { spdk_app_opts_init(opts.as_mut_ptr(), size_of::<spdk_app_opts>()) };

        // SAFETY: We have initialized the `spdk_app_opts` struct and `Builder` is a transparent
        // wrapper around it.
        unsafe { transmute(opts.assume_init()) }
    }

    /// Returns a new builder with values initialized from the given
    /// [`spdk_app_opts`] struct.
    ///
    /// # Note
    ///
    /// This function is only intended for use by the [`Parser`] derive macro. It is not supported
    /// for public use.
    ///
    /// [`spdk_app_opts`]: ../../spdk_sys/struct.spdk_app_opts.html
    /// [`Parser`]: derive@crate::cli::Parser
    #[doc(hidden)]
    pub fn from_options(opts: spdk_app_opts) -> Self {
        let mut builder = Self(opts);

        if builder.0.name.is_null() {
            builder.with_name(&APP_NAME);
        }

        builder
    }

    /// Returns a new builder with values initialized from the command line.
    pub fn from_cmdline() -> Result<Self> {
        let argv: Vec<*const c_char> = ARGV_CSTRING.iter().map(|a| a.as_ptr()).collect();
        let mut builder = Self::new();

        unsafe {
            let rc = spdk_app_parse_args(
                argv.len() as c_int,
                argv.as_ptr() as *mut *mut c_char,
                addr_of_mut!(builder.0),
                null(),
                null(),
                None,
                None,
            );

            if rc != SPDK_APP_PARSE_ARGS_SUCCESS {
                return Err(EINVAL);
            }
        }

        Ok(builder)
    }

    /// Sets the runtime name.
    pub fn with_name(&mut self, name: &CStr) -> &mut Self {
        self.0.name = name.as_ptr();
        self
    }

    /// Sets the configuration file used to initialize SPDK subsystems.
    ///
    /// The subsystem configuration file is a JSON formatted file. The
    /// format is documented in [`$SPDK/lib/init/json_config.c`][SCFG].
    ///
    /// [SCFG]: https://github.com/spdk/spdk/blob/master/lib/init/json_config.c
    pub fn with_config_file(&mut self, path: &CStr) -> &mut Self {
        self.0.json_config_file = path.as_ptr();
        self
    }

    /// Sets whether to ignore errors parsing the subsystem configuration
    /// file.
    pub fn ignore_config_errors(&mut self, ignore: bool) -> &mut Self {
        self.0.json_config_ignore_errors = ignore;
        self
    }

    /// Sets whether to enable coredumps.
    pub fn enable_coredump(&mut self, enable: bool) -> &mut Self {
        self.0.enable_coredump = enable;
        self
    }

    /// Sets the shutdown callback for the runtime.
    ///
    /// If `None` is provided, the [`runtime::shutdown`] function will be called. If overridden, the
    /// provided callback should call the `runtime::shutdown` function to ensure callers of
    /// [`runtime::wait_for_shutdown`] and [`runtime::is_shutting_down`] are properly notified.
    ///
    /// [`runtime::shutdown`]: crate::runtime::shutdown
    /// [`runtime::wait_for_shutdown`]: crate::runtime::wait_for_shutdown
    /// [`runtime::is_shutting_down`]: crate::runtime::is_shutting_down
    pub fn with_shutdown_callback(&mut self, callback: spdk_app_shutdown_cb) -> &mut Self {
        self.0.shutdown_cb = callback;
        self
    }

    /// Sets the RPC server address.
    ///
    /// The address may be a Unix domain socker or TPC/IP address and port. If `None` is specified,
    /// the RPC server will be disabled.
    ///
    /// If not overriden by this method, the RPC server will use the default address specified by
    /// SPDK.
    ///
    /// # Panics
    ///
    /// This method panics if the [`wait_for_rpc`] method has been called and the flag has been set
    /// to `true`.
    ///
    /// [`wait_for_rpc`]: Self::wait_for_rpc
    pub fn set_rpc_address(&mut self, addr: Option<&CStr>) -> &mut Self {
        assert!(
            !self.0.delay_subsystem_init,
            "Cannot set RPC server address after setting \"wait for RPC\" to `true`"
        );
        self.0.rpc_addr = addr.map_or(null(), |a| a.as_ptr());
        self
    }

    /// Sets whether to wait for RPC before initializing subsystems.
    ///
    /// If set to `true`, the runtime will pause the application before initializing subsystems so
    /// that they can be configured via JSON-RPC prior to subsystem initialization. To resume the
    /// application and initiate subsystem initialization, the user must send the
    /// `framework_start_init` JSON-RPC command. See the [JSON-RPC] documentation for details.
    ///
    /// # Panics
    ///
    /// This method panics if the JSON-RPC server has been disabled.
    ///
    /// [JSON-RPC]: https://spdk.io/doc/jsonrpc.html
    pub fn wait_for_rpc(&mut self, wait: bool) -> &mut Self {
        assert!(
            !self.0.rpc_addr.is_null() || !wait,
            "Cannot wait for RPC if the RPC server is disabled"
        );

        self.0.delay_subsystem_init = wait;
        self
    }

    /// Creates the configured `Runtime`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use spdk::runtime::Builder;
    /// use std::ffi::CStr;
    ///
    /// const MY_APP_NAME: &CStr = c"my_app";
    ///
    /// fn main() {
    ///     let rt = Builder::new()
    ///         .with_name(MY_APP_NAME)
    ///         .build();
    ///
    ///     rt.block_on(async {
    ///         println!("Hello, World!");
    ///     });
    /// }
    /// ```
    pub fn build(&mut self) -> Runtime {
        let shutdown_cb = self.0.shutdown_cb;

        if shutdown_cb.is_none() {
            self.0.shutdown_cb = Some(signal_shutdown);
        }

        Runtime(Cell::new(self.0))
    }
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

static SHUTDOWN_STARTED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_EVENT: Event = Event::new();

/// A runtime implemented using the Application Framework component of the
/// [SPDK Event Framework][SPEF].
///
/// [SPEF]: https://spdk.io/doc/event.html
pub struct Runtime(Cell<spdk_app_opts>);

impl Runtime {
    /// Returns a new default runtime.
    pub fn new() -> Self {
        Builder::new().with_name(APP_NAME.as_c_str()).build()
    }

    /// Returns a new runtime initialized from the command line.
    pub fn from_cmdline() -> Result<Self> {
        Ok(Builder::from_cmdline()?
            .with_name(APP_NAME.as_c_str())
            .build())
    }

    /// A callback invoked to start the application's main future on the
    /// Application Framework.
    unsafe extern "C" fn handle_start<F>(ctx: *mut c_void)
    where
        F: Future<Output = ()> + 'static,
        F::Output: 'static,
    {
        let task = unsafe { Rc::from_raw(ctx.cast::<LocalTask<'_, Thread<App>, F, ()>>()) };

        RcTask::schedule(task);
    }

    /// Starts the SPDK Application Framework with the given future.
    fn start<F>(&self, fut: F)
    where
        F: Future<Output = ()> + 'static,
    {
        let task = LocalTask::new(thread::application(), fut);
        let ctx = Rc::into_raw(task).cast_mut();

        let res =
            unsafe { spdk_app_start(self.0.as_ptr(), Some(Self::handle_start::<F>), ctx.cast()) };

        if res != 0 {
            // TODO: Use spdk logging to log error.
            println!(
                "*ERROR*: Failed to start app: {}",
                if_else!(res < 0, Errno::new(-res), EINVAL)
            );
        }
    }

    /// Runs a future to completion on the SPDK Application Framework.
    ///
    /// This function initializes the SPDK Application Framework and runs the
    /// given future to completion on the current thread. Any tasks which the
    /// future spawns internally will be executed on this runtime.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use spdk::runtime::Runtime;
    /// use std::ffi::CStr;
    ///
    /// const MY_APP_NAME: &CStr = c"my_app";
    ///
    /// fn main() {
    ///     let rt = Runtime::new();
    ///
    ///     rt.block_on(async {
    ///         println!("Hello, World!");
    ///     });
    /// }
    /// ```
    pub fn block_on<F>(&self, fut: F)
    where
        F: Future<Output = ()> + 'static,
        F::Output: 'static,
    {
        struct StopGuard;

        impl Drop for StopGuard {
            fn drop(&mut self) {
                unsafe {
                    spdk_app_stop(0);
                }
            }
        }

        let wrapped_fut = async move {
            let _sg = StopGuard {};

            // Ensure each reactor has an spdk_thread associated with it and
            // collect their exit signals.
            let exits: Vec<_> = reactors().filter_map(Reactor::init).collect();

            fut.await;

            // Send exit signals to each reactor.
            exits.into_iter().for_each(|e| e.send(()).unwrap());
        };

        self.start(wrapped_fut);
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

/// A callback invoked when the process receives a signal to shut down.
unsafe extern "C" fn signal_shutdown() {
    shutdown();
}

/// Starts shutting down the Application Framework.
pub fn shutdown() {
    SHUTDOWN_STARTED.store(true, Ordering::SeqCst);
    SHUTDOWN_EVENT.notify(usize::MAX);
}

/// Returns whether the Application Framework is shutting down.
pub fn is_shutting_down() -> bool {
    SHUTDOWN_STARTED.load(Ordering::Relaxed)
}

/// Asynchronously waits for the Application Framework to receive the signal to shut down.
pub async fn wait_for_shutdown() {
    loop {
        // Check the shutdown flag to avoid unecessarily creating the listener if set.
        if SHUTDOWN_STARTED.load(Ordering::SeqCst) {
            break;
        }

        listener!(SHUTDOWN_EVENT => listener);

        // Check the flag again to avoid missing a notification sent after the initial check but
        // before creating the listener.
        if SHUTDOWN_STARTED.load(Ordering::SeqCst) {
            break;
        }

        listener.await
    }
}
