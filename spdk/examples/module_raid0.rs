#![allow(unused)]
use std::{
    collections::{HashMap, VecDeque},
    ffi::{CStr, CString},
    fmt::{self, Debug, Formatter},
    io::{IoSlice, IoSliceMut},
    marker::PhantomData,
    mem::transmute,
    ops::ControlFlow,
    rc::Rc,
    sync::{Arc, OnceLock, Weak},
};

use event_listener::{Event, listener};
use spdk::{
    bdev::{
        Any, BDev, BDevImpl, BDevOps, ClaimType::ReadManyWriteOne, Descriptor, EventHandler,
        EventType, IoChannel, IoChannelImpl, IoError, IoRequest, IoResult, IoType, ModuleInstance,
        ModuleOps, Owned, OwnedBy,
    },
    env::{CpuCore, CpuSet},
    errors::{EINVAL, ENOTSUP, Errno},
    log::{LogLevel, debug, info, log, register_component},
    runtime::{self, wait_for_shutdown},
    sync::{Condvar, SpinLock},
    thread::{
        self, App, AsRawThread, Thread, ThreadCell, Unowned, spawn_local_detached, with_current,
    },
};
use ternary_rs::if_else;

register_component!(raid0rs);

enum QueuedIo<'io> {
    Read {
        bufs: &'io mut [IoSliceMut<'io>],
        offset_blocks: u64,
        num_blocks: u64,
    },
    Write {
        bufs: &'io [IoSlice<'io>],
        offset_blocks: u64,
        num_blocks: u64,
    },
    Shutdown,
}

impl Debug for QueuedIo<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read {
                bufs,
                offset_blocks,
                num_blocks,
            } => f
                .debug_struct("Read")
                .field("bufs", &format_args!("[IoSliceMut<'_>; {}]", bufs.len()))
                .field("offset_blocks", offset_blocks)
                .field("num_blocks", num_blocks)
                .finish(),
            Self::Write {
                bufs,
                offset_blocks,
                num_blocks,
            } => f
                .debug_struct("Write")
                .field("bufs", &format_args!("[IoSlice<'_>; {}]", bufs.len()))
                .field("offset_blocks", offset_blocks)
                .field("num_blocks", num_blocks)
                .finish(),
            Self::Shutdown => write!(f, "Shutdown"),
        }
    }
}

#[derive(Default)]
struct QueuedIoResult {
    result: SpinLock<Option<IoResult<()>>>,
    condvar: Condvar,
}

impl QueuedIoResult {
    async fn get_result(&self) -> IoResult<()> {
        self.condvar
            .wait_on_mutex(&self.result, |result| {
                if let Some(res) = result.take() {
                    return ControlFlow::Break(res);
                }

                ControlFlow::Continue(())
            })
            .await
    }

    fn set_result(&self, res: IoResult<()>) {
        *self.result.lock() = Some(res);
        self.condvar.notify_one();
    }
}

struct QueuedIoElem<'io> {
    io: QueuedIo<'io>,
    result: Arc<QueuedIoResult>,
}

impl<'io> QueuedIoElem<'io> {
    fn new(io: QueuedIo<'io>) -> Self {
        Self {
            io,
            result: Default::default(),
        }
    }
}

struct Raid0RsWorkerInner<'io> {
    worker: Weak<Raid0RsWorker<'io>>,
    io_queue: VecDeque<QueuedIoElem<'io>>,
    io_available: Event,
}

impl<'io> Raid0RsWorkerInner<'io> {
    fn new(worker: Weak<Raid0RsWorker<'io>>) -> Self {
        Self {
            worker,
            io_queue: VecDeque::new(),
            io_available: Event::new(),
        }
    }

    fn enqueue_io(&mut self, io: QueuedIo<'io>) -> Arc<QueuedIoResult> {
        debug!(raid0rs, "Enqueuing I/O {:?}", io);

        let queued_io_elem = QueuedIoElem::new(io);
        let queued_io_result = queued_io_elem.result.clone();

        self.io_queue.push_back(queued_io_elem);

        self.io_available.notify(1);

        queued_io_result
    }

    fn shutdown(&mut self) -> Arc<QueuedIoResult> {
        self.enqueue_io(QueuedIo::Shutdown)
    }

    async fn process_io(&mut self) {
        let mut shutdown = None;

        if let Some(worker) = self.worker.upgrade() {
            shutdown = self.process_io_inner(&worker).await
        }

        if let Some(shutdown) = shutdown {
            shutdown.set_result(Ok(()));
        }
    }

    async fn process_io_inner(
        &mut self,
        worker: &Raid0RsWorker<'_>,
    ) -> Option<Arc<QueuedIoResult>> {
        let child_name = worker
            .child_desc
            .device()
            .name()
            .to_string_lossy()
            .to_string();
        info!(
            raid0rs,
            "Entering I/O processing for \"{}\" worker {} on core {}",
            child_name,
            worker.index(),
            CpuCore::current().id()
        );

        // FIXME: How do we avoid this cast here to convince the compiler that the descriptor
        // reference lives long enough?
        let child_desc = unsafe {
            transmute::<&Descriptor<'_, Raid0Rs<'_>>, &'io Descriptor<'_, Raid0Rs<'_>>>(
                &worker.child_desc,
            )
        };
        let child_ch = child_desc.io_channel().expect("channel allocated");
        let mut shutdown = None;

        'processing: loop {
            while let Some(queued_io) = self.io_queue.pop_front() {
                debug!(
                    raid0rs,
                    "Processing I/O {:?} for \"{}\" on worker {}",
                    queued_io.io,
                    child_name,
                    worker.index()
                );

                let res = match queued_io.io {
                    QueuedIo::Read {
                        bufs,
                        offset_blocks,
                        num_blocks,
                    } => {
                        child_ch
                            .read_vectored_blocks_at(
                                child_desc,
                                &mut *bufs,
                                offset_blocks,
                                num_blocks,
                            )
                            .await
                    }
                    QueuedIo::Write {
                        bufs,
                        offset_blocks,
                        num_blocks,
                    } => {
                        child_ch
                            .write_vectored_blocks_at(child_desc, bufs, offset_blocks, num_blocks)
                            .await
                    }
                    QueuedIo::Shutdown => {
                        shutdown = Some(queued_io.result);
                        break 'processing;
                    }
                    _ => {
                        unreachable!()
                    }
                };

                log!(
                    component: raid0rs,
                    if_else!(res.is_err(), LogLevel::Error, LogLevel::Debug),
                    "Completing I/O with result {:?} for \"{}\" on worker {}",
                    res, child_name, worker.index()
                );

                queued_io.result.set_result(res);
            }

            debug!(raid0rs, "Waiting for I/O on \"{}\"", child_name);
            listener!(&self.io_available => io_available);

            io_available.await;
        }

        while let Some(queued_io) = self.io_queue.pop_front() {
            queued_io.result.set_result(Err(IoError::Aborted));
        }

        info!(
            raid0rs,
            "Exiting I/O processing for \"{}\" on core {}",
            child_name,
            CpuCore::current().id()
        );
        shutdown
    }
}

type Raid0RsWorkerThread = Thread<thread::OwnedBy<'static, Raid0RsModule>>;

struct Raid0RsWorker<'child> {
    index: u32,
    child_desc: Descriptor<'child, Raid0Rs<'child>>,
    inner: ThreadCell<thread::OwnedBy<'static, Raid0RsModule>, Raid0RsWorkerInner<'child>>,
}

unsafe impl Send for Raid0RsWorker<'_> {}

impl<'child> Raid0RsWorker<'child> {
    async fn new(
        index: u32,
        thread: Raid0RsWorkerThread,
        child_desc: Descriptor<'child, Raid0Rs<'child>>,
    ) -> Arc<Self> {
        let this = Arc::new_cyclic(|worker| Self {
            index,
            child_desc,
            inner: ThreadCell::new(thread, Raid0RsWorkerInner::new(worker.clone())),
        });

        this.inner
            .with(move || {
                move |inner| unsafe {
                    thread::spawn_local_detached(async move { inner.process_io().await });
                }
            })
            .await;

        this
    }

    #[inline(always)]
    fn index(&self) -> u32 {
        self.index
    }

    async fn process_io<'io>(
        &self,
        io: &'io mut IoRequest<Raid0RsIo>,
        span_blocks: u64,
    ) -> IoResult<()>
    where
        'io: 'child,
    {
        let mut offset_blocks = io.offset_blocks();
        let num_blocks = io.num_blocks();

        debug!(
            raid0rs,
            "Processing {:?} I/O: offset_blocks={}, num_blocks={}",
            io.io_type(),
            offset_blocks,
            num_blocks
        );

        let stripe_blocks = io.device().optimal_io_boundary() as u64;
        let span_index = offset_blocks / span_blocks;
        let worker_index = self.index() as u64;

        debug_assert!((offset_blocks % span_blocks) >= (worker_index * stripe_blocks));

        offset_blocks = (offset_blocks % span_blocks) - (worker_index * stripe_blocks);

        debug_assert!(offset_blocks + num_blocks <= stripe_blocks);

        offset_blocks += (span_index * stripe_blocks);

        let queued_io = match io.io_type() {
            IoType::Read => QueuedIo::Read {
                bufs: io.buffers_mut(),
                offset_blocks,
                num_blocks,
            },
            IoType::Write => QueuedIo::Write {
                bufs: io.buffers(),
                offset_blocks,
                num_blocks,
            },
            _ => {
                unreachable!()
            }
        };

        let result = self
            .inner
            .with(move || move |inner| inner.enqueue_io(queued_io))
            .await;

        result.get_result().await
    }

    async fn shutdown(&self) {
        let shutdown = self.inner.with(|| |inner| inner.shutdown()).await;

        shutdown.get_result().await.expect("worker shutdown");
    }
}

impl EventHandler for Raid0RsWorker<'_> {
    fn handle_event(&self, event: EventType, device: &BDev<OwnedBy<'_, Self>>) {
        todo!()
    }
}

#[derive(Default)]
struct Raid0RsIo {}

#[derive(Default)]
struct Raid0Rs<'child> {
    span_blocks: u64,
    workers: Vec<Arc<Raid0RsWorker<'child>>>,
}

impl<'child> Raid0Rs<'child> {
    async fn create_bdev(
        name: &CStr,
        stripe_size: u32,
        cpu_mask: CpuSet,
        children: Vec<&str>,
    ) -> spdk::Result<BDev<Owned>> {
        debug_assert!(
            thread::is_application(),
            "Raid0Rs must be created on the application thread"
        );

        let mut block_size = 0;
        let mut num_blocks = 0;

        // We need at least 3 children
        if children.len() < 3 {
            return Err(EINVAL);
        }

        // Open the children and derive the RAID-5 block size and count.
        let mut child_bdevs = Vec::with_capacity(children.len());

        for child in children {
            let child = CString::new(child).or(Err(EINVAL))?;
            let child_bdev = BDev::from_name(child.as_c_str())?;

            if block_size == 0 {
                debug_assert!(num_blocks == 0);
                block_size = child_bdev.logical_block_size();
                num_blocks = child_bdev.logical_block_count();
            } else if block_size != child_bdev.logical_block_size()
                || num_blocks != child_bdev.logical_block_count()
            {
                return Err(EINVAL);
            }

            child_bdevs.push(child_bdev);
        }

        // The stripe size must be a multiple of the block size.
        if !stripe_size.is_multiple_of(block_size) {
            return Err(EINVAL);
        }

        // The stripe size muust be equal to or larger than the block size.
        let stripe_blocks = stripe_size / block_size;

        if stripe_blocks == 0 {
            return Err(EINVAL);
        }

        num_blocks *= child_bdevs.len() as u64;

        let span_blocks = stripe_blocks as u64 * child_bdevs.len() as u64;

        Raid0RsModule::new_bdev_builder(name, block_size, num_blocks)
            .with_optimal_io_boundary(stripe_blocks)
            .with_split_on_optimal_io_boundary(true)
            .build_with_context_in_place(async move |mut ctx| {
                let this = ctx.write(Self {
                    span_blocks,
                    workers: Vec::with_capacity(child_bdevs.len()),
                });

                for (child_index, child_bdev) in child_bdevs.into_iter().enumerate() {
                    let thread = Raid0RsModule::instance()
                        .ctx()
                        .get_worker(cpu_mask.clone())
                        .await;

                    let child_desc = child_bdev.claim(
                        ReadManyWriteOne(c"Raid0Rs"),
                        Raid0RsModule::instance(),
                        &this,
                    )?;

                    this.workers
                        .push(Raid0RsWorker::new(child_index as u32, thread, child_desc).await);
                }

                Ok(())
            })
            .await
    }

    #[inline(always)]
    fn span_blocks(&self) -> u64 {
        self.span_blocks
    }

    fn get_worker_idx(&self, offset_blocks: u64, stripe_blocks: u32) -> usize {
        (offset_blocks / stripe_blocks as u64) as usize % self.workers.len()
    }

    fn get_worker_for_offset(
        &self,
        offset_blocks: u64,
        stripe_blocks: u32,
    ) -> &'child Raid0RsWorker<'_> {
        let worker_idx = self.get_worker_idx(offset_blocks, stripe_blocks);

        &self.workers[worker_idx]
    }
}

unsafe impl Send for Raid0Rs<'_> {}
unsafe impl Sync for Raid0Rs<'_> {}

impl<'child> AsRef<Raid0Rs<'child>> for Raid0Rs<'child> {
    fn as_ref(&self) -> &Self {
        self
    }
}

impl<'child> BDevOps for Raid0Rs<'child> {
    type ChannelContext = ();

    type IoContext = Raid0RsIo;

    type IoError = IoError;

    async fn destruct(&mut self) -> spdk::Result<()> {
        while let Some(worker) = self.workers.pop() {
            worker.shutdown().await;
        }

        Ok(())
    }

    fn io_type_supported(&self, io_type: spdk::bdev::IoType) -> bool {
        matches!(io_type, IoType::Read | IoType::Write)
    }

    fn new_io_channel(&mut self) -> spdk::Result<Self::ChannelContext> {
        Ok(())
    }

    async fn handle_io<'io>(
        this: &'io BDevImpl<Self>,
        _channel: &'io IoChannelImpl<Self::ChannelContext>,
        io: &'io mut IoRequest<Self::IoContext>,
    ) -> IoResult<()> {
        // SAFETY: We "extend" the inferred child BDev lifetime parameter of the `Raid0Rs` structure
        // to match the I/O lifetime since child BDev will live for the processing duration of this
        // I/O request.
        let this = unsafe { transmute::<&BDevImpl<Raid0Rs<'_>>, &BDevImpl<Raid0Rs<'io>>>(this) };

        let bdev = this.as_bdev();
        let worker = this
            .ctx()
            .get_worker_for_offset(io.offset_blocks(), bdev.optimal_io_boundary());

        worker.process_io(io, this.ctx().span_blocks()).await
    }
}

impl EventHandler for Raid0Rs<'_> {
    fn handle_event(&self, event: EventType, device: &BDev<OwnedBy<'_, Self>>) {
        // TODO: Add event handling
    }
}

#[derive(Debug, Default)]
struct Raid0RsModuleInner {
    workers: Vec<Thread<thread::Owned>>,
    next_worker: usize,
    bdevs: HashMap<CString, BDev<Owned>>,
}

impl Raid0RsModuleInner {
    fn init(&mut self) {
        runtime::reactors().for_each(|r| {
            let core = r.core();
            let worker_name = CString::new(format!("Raid0Rs Disk Worker {}", core.id()))
                .expect("worker name created");
            let worker = Thread::new(worker_name.as_c_str(), &core.into()).expect("worker created");

            self.workers.push(worker);
        });
    }

    fn fini(&mut self) {
        self.workers.clear();
    }
}

#[derive(Debug, Default)]
#[spdk::module(product_name = "Raid0Rs Disk")]
struct Raid0RsModule {
    inner: ThreadCell<App, Raid0RsModuleInner>,
}

impl Raid0RsModule {
    async fn create_bdev(
        &self,
        name: &str,
        stripe_size: u32,
        cpu_mask: Option<CpuSet>,
        children: Vec<&'_ str>,
    ) -> spdk::Result<()> {
        let cpu_mask = cpu_mask.unwrap_or_default();

        info!(
            raid0rs,
            "Creating Raid0Rs BDev with name {:?}, stripe_size {}, cpu_mask {} and children {:?}",
            name,
            stripe_size,
            cpu_mask,
            children
        );
        debug_assert!(
            thread::is_application(),
            "create_bdev must be called on the application thread"
        );

        let name = CString::new(name).or(Err(EINVAL))?;
        let raid0rs =
            Raid0Rs::create_bdev(name.as_c_str(), stripe_size, cpu_mask, children).await?;
        let inner_fn = move |inner: &mut Raid0RsModuleInner| {
            inner.bdevs.insert(name, raid0rs);
        };

        unsafe { self.inner.with_unchecked(inner_fn) };

        Ok(())
    }

    async fn destroy_bdev(&self, name: &str) -> spdk::Result<()> {
        debug_assert!(
            thread::is_application(),
            "create_bdev must be called on the application thread"
        );

        let name = CString::new(name).or(Err(EINVAL))?;
        let inner_fn = move |inner: &mut Raid0RsModuleInner| inner.bdevs.remove(&name);

        if let Some(raid0rs) = unsafe { self.inner.with_unchecked(inner_fn) } {
            return raid0rs.destroy().await;
        }

        Ok(())
    }

    async fn get_worker(&'static self, cpu_mask: CpuSet) -> Thread<thread::OwnedBy<'static, Self>> {
        self.inner
            .with(move || {
                move |inner| {
                    loop {
                        let worker = inner.next_worker;

                        inner.next_worker += 1;
                        if inner.next_worker >= inner.workers.len() {
                            inner.next_worker = 0;
                        }

                        let worker_thread = &inner.workers[worker];
                        let mut allowed_cpus = worker_thread.cpuset();

                        allowed_cpus &= &cpu_mask;

                        if allowed_cpus.count() > 0 {
                            return unsafe { Thread::with_owner(self, &inner.workers[worker]) };
                        }
                    }
                }
            })
            .await
    }
}

impl ModuleOps for Raid0RsModule {
    type BDev<'bdev> = Raid0Rs<'bdev>;

    async fn init(&self) {
        debug_assert!(
            thread::is_application(),
            "init must be called on the application thread"
        );

        unsafe { self.inner.with_unchecked(Raid0RsModuleInner::init) };
    }

    async fn fini(&self) {
        debug_assert!(
            thread::is_application(),
            "fini must be called on the application thread"
        );

        unsafe { self.inner.with_unchecked(Raid0RsModuleInner::fini) };
    }
}

#[spdk::jsonrpc]
#[allow(clippy::needless_lifetimes)]
async fn create_raid0rs_bdev<'call>(
    name: &str,
    stripe_size: u32,
    cpu_mask: Option<CpuSet>,
    children: Vec<&'call str>,
) -> spdk::Result<()> {
    Raid0RsModule::instance()
        .ctx()
        .create_bdev(name, stripe_size, cpu_mask, children)
        .await
}

#[spdk::jsonrpc]
async fn destroy_raid0rs_bdev(name: &str) -> spdk::Result<()> {
    Raid0RsModule::instance().ctx().destroy_bdev(name).await
}

#[spdk::main]
async fn main() {
    runtime::wait_for_shutdown().await;
}
