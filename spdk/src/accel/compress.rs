use std::{mem::transmute, range::RangeInclusive};

use spdk_sys::{
    spdk_accel_comp_algo::{self, *},
    spdk_accel_get_compress_level_range,
};
use static_assertions::const_assert_eq;

use crate::Result;

/// Compression algorithms supported by the SPDK Acceleration Framework.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum CompressionAlgorithm {
    /// The [`deflate`] compression algorithm.
    ///
    /// # Note
    ///
    /// This is the default compression algorithm. The software implementation requires that the
    /// SPDK build includes support for the Intel® [Intelligent Storage Acceleration Library
    /// (ISA-L)][ISA-L].
    ///
    /// Hardware acceleration support depends on the underlying hardware and SPDK configuration.
    /// Check with the documentation for your hardware accelerator for support details.
    ///
    /// [`deflate`]: https://www.rfc-editor.org/info/rfc1951/
    /// [ISA-L]: https://www.intel.com/content/www/us/en/developer/tools/isa-l/overview.html
    #[default]
    Deflate = 0,

    /// The [`lz4`] compression algorithm.
    ///
    /// # Note
    ///
    /// The software implementation requires that the SPDK build includes support for the LZ4
    /// library. The `lz4` headers and libraries must be available during the SPDK build for support
    /// to be included.
    ///
    /// Hardware acceleration support depends on the underlying hardware and SPDK configuration.
    /// Check with the documentation for your hardware accelerator for support details.
    ///
    /// [`lz4`]: https://lz4.org/
    Lz4,
}

const_assert_eq!(
    CompressionAlgorithm::Deflate as u32,
    SPDK_ACCEL_COMP_ALGO_DEFLATE as u32
);
const_assert_eq!(
    CompressionAlgorithm::Lz4 as u32,
    SPDK_ACCEL_COMP_ALGO_LZ4 as u32
);

impl CompressionAlgorithm {
    /// Returns the range of compression levels supported by this algorithm.
    pub fn levels(&self) -> Result<RangeInclusive<u32>> {
        let mut min_level = 0u32;
        let mut max_level = 0u32;

        unsafe {
            spdk_accel_get_compress_level_range((*self).into(), &mut min_level, &mut max_level)
        };

        Ok((min_level..=max_level).into())
    }
}

impl From<spdk_accel_comp_algo> for CompressionAlgorithm {
    fn from(algo: spdk_accel_comp_algo) -> Self {
        assert!(
            algo as u32 >= SPDK_ACCEL_COMP_ALGO_DEFLATE as u32
                && algo as u32 <= SPDK_ACCEL_COMP_ALGO_LZ4 as u32,
            "Unsupported compression algorithm: {algo:?}"
        );
        unsafe { transmute(algo as u8) }
    }
}

impl From<CompressionAlgorithm> for spdk_accel_comp_algo {
    fn from(algo: CompressionAlgorithm) -> Self {
        unsafe { transmute(algo as u32) }
    }
}
