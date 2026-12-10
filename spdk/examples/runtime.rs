use std::io::{self, Write};

use spdk::{runtime, task};

fn main() {
    let rt = runtime::Builder::from_cmdline()
        .unwrap()
        .with_name(c"runtime")
        .build();

    rt.block_on(async {
        print!("Hello, ");
        io::stdout().flush().unwrap();

        task::yield_now().await;

        println!("World!");
    });
}
