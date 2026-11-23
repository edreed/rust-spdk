use std::ffi::CStr;

use spdk::{bdev::MallocBuilder, runtime, ublk};

const BDEV_NAME: &CStr = c"Malloc0";
const NUM_BLOCKS: u64 = 32768;
const BLOCK_SIZE: u32 = 512;

const NUM_QUEUES: u32 = 1;
const QUEUE_DEPTH: u32 = 32;

#[spdk::main]
async fn main() {
    let mut target = ublk::Target::start(None, false).unwrap();

    let malloc = MallocBuilder::new()
        .with_name(BDEV_NAME)
        .with_num_blocks(NUM_BLOCKS)
        .with_block_size(BLOCK_SIZE)
        .build()
        .await
        .unwrap();

    target
        .attach_disk(malloc.name(), 0, NUM_QUEUES, QUEUE_DEPTH)
        .await
        .unwrap();

    runtime::wait_for_shutdown().await;

    target.detach_disk(0).await.unwrap();
    malloc.destroy().await.unwrap();
    target.stop().await.unwrap();
}
