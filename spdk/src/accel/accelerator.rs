use std::{
    ffi::c_void,
    io::{IoSlice, IoSliceMut},
    marker::PhantomData,
    mem::transmute,
    ptr::NonNull,
};

use smallvec::SmallVec;
use spdk_sys::{
    spdk_accel_get_io_channel, spdk_accel_submit_compare, spdk_accel_submit_compress_ext,
    spdk_accel_submit_copy, spdk_accel_submit_copy_crc32c, spdk_accel_submit_copy_crc32cv,
    spdk_accel_submit_crc32c, spdk_accel_submit_crc32cv, spdk_accel_submit_decompress_ext,
    spdk_accel_submit_dualcast, spdk_accel_submit_fill, spdk_accel_submit_xor, spdk_io_channel,
};

use crate::{
    Result,
    errors::{EILSEQ, EINVAL, ENOMEM, Errno},
    thread::{Promise, Promissory},
    to_poll_pending_on_ok,
};

use super::CompressionAlgorithm;

/// Represents an accelerator I/O channel.
///
/// `Accelerator` is a per-[`Thread`] I/O channel used to submit requests to the SPDK's
/// [Acceleration Framework].
///
/// [`Thread`]: crate::thread::Thread
/// [Acceleration Framework]: https://spdk.io/doc/accel_fw.html
#[repr(transparent)]
pub struct Accelerator(NonNull<spdk_io_channel>);

impl Accelerator {
    /// Get an instance of the accelerator I/O channel for the current thread.
    pub fn get() -> Result<Self> {
        NonNull::new(unsafe { spdk_accel_get_io_channel() })
            .map(|ptr| unsafe { transmute(ptr) })
            .ok_or(ENOMEM)
    }

    fn as_ptr(&self) -> *mut spdk_io_channel {
        self.0.as_ptr()
    }

    /// Copies data asynchronously from the source buffer to the destination buffer.
    ///
    /// The source and destination buffers must have the same length.
    pub async fn copy<'a>(&self, dst: &'a mut [u8], src: &'a [u8]) -> Result<()> {
        let nbytes = dst.len();

        if nbytes != src.len() {
            return Err(EINVAL);
        }

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8], &'a [u8])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_copy(
                            self.as_ptr(),
                            dst.as_mut_ptr().cast(),
                            src.as_ptr() as *const _ as *mut _,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
    }

    /// Copies data asynchronously from the source buffer to the two destination buffers.
    ///
    /// The source and destination buffers must all have the same length.
    pub async fn dualcast<'a>(
        &self,
        dst1: &'a mut [u8],
        dst2: &'a mut [u8],
        src: &'a [u8],
    ) -> Result<()> {
        let nbytes = dst1.len();

        if nbytes != dst2.len() || nbytes != src.len() {
            return Err(EINVAL);
        }

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8], &'a [u8])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_dualcast(
                            self.as_ptr(),
                            dst1.as_mut_ptr().cast(),
                            dst2.as_mut_ptr().cast(),
                            src.as_ptr() as *const _ as *mut _,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
    }

    /// A callback function invoked when a compare operation completes.
    ///
    /// The callback receives a pointer to the user-provided context (`cb_arg`) and the status of
    /// the operation. A status of 0 indicates success, -EILSEQ indicates a mismatch, and any other
    /// value indicates an error.
    extern "C" fn compare_complete(cb_arg: *mut c_void, status: i32) {
        let p = unsafe { Promissory::<bool, Errno>::from_raw(cb_arg.cast()) };

        let res = match status {
            0 => Ok(true),
            status if status == -EILSEQ.errno() => Ok(false),
            _ => Err(Errno::from(-status)),
        };

        Promissory::set_result(p, res);
    }

    /// Compares two memory regions asynchronously.
    ///
    /// Returns `Ok(true)` if the regions are identical, `Ok(false)` if they differ, and `Err` on
    /// error.
    ///
    /// The two memory regions must have the same length.
    pub async fn compare<'a>(&self, src1: &'a [u8], src2: &'a [u8]) -> Result<bool> {
        let nbytes = src1.len();

        if nbytes != src2.len() {
            return Err(EINVAL);
        }

        Promise::with_context(PhantomData::<(&Self, &'a [u8])>)
            .request(|p| {
                let (cb_fn, cb_arg) = (Self::compare_complete, Promissory::into_raw(p.clone()));

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_compare(
                            self.as_ptr(),
                            src1.as_ptr() as *const _ as *mut _,
                            src2.as_ptr() as *const _ as *mut _,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
    }

    /// Fills a memory region asynchronously with the specified value.
    pub async fn fill<'a>(&self, dst: &'a mut [u8], value: u8) -> Result<()> {
        let nbytes = dst.len();

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_fill(
                            self.as_ptr(),
                            dst.as_ptr() as *const _ as *mut _,
                            value,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
    }

    /// Computes the CRC-32C checksum of a memory region with the specified seed asynchronously.
    pub async fn compute_crc32c<'a>(&self, src: &'a [u8], seed: u32) -> Result<u32> {
        let nbytes = src.len();
        let mut crc = 0u32;

        Promise::with_context(PhantomData::<(&Self, &'a [u8])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_crc32c(
                            self.as_ptr(),
                            &mut crc,
                            src.as_ptr() as *const _ as *mut _,
                            seed,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
            .map(|_| crc)
    }

    /// Computes the CRC-32C checksum of memory regions described by an array of [`IoSlice`]
    /// structures with the specified seed asynchronously.
    pub async fn compute_crc32c_vectored<'a, S>(
        &self,
        src: &'a [IoSlice<'a>],
        seed: u32,
    ) -> Result<u32> {
        let src_iov_count: u32 = src.len().try_into().or(Err(EINVAL))?;
        let mut crc = 0u32;

        Promise::with_context(PhantomData::<(&Self, &'a [IoSlice<'a>])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_crc32cv(
                            self.as_ptr(),
                            &mut crc,
                            src.as_ptr() as *const _ as *mut _,
                            src_iov_count,
                            seed,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
            .map(|_| crc)
    }

    /// Copies data from source to destination while computing the CRC-32C checksum with the
    /// specified seed asynchronously.
    ///
    /// The destination and source buffers must have the same length.
    pub async fn copy_and_compute_crc32c<'a>(
        &self,
        dst: &'a mut [u8],
        src: &'a [u8],
        seed: u32,
    ) -> Result<u32> {
        let nbytes = dst.len();

        if nbytes != src.len() {
            return Err(EINVAL);
        }

        let mut crc = 0u32;

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8], &'a [u8])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_copy_crc32c(
                            self.as_ptr(),
                            dst.as_ptr() as *mut _,
                            src.as_ptr() as *const _ as *mut _,
                            &mut crc,
                            seed,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
            .map(|_| crc)
    }

    /// Copies data from source to destination while computing the CRC-32C checksum with the
    /// specified seed asynchronously, supporting vectored I/O.
    ///
    /// The destination buffer must have the same length as the sum of all source I/O slices.
    pub async fn copy_and_compute_crc32c_vectored<'a>(
        &self,
        dst: &'a mut [u8],
        src: &'a [IoSlice<'a>],
        seed: u32,
    ) -> Result<u32> {
        let src_count: u32 = src.len().try_into().or(Err(EINVAL))?;
        let nbytes = dst.len();

        if nbytes != src.iter().map(|s| s.len()).sum::<usize>() {
            return Err(EINVAL);
        }

        let mut crc = 0u32;

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8], &'a [IoSlice<'a>])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_copy_crc32cv(
                            self.as_ptr(),
                            dst.as_ptr() as *mut _,
                            src.as_ptr() as *const _ as *mut _,
                            src_count,
                            &mut crc,
                            seed,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
            .map(|_| crc)
    }

    /// Compresses data using the specified algorithm from the source I/O slices into the
    /// destination buffer asynchronously.
    ///
    /// Specify the compression algorithm in the `algo` parameter and the compression level in the
    /// `level` parameter. Use the [`CompressionAlgorithm::levels`] method to determine the valid
    /// range of levels for the chosen algorithm.
    ///
    /// # Returns
    ///
    /// The number of bytes written to the destination buffer on success. An error, otherwise.
    pub async fn compress<'a>(
        &self,
        algo: CompressionAlgorithm,
        level: u32,
        dst: &'a mut [u8],
        src: &'a [IoSlice<'a>],
    ) -> Result<u32> {
        let mut output_size = 0u32;

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8], &'a [IoSlice<'a>])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_compress_ext(
                            self.as_ptr(),
                            dst.as_ptr() as *mut _,
                            dst.len() as u64,
                            src.as_ptr() as *const _ as *mut _,
                            src.len(),
                            algo.into(),
                            level,
                            &mut output_size,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
            .map(|_| output_size)
    }

    /// Decompresses data using the specified algorithm from the source I/O slices into the
    /// destination I/O slices asynchronously.
    ///
    /// # Returns
    ///
    /// The number of bytes written to the destination I/O slices on success. An error, otherwise.
    pub async fn decompress<'a>(
        &self,
        algo: CompressionAlgorithm,
        dst: &'a mut [IoSliceMut<'a>],
        src: &'a [IoSlice<'a>],
    ) -> Result<u32> {
        let mut output_size = 0u32;

        Promise::with_context(PhantomData::<(&Self, &'a mut [IoSliceMut<'a>], &'a [IoSlice<'a>])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_decompress_ext(
                            self.as_ptr(),
                            dst.as_ptr() as *mut _,
                            dst.len(),
                            src.as_ptr() as *const _ as *mut _,
                            src.len(),
                            algo.into(),
                            &mut output_size,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
                .map_err(Into::into)
            })
            .await
            .map(|_| output_size)
    }

    /// Computes the XOR of the source buffers and stores the result in the destination buffer
    /// asynchronously.
    ///
    /// Despite being an array of [`IoSlice`] elements, `srcs` is not treated as a logically
    /// contiguous buffer. Rather, each item in the array references different memory regions of the
    /// same size as the destination buffer. If any of the buffer sizes differ, this method returns
    /// an error.
    pub async fn compute_xor<'a>(&self, dst: &'a mut [u8], srcs: &'a [IoSlice<'a>]) -> Result<()> {
        let nsrcs = srcs.len().try_into().or(Err(EINVAL))?;
        let nbytes = dst.len();

        if srcs.iter().any(|s| s.len() != nbytes) {
            return Err(EINVAL);
        }

        let srcs: SmallVec<[*const u8; 8]> = srcs.iter().map(|s| s.as_ptr()).collect();

        Promise::with_context(PhantomData::<(&Self, &'a mut [u8], &'a [IoSlice<'a>])>)
            .request(|p| {
                let (cb_fn, cb_arg) = Promissory::callback_with_status(p);

                to_poll_pending_on_ok!(
                    unsafe {
                        spdk_accel_submit_xor(
                            self.as_ptr(),
                            dst.as_mut_ptr().cast(),
                            srcs.as_ptr() as *mut _,
                            nsrcs,
                            nbytes as u64,
                            Some(cb_fn),
                            cb_arg.cast_mut() as *mut _)
                    }
                    => on ready {
                        unsafe { drop(Promissory::from_raw(cb_arg)) }
                    }
                )
            })
            .await
    }
}

impl Drop for Accelerator {
    fn drop(&mut self) {
        // SAFETY: The pointer is guaranteed to be non-null and valid as it was obtained from
        // spdk_accel_get_io_channel.
        unsafe { spdk_sys::spdk_put_io_channel(self.0.as_ptr()) };
    }
}
