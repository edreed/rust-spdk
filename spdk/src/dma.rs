//! Support for Storage Performance Development Kit DMA memory management.
//!
//! This module implements standard Rust memory allocation interfaces using the
//! SPDK memory allocator. The [`Buffer`] object manages a buffer allocated
//! using the SPDK memory allocator that is suitable for use with device I/O.
//!
//! See [Direct Memory Access (DMA) From User
//! Space](https://spdk.io/doc/memory.html) for more information on the SPDK
//! memory management.
use std::{
    alloc::{Allocator, Layout},
    io::{IoSlice, IoSliceMut},
    ops::{Deref, DerefMut},
    ptr::{NonNull, write_bytes},
    slice,
};

use crate::{
    Result,
    env::{CpuCore, NumaNode},
    errors::ENOMEM,
};

/// A buffer type that uniquely owns a contiguous memory region allocated using the [`DmaAllocator`]
/// memory allocator.
///
/// It is semantically a wrapper around a `&[u8]` slice. The helper methods [`as_ioslice`] and
/// [`as_ioslice_mut`] provide convenient ways to obtain I/O slices for device operations.
///
/// [`DmaAllocator`]: crate::alloc::DmaAllocator
/// [`as_ioslice`]: Self::as_ioslice
/// [`as_ioslice_mut`]: Self::as_ioslice_mut
#[repr(transparent)]
pub struct Buffer {
    buf: NonNull<[u8]>,
}

unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    /// Allocates a new [`Buffer`] suitable for use with DMA I/O operations on the current NUMA node.
    pub fn new(layout: Layout) -> Result<Self> {
        Self::new_in(layout, CpuCore::current().numa_node())
    }

    /// Allocates a new [`Buffer`] suitable for use with DMA I/O operations on the specified NUMA
    /// node.
    pub fn new_in(layout: Layout, numa_node: NumaNode) -> Result<Self> {
        let buf = numa_node.dma_allocator().allocate(layout).or(Err(ENOMEM))?;

        Ok(Self { buf })
    }

    /// Allocates a new [`Buffer`] that has its memory zeroed and suitable for use with DMA I/O
    /// operations on the current NUMA node.
    pub fn new_zeroed(layout: Layout) -> Result<Self> {
        Self::new_zeroed_in(layout, CpuCore::current().numa_node())
    }

    /// Allocates a new [`Buffer`] that has its memory zeroed and suitable for use with DMA I/O
    /// operations on the specified NUMA node.
    pub fn new_zeroed_in(layout: Layout, numa_node: NumaNode) -> Result<Self> {
        let buf = numa_node
            .dma_allocator()
            .allocate_zeroed(layout)
            .or(Err(ENOMEM))?;

        Ok(Self { buf })
    }

    /// Gets the underlying bytes as a slice.
    pub fn as_slice(&self) -> &[u8] {
        self
    }

    /// Gets the underlying bytes as a mutable slice.
    pub fn as_slice_mut(&mut self) -> &mut [u8] {
        self
    }

    /// Gets the underlying bytes as an [`IoSlice`].
    pub fn as_ioslice(&self) -> IoSlice<'_> {
        IoSlice::new(self.as_slice())
    }

    /// Gets the underlying bytes as an [`IoSliceMut`].
    pub fn as_ioslice_mut(&mut self) -> IoSliceMut<'_> {
        IoSliceMut::new(self.as_slice_mut())
    }

    /// Resize the buffer.
    pub fn resize(&mut self, new_layout: Layout) -> Result<()> {
        let new_alloc = unsafe {
            NumaNode::any()
                .dma_allocator()
                .reallocate(self.buf.cast(), new_layout)
                .or(Err(ENOMEM))?
        };

        self.buf = new_alloc;
        Ok(())
    }

    /// Sets the bytes of the buffer to zeroes.
    pub fn zero_fill(&mut self) {
        unsafe {
            write_bytes(self.as_mut_ptr(), 0, self.len());
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let ptr = unsafe { NonNull::new_unchecked(self.as_mut_ptr()) };
        let layout = unsafe { Layout::for_value_raw(ptr.as_ptr()) };

        unsafe { NumaNode::any().dma_allocator().deallocate(ptr, layout) };
    }
}

impl Deref for Buffer {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        unsafe { self.buf.as_ref() }
    }
}

impl DerefMut for Buffer {
    fn deref_mut(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.buf.cast().as_ptr(), self.buf.len()) }
    }
}
