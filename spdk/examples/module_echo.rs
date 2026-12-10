//! # Echo BDev Module
//!
//! A custom block device module that satisfies read requests from a separate write request.
use std::{
    ffi::CStr,
    io::{BufRead, Cursor, IoSlice, Write},
    mem::transmute,
    ops::ControlFlow,
};

use futures::future::join;
use spdk::{
    accel::Accelerator,
    bdev::{BDev, BDevImpl, BDevOps, IoChannelImpl, IoRequest, IoType, ModuleOps, Owned},
    dma,
    errors::{ENOTSUP, Errno},
    log::{debug, info, notice},
    runtime::reactors,
    sync::{Condvar, SpinLock},
    task::{self},
    thread,
};
use spdk_log::register_component;

register_component!(bdev_echo);

struct EchoChannel {
    accel: Accelerator,
}

/// Implements the Echo block device.
#[derive(Default)]
struct Echo<'io> {
    reader: Condvar,
    writer: Condvar,
    src_buf: SpinLock<Option<&'io [IoSlice<'io>]>>,
}

impl Echo<'_> {
    async fn new_bdev(name: &CStr) -> spdk::Result<BDev<Owned>> {
        EchoModule::new_bdev_builder(name, 4096, 2).build().await
    }
}

unsafe impl Send for Echo<'_> {}
unsafe impl Sync for Echo<'_> {}

impl<'io> Echo<'io> {
    // The `reader `condition variable releases the lock during the await.
    async fn do_read(
        &self,
        channel: &IoChannelImpl<EchoChannel>,
        io: &mut IoRequest<()>,
    ) -> spdk::Result<()> {
        let offset_blocks = io.offset_blocks();
        let dst_buf = io.buffers_mut();

        debug!(
            bdev_echo,
            "Handling read from block {offset_blocks} into buffer of {} bytes",
            dst_buf[0].len()
        );

        if offset_blocks == 0 {
            // Some Virtual BDevs read the first block to inspect
            // partition or other metadata to determine whether
            // to claim the device. We simply return a block of
            // zeros to prevent this BDev from claiming the device.
            debug!(bdev_echo, "Completing read of block 0 with zeros");
            dst_buf[0].fill(0);

            return Ok(());
        }

        let src_buf = self
            .reader
            .wait_on_mutex(&self.src_buf, |src_buf| {
                if let Some(src_buf) = src_buf.take() {
                    return ControlFlow::Break(src_buf);
                }

                ControlFlow::Continue(())
            })
            .await;

        debug!(
            bdev_echo,
            "Completing read of block {offset_blocks} from write of {} bytes",
            src_buf[0].len()
        );

        channel
            .ctx()
            .accel
            .copy(&mut dst_buf[0], &src_buf[0])
            .await?;

        self.writer.notify_one();

        Ok(())
    }

    // The `writer `condition variable releases the lock during the await.
    async fn do_write(
        &self,
        _channel: &IoChannelImpl<EchoChannel>,
        io: &'io mut IoRequest<()>,
    ) -> spdk::Result<()> {
        debug!(
            bdev_echo,
            "Handling write from block {} into buffer of {} bytes",
            io.offset_blocks(),
            io.buffers()[0].len()
        );

        self.writer
            .wait_on_mutex(&self.src_buf, |src_buf| {
                if src_buf.is_some() {
                    return ControlFlow::Continue(());
                }

                *src_buf = Some(io.buffers());

                ControlFlow::Break(())
            })
            .await;

        self.reader.notify_one();

        self.writer
            .wait_on_mutex(&self.src_buf, |src_buf| {
                if src_buf.is_some() {
                    return ControlFlow::Continue(());
                }

                ControlFlow::Break(())
            })
            .await;

        debug!(
            bdev_echo,
            "Completed write from block {} into buffer of {} bytes",
            io.offset_blocks(),
            io.buffers()[0].len()
        );

        Ok(())
    }
}

impl BDevOps for Echo<'_> {
    type ChannelContext = EchoChannel;
    type IoContext = ();
    type IoError = Errno;

    async fn destruct(&mut self) -> spdk::Result<()> {
        Ok(())
    }

    fn io_type_supported(&self, io_type: IoType) -> bool {
        matches!(io_type, IoType::Read | IoType::Write)
    }

    fn new_io_channel(&mut self) -> spdk::Result<Self::ChannelContext> {
        Ok(Self::ChannelContext {
            accel: Accelerator::get()?,
        })
    }

    async fn handle_io<'io>(
        this: &'io BDevImpl<Self>,
        channel: &'io IoChannelImpl<Self::ChannelContext>,
        io: &'io mut IoRequest<Self::IoContext>,
    ) -> spdk::Result<()> {
        // SAFETY: We "extend" the lifetime parameter of the `Echo` structure to match the I/O
        // lifetime since this is its intended purpose.
        let this = unsafe { transmute::<&BDevImpl<Echo<'_>>, &BDevImpl<Echo<'io>>>(this) };

        match io.io_type() {
            IoType::Read => this.ctx().do_read(channel, io).await,
            IoType::Write => this.ctx().do_write(channel, io).await,
            _ => Err(ENOTSUP),
        }
    }
}

/// Implements the Echo block device module.
#[spdk::module]
#[derive(Debug, Default)]
struct EchoModule;

impl ModuleOps for EchoModule {
    type BDev<'io> = Echo<'io>;

    async fn init(&self) {
        task::yield_now().await;
        info!(bdev_echo, "Echo module initialized.");
    }

    async fn fini(&self) {
        task::yield_now().await;
        info!(bdev_echo, "Echo module finalized.");
    }
}

/// A program the creates an Echo device and writes to it from one reactor and
/// reads from it from another reactor.
#[spdk::main]
async fn main() {
    let reactors: Vec<_> = reactors().collect();

    if reactors.len() < 2 {
        panic!("ERROR: At least two cores must be specified.")
    }

    let echo = Echo::new_bdev(c"echo").await.unwrap();

    let write_task = thread::spawn(c"write", &reactors[0].core().into(), || async {
        let writer = echo.open(true).unwrap();
        let writer_ch = writer.io_channel().unwrap();
        let layout = writer.bdev().layout_for_blocks(1).unwrap();
        let mut buf = dma::Buffer::new_zeroed(layout).unwrap();

        for i in 0..10 {
            notice!("Writing \"Hello {}\"...", i);

            write!(Cursor::new(buf.as_slice_mut()), "Hello {}\0", i).unwrap();

            writer_ch.write_blocks_at(&writer, &buf, 1).await.unwrap();
        }

        notice!("Write complete.");
    })
    .unwrap();

    let read_task = thread::spawn(c"read", &reactors[1].core().into(), || async {
        let reader = echo.open(true).unwrap();
        let reader_ch = reader.io_channel().unwrap();
        let layout = reader.bdev().layout_for_blocks(1).unwrap();
        let mut buf = dma::Buffer::new_zeroed(layout).unwrap();

        for _ in 0..10 {
            reader_ch
                .read_blocks_at(&reader, &mut buf, 1)
                .await
                .unwrap();

            let mut read_data: Vec<u8> = Vec::new();

            let _ = Cursor::new(buf.as_slice())
                .read_until(b'\0', &mut read_data)
                .unwrap();

            notice!(
                "Read \"{}\"...",
                String::from_utf8(read_data).unwrap().trim_matches('\0')
            );
        }

        notice!("Read complete.");
    })
    .unwrap();

    join(write_task, read_task).await;

    echo.destroy().await.unwrap();
}
