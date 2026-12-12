#![cfg_attr(docsrs, doc(cfg(feature = "bdev-module")))]

use std::{
    marker::PhantomData,
    mem::{MaybeUninit, transmute},
    ptr::NonNull,
};

use spdk_sys::{
    spdk_io_channel, spdk_io_channel_from_ctx, spdk_io_channel_get_ctx, spdk_io_channel_ref,
};

use crate::bdev::IoChannel;

/// A trait for BDev I/O channel operations.
///
/// # Safety
///
/// This trait should be considered a marker trait to identify I/O channel context types for BDev
/// implementations. It must not be used outside of this context, and its default implementations
/// may not be overridden.
pub unsafe trait IoChannelOps {
    /// Returns the I/O channel associated with this context.
    fn io_channel(&self) -> IoChannel {
        unsafe {
            transmute(NonNull::new_unchecked(spdk_io_channel_ref(
                spdk_io_channel_from_ctx(self as *const _ as *mut _),
            )))
        }
    }
}

/// A default implementation of `IoChannelOps` for the unit type `()`.
unsafe impl IoChannelOps for () {}

/// A stub implementation of `IoChannelOps` for `MaybeUninit<T>`.
unsafe impl<T> IoChannelOps for MaybeUninit<T>
where
    T: IoChannelOps,
{
    fn io_channel(&self) -> IoChannel {
        unimplemented!("io_channel called on uninitialize context")
    }
}

/// A BDev I/O channel implementation.
///
/// The type parameter `T` is the I/O channel context type for the BDev implementation.
#[repr(transparent)]
pub(super) struct IoChannelImpl<T> {
    channel: NonNull<spdk_io_channel>,
    _ctx: PhantomData<T>,
}

impl<T> IoChannelImpl<T> {
    /// Constructs a new I/O channel from a raw pointer.
    ///
    /// # Safety
    ///
    /// The caller must guarantee that the raw pointer is non-null and valid.
    pub(super) unsafe fn from_raw_unchecked(channel: *mut spdk_io_channel) -> Self {
        // SAFETY: This type is a transparent wrapper around `NonNull<spdk_io_channel>`.
        unsafe { transmute(NonNull::new_unchecked(channel)) }
    }

    /// Returns a reference to the I/O channel context.
    pub fn ctx(&self) -> &T {
        unsafe { &*spdk_io_channel_get_ctx(self.channel.as_ptr()).cast() }
    }
}
