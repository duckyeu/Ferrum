//! LZMS from the Compression API of Windows. Every block stands alone, so unpacking needs
//! room for one of them and not for the whole engine.
use crate::damaged;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Storage::Compression::*;

/// What one step of unpacking holds in memory, packed and unpacked.
pub const BLOCK: usize = 32 << 20;
/// Data that cannot be made smaller grows by a few bytes.
pub const MARGIN: usize = 1 << 16;

pub struct Packer(COMPRESSOR_HANDLE);

impl Packer {
    pub fn new() -> io::Result<Self> {
        let mut handle = null_mut();
        let block = BLOCK as u32;
        // SAFETY: The output and the option are live locals.
        unsafe {
            if CreateCompressor(COMPRESS_ALGORITHM_LZMS, null(), &mut handle) == 0 {
                return Err(io::Error::last_os_error());
            }
            let packer = Self(handle);
            if SetCompressorInformation(
                packer.0,
                COMPRESS_INFORMATION_CLASS_BLOCK_SIZE,
                (&raw const block).cast(),
                size_of_val(&block),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(packer)
        }
    }

    pub fn pack(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = vec![0; data.len() + MARGIN];
        let mut used = 0;
        // SAFETY: Both buffers are alive and passed with their lengths.
        let done = unsafe {
            Compress(
                self.0,
                data.as_ptr().cast(),
                data.len(),
                out.as_mut_ptr().cast(),
                out.len(),
                &mut used,
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        out.truncate(used);
        Ok(out)
    }
}

impl Drop for Packer {
    fn drop(&mut self) {
        // SAFETY: Created by `new` and closed once.
        unsafe { CloseCompressor(self.0) };
    }
}

pub struct Unpacker(DECOMPRESSOR_HANDLE);

impl Unpacker {
    pub fn new() -> io::Result<Self> {
        let mut handle = null_mut();
        // SAFETY: The output is a live local.
        if unsafe { CreateDecompressor(COMPRESS_ALGORITHM_LZMS, null(), &mut handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    /// Fills `out` completely or fails.
    pub fn unpack(&mut self, data: &[u8], out: &mut [u8]) -> io::Result<()> {
        let mut used = 0;
        // SAFETY: Both buffers are alive and passed with their lengths.
        let done = unsafe {
            Decompress(
                self.0,
                data.as_ptr().cast(),
                data.len(),
                out.as_mut_ptr().cast(),
                out.len(),
                &mut used,
            )
        };
        if done == 0 || used != out.len() {
            return Err(damaged("A block cannot be unpacked"));
        }
        Ok(())
    }
}

impl Drop for Unpacker {
    fn drop(&mut self) {
        // SAFETY: Created by `new` and closed once.
        unsafe { CloseDecompressor(self.0) };
    }
}
