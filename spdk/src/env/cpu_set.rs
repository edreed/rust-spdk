use std::{
    ffi::{CStr, CString},
    fmt::{self, Debug, Display, Formatter},
    mem::transmute,
    ops::{BitAndAssign, BitOrAssign, BitXorAssign, Not},
    ptr::NonNull,
    str::FromStr,
};

use serde::{Deserialize, Serialize, de::Visitor};
use spdk_sys::{
    spdk_cpuset, spdk_cpuset_alloc, spdk_cpuset_and, spdk_cpuset_copy, spdk_cpuset_count,
    spdk_cpuset_equal, spdk_cpuset_fmt, spdk_cpuset_free, spdk_cpuset_negate, spdk_cpuset_or,
    spdk_cpuset_parse, spdk_cpuset_set_cpu, spdk_cpuset_xor, spdk_cpuset_zero, spdk_env_get_cpuset,
};

use crate::errors::{EINVAL, Errno};

/// A bit mask of CPU cores.
#[repr(transparent)]
pub struct CpuSet(NonNull<spdk_cpuset>);

unsafe impl Send for CpuSet {}

impl CpuSet {
    /// Creates a new [`CpuSet`] with the bit for each dedicated CPU core of this application is set
    /// to `true`.
    pub fn new() -> Self {
        NonNull::new(unsafe { spdk_cpuset_alloc() })
            .map(|cpuset| unsafe {
                spdk_env_get_cpuset(cpuset.as_ptr());
                transmute(cpuset)
            })
            .expect("cpuset allocated")
    }

    /// Creates a new empty CPU set.
    pub fn empty() -> Self {
        NonNull::new(unsafe { spdk_cpuset_alloc() })
            .map(|cpuset| unsafe { transmute(cpuset) })
            .expect("cpuset allocated")
    }

    /// Creates a new CPU set with all CPUs enabled.
    pub fn any() -> Self {
        !Self::empty()
    }

    /// Returns a pointer to the underlying `spdk_cpuset` structure.
    pub(crate) fn as_ptr(&self) -> *const spdk_cpuset {
        self.0.as_ptr()
    }

    /// Returns a mutable pointer to the underlying `spdk_cpuset` structure.
    pub(crate) fn as_mut_ptr(&mut self) -> *mut spdk_cpuset {
        self.0.as_ptr()
    }

    /// Returns a C string representation of the CPU set.
    pub(crate) fn as_c_str(&self) -> &CStr {
        unsafe { CStr::from_ptr(spdk_cpuset_fmt(self.0.as_ptr())) }
    }

    /// Set or clear the CPU state in the set.
    pub fn set_cpu(&mut self, cpu: u32, enable: bool) {
        unsafe {
            spdk_cpuset_set_cpu(self.0.as_ptr(), cpu, enable);
        }
    }

    /// Clear all CPUs in the set.
    pub fn clear(&mut self) {
        unsafe {
            spdk_cpuset_zero(self.0.as_ptr());
        }
    }

    /// Returns the number of CPUs in the set.
    pub fn count(&self) -> u32 {
        unsafe { spdk_cpuset_count(self.0.as_ptr()) }
    }
}

impl Drop for CpuSet {
    fn drop(&mut self) {
        unsafe { spdk_cpuset_free(self.0.as_ptr()) };
    }
}

impl Default for CpuSet {
    /// Creates a new [`CpuSet`] with the bit for each dedicated CPU core of this application is set
    /// to `true`.
    fn default() -> Self {
        Self::new()
    }
}

impl Display for CpuSet {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let s = self.as_c_str();

        write!(f, "0x{}", s.to_string_lossy().as_ref())
    }
}

impl Debug for CpuSet {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CpuSet")
            .field(&format_args!("0x{}", self.as_c_str().to_string_lossy()))
            .finish()
    }
}

impl PartialEq for CpuSet {
    fn eq(&self, other: &Self) -> bool {
        unsafe { spdk_cpuset_equal(self.0.as_ptr(), other.0.as_ptr()) }
    }
}

impl Eq for CpuSet {}

impl Clone for CpuSet {
    fn clone(&self) -> Self {
        let clone = CpuSet::empty();

        unsafe {
            spdk_cpuset_copy(clone.0.as_ptr(), self.0.as_ptr());
        }

        clone
    }
}

impl BitAndAssign<&CpuSet> for CpuSet {
    fn bitand_assign(&mut self, rhs: &Self) {
        unsafe {
            spdk_cpuset_and(self.0.as_ptr(), rhs.0.as_ptr());
        }
    }
}

impl BitOrAssign<&CpuSet> for CpuSet {
    fn bitor_assign(&mut self, rhs: &Self) {
        unsafe {
            spdk_cpuset_or(self.0.as_ptr(), rhs.0.as_ptr());
        }
    }
}

impl BitXorAssign<&CpuSet> for CpuSet {
    fn bitxor_assign(&mut self, rhs: &Self) {
        unsafe {
            spdk_cpuset_xor(self.0.as_ptr(), rhs.0.as_ptr());
        }
    }
}

impl Not for CpuSet {
    type Output = Self;

    fn not(self) -> Self::Output {
        let neg = self.clone();

        unsafe {
            spdk_cpuset_negate(neg.0.as_ptr());
        }

        neg
    }
}

impl FromStr for CpuSet {
    type Err = Errno;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut cpu_set = CpuSet::empty();
        let mask = CString::new(s).map_err(|_| EINVAL)?;

        unsafe {
            if spdk_cpuset_parse(cpu_set.as_mut_ptr(), mask.as_ptr()) < 0 {
                return Err(EINVAL);
            }
        }

        Ok(cpu_set)
    }
}

impl Serialize for CpuSet {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_c_str().to_str().expect("valid UTF-8"))
    }
}

struct CpuSetVisitor;

impl<'de> Visitor<'de> for CpuSetVisitor {
    type Value = CpuSet;

    fn expecting(&self, formatter: &mut Formatter) -> fmt::Result {
        formatter.write_str("expecting a valid UUID string")
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        v.parse()
            .map_err(|e| E::custom(format!("unable to parse CPU mask string: {}", e)))
    }
}

impl<'de> Deserialize<'de> for CpuSet {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_str(CpuSetVisitor)
    }
}
