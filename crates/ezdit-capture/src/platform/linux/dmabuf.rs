//! Read-only mapping of DMA-BUF screen frames.
#![allow(unsafe_code)]
use std::io;
use std::ptr;
pub(crate) struct DmaBufMap {
    ptr: *mut libc::c_void,
    len: usize,
}
impl DmaBufMap {
    pub(crate) fn map(fd: i32, len: usize) -> io::Result<Self> {
        if fd < 0 || len == 0 {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        // SAFETY: `fd` is the live DMA-BUF descriptor owned by the PipeWire buffer for the
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { ptr, len })
    }
    pub(crate) fn as_slice(&self) -> &[u8] {
        // SAFETY: `ptr` came from a successful `mmap` of `len` bytes that is still live, and the
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }
}
impl Drop for DmaBufMap {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly the region mapped in `map`, after the last read through
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_descriptors_without_panicking() {
        assert!(DmaBufMap::map(-1, 16).is_err());
        assert!(DmaBufMap::map(0, 0).is_err());
    }
}
