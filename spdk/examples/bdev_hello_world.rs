use std::{
    ffi::CStr,
    io::{Cursor, Read, Write},
};

use spdk::{bdev::MallocBuilder, dma, log::notice, thread};

const BDEV_NAME: &CStr = c"Malloc0";
const NUM_BLOCKS: u64 = 32768;
const BLOCK_SIZE: u32 = 512;

const DATA: &str = "Hello, World!";

#[spdk::main]
async fn main() {
    // Create a new Malloc block device.
    let malloc = MallocBuilder::new()
        .with_name(BDEV_NAME)
        .with_num_blocks(NUM_BLOCKS)
        .with_block_size(BLOCK_SIZE)
        .build()
        .await
        .unwrap()
        .into_owned();
    let devname = malloc.name().to_string_lossy().to_string();

    thread::spawn_local(async {
        // Open the underlying block device in a separate asynchronous task to scope the lifetime of
        // the descriptor and I/O channel. These must be dropped before the Malloc block device can
        // be destroyed.
        let desc = malloc.open(true).unwrap();
        let io_chan = desc.io_channel().unwrap();
        let layout = desc.bdev().layout_for_blocks(1).unwrap();
        let mut buf = dma::Buffer::new_zeroed(layout).unwrap();

        notice!("Writing \"{}\" to {}...", DATA, devname);

        write!(Cursor::new(buf.as_slice_mut()), "{}", DATA).unwrap();

        io_chan.write_at(&desc, &buf, 0).await.unwrap();

        buf.zero_fill();

        io_chan.read_at(&desc, &mut buf, 0).await.unwrap();

        let mut read_data = String::new();

        Cursor::new(buf.as_slice())
            .take(DATA.len() as u64)
            .read_to_string(&mut read_data)
            .unwrap();

        assert_eq!(read_data.as_str(), DATA);

        notice!("Read \"{}\" from {}.", read_data, devname);
    })
    .await;

    // Destroy the Malloc block device.
    malloc.destroy().await.unwrap();
}
