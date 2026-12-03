use std::ffi::CStr;

use spdk_sys::{ublk_create_target, ublk_destroy_target, ublk_start_disk};

use crate::{
    Result,
    env::CpuSet,
    thread::{self, Promise, Promissory},
    to_poll_pending_on_ok, to_result,
};

/// Represents the singleton `ublk` target.
///
/// Only one instance of the target can exist at a time. A target started via JSON-RPC cannot be
/// configured or stopped programmatically. However, a target started programatically can have disks
/// attached or detached via JSON-RPC.
#[non_exhaustive]
pub struct Target;

impl Target {
    /// Starts the `ublk` target.
    ///
    /// # Arguments
    ///
    /// * `cpu_set` - An optional CPU set to bind the target to. A value of `None` defaults to the
    ///   set of CPU cores assigned to the application.
    /// * `disable_user_copy` - Whether to disable user copy.
    ///
    /// # Panics
    ///
    /// Panics if called from an SPDK thread other than the application thread.
    pub fn start(cpu_set: Option<&CpuSet>, disable_user_copy: bool) -> Result<Target> {
        assert!(
            thread::is_application(),
            "The ublk target can only be started from the application thread."
        );

        to_result!(unsafe {
            ublk_create_target(
                cpu_set
                    .map(|cs| cs.as_c_str().as_ptr())
                    .unwrap_or(std::ptr::null()),
                disable_user_copy,
            )
        })
        .map(|_| Self)
    }

    /// Stops the `ublk` target.
    ///
    /// # Panics
    ///
    /// Panics if called from an SPDK thread other than the application thread.
    pub async fn stop(self) -> Result<()> {
        assert!(
            thread::is_application(),
            "The ublk target can only be stopped from the application thread."
        );

        Promise::new()
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_ok(p);

                to_poll_pending_on_ok! {
                    unsafe { ublk_destroy_target(Some(cb_fn), cb_arg.cast_mut() as *mut _) }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) };
                    }
                }
            })
            .await
    }

    /// Attaches a disk to the `ublk` target.
    ///
    /// # Arguments
    ///
    /// * `disk_name` - The name of the disk to attach.
    /// * `id` - The ID of the disk.
    /// * `num_queues` - The number of queues for the disk.
    /// * `queue_depth` - The depth of each queue.
    ///
    /// # Panics
    ///
    /// Panics if called from an SPDK thread other than the application thread.
    pub async fn attach_disk(
        &mut self,
        disk_name: &CStr,
        id: u32,
        num_queues: u32,
        queue_depth: u32,
    ) -> Result<()> {
        assert!(
            thread::is_application(),
            "The ublk target can only be modified from the application thread."
        );

        Promise::new().request(|p| {
            let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

            to_poll_pending_on_ok!{
                unsafe {
                    ublk_start_disk(disk_name.as_ptr(), id, num_queues, queue_depth, Some(cb_fn), cb_arg.cast_mut() as *mut _)
                }
                => on ready {
                    unsafe { drop(Promissory::from_raw(cb_arg)) };
                }
            }
        }).await
    }

    /// Detaches a disk from the `ublk` target.
    ///
    /// # Arguments
    ///
    /// * `id` - The ID of the disk to detach.
    ///
    /// # Panics
    ///
    /// Panics if called from an SPDK thread other than the application thread.
    pub async fn detach_disk(&mut self, id: u32) -> Result<()> {
        assert!(
            thread::is_application(),
            "The ublk target can only be modified from the application thread."
        );

        Promise::new()
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok! {
                    unsafe {
                        spdk_sys::ublk_stop_disk(id, Some(cb_fn), cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) };
                    }
                }
            })
            .await
    }
}
