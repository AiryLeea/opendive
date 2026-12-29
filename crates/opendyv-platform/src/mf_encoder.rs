//! A single synchronous, bounded frame handoff to a Windows hardware MFT.
//! An encoder that buffers pictures, rejects IDRs or emits a different
//! profile is retired before any incompatible picture reaches WebRTC.
use std::ffi::c_void;
use std::ptr::NonNull;

use openh264::formats::{YUVBuffer, YUVSource};

use crate::capture::inspect_annex_b_frame;

unsafe extern "C" {
    fn od_mf_open(w: u32, h: u32, fps: u32, bitrate: u32, handle: *mut *mut c_void) -> i32;
    fn od_mf_frame(handle: *mut c_void, src: *const u8, key: bool, dst: *mut u8, capacity: u32, size: *mut u32) -> i32;
    fn od_mf_close(handle: *mut c_void);
}

pub(crate) struct Hardware {
    handle: NonNull<c_void>,
    dimensions: (usize, usize),
    nv12: Vec<u8>,
    output: Vec<u8>,
}

impl Hardware {
    pub(crate) fn open(w: usize, h: usize, fps: u32, bitrate: u32) -> Result<Self, i32> {
        let mut raw = std::ptr::null_mut();
        // SAFETY: the native function writes one owned pointer on success.
        let status = unsafe { od_mf_open(w as u32, h as u32, fps, bitrate, &mut raw) };
        let handle = NonNull::new(raw).ok_or(status)?;
        Ok(Self { handle, dimensions: (w, h), nv12: vec![0; w * h * 3 / 2], output: vec![0; w * h * 2 + 65536] })
    }

    pub(crate) fn encode(&mut self, frame: &YUVBuffer, key: bool) -> Option<(Vec<u8>, bool)> {
        if frame.dimensions() != self.dimensions {
            return None;
        }
        let (y, uv) = self.nv12.split_at_mut(frame.y().len());
        y.copy_from_slice(frame.y());
        for ((pair, u), v) in uv.chunks_exact_mut(2).zip(frame.u()).zip(frame.v()) {
            pair.copy_from_slice(&[*u, *v]);
        }
        let mut len = 0;
        // SAFETY: the handle stays on the capture thread. Buffers have the dimensions
        // negotiated at creation and are used only for the duration of this call.
        let status = unsafe {
            od_mf_frame(
                self.handle.as_ptr(),
                self.nv12.as_ptr(),
                key,
                self.output.as_mut_ptr(),
                self.output.len() as u32,
                &mut len,
            )
        };
        if status < 0 {
            return None;
        }
        let bytes = self.output.get(..len as usize)?;
        let info = inspect_annex_b_frame(bytes);
        if !bytes.starts_with(&[0, 0, 1]) && !bytes.starts_with(&[0, 0, 0, 1]) {
            return None;
        }
        if (key && !info.has_idr)
            || (info.has_idr && !(info.has_sps && info.has_pps))
            || (info.has_sps && !info.sps.is_some_and(|s| s.is_compatible_with_42e01f()))
        {
            return None;
        }
        Some((bytes.to_vec(), info.has_idr))
    }
}

impl Drop for Hardware {
    fn drop(&mut self) {
        // SAFETY: the unique handle was created on this thread and is closed exactly once.
        unsafe { od_mf_close(self.handle.as_ptr()) }
    }
}
