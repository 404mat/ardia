use std::ffi::{c_char, c_void};
use std::mem::{offset_of, size_of};

pub const ARDIA_CAPTURE_BGRA: u32 = 1;
pub const ARDIA_CAPTURE_PNG: u32 = 2;
pub const ARDIA_CAPTURE_CANCELLED: i32 = 5;
pub const ARDIA_CAPTURE_FAILED: i32 = 6;
pub const ARDIA_CAPTURE_MAX_DIMENSION: u32 = 16384;
pub const ARDIA_CAPTURE_MAX_PIXEL_BYTES: usize = 134217728;
pub const ARDIA_CAPTURE_MAX_ENCODED_BYTES: usize = 67108864;
pub const ARDIA_CAPTURE_MAX_JOBS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ArdiaCaptureRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub points_width: f64,
    pub points_height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ArdiaCaptureImage {
    pub size: u32,
    pub format: u32,
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub reserved: u32,
    pub points_width: f64,
    pub points_height: f64,
    pub bytes: *const u8,
    pub byte_length: u64,
}

pub type CaptureReplyFn = unsafe extern "C" fn(*mut c_void, i32, *const ArdiaCaptureImage);
pub type TakeFrameFn = unsafe extern "C" fn(*const c_char, CaptureReplyFn, *mut c_void) -> i32;
pub type CopyAreaFn =
    unsafe extern "C" fn(u64, *const ArdiaCaptureRect, CaptureReplyFn, *mut c_void) -> i32;
pub type ReleaseFrameFn = unsafe extern "C" fn(u64);
pub type CopyFullPageFn =
    unsafe extern "C" fn(*const c_char, u64, CaptureReplyFn, *mut c_void) -> i32;
pub type CancelFullPageFn = unsafe extern "C" fn(u64);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ArdiaCaptureApi {
    pub size: u32,
    pub reserved: u32,
    pub take_frame: Option<TakeFrameFn>,
    pub copy_area: Option<CopyAreaFn>,
    pub release_frame: Option<ReleaseFrameFn>,
    pub copy_full_page: Option<CopyFullPageFn>,
    pub cancel_full_page: Option<CancelFullPageFn>,
}

impl ArdiaCaptureApi {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn read(api: *const Self) -> Option<Self> {
        if api.is_null() || !api.is_aligned() {
            return None;
        }
        let size = unsafe { api.cast::<u32>().read() } as usize;
        if size < offset_of!(Self, take_frame) {
            return None;
        }
        let fields = [
            (offset_of!(Self, size), size_of::<u32>()),
            (offset_of!(Self, reserved), size_of::<u32>()),
            (
                offset_of!(Self, take_frame),
                size_of::<Option<TakeFrameFn>>(),
            ),
            (offset_of!(Self, copy_area), size_of::<Option<CopyAreaFn>>()),
            (
                offset_of!(Self, release_frame),
                size_of::<Option<ReleaseFrameFn>>(),
            ),
            (
                offset_of!(Self, copy_full_page),
                size_of::<Option<CopyFullPageFn>>(),
            ),
            (
                offset_of!(Self, cancel_full_page),
                size_of::<Option<CancelFullPageFn>>(),
            ),
        ];
        let mut result = Self::default();
        let target = (&mut result as *mut Self).cast::<u8>();
        for (offset, length) in fields {
            if offset + length <= size.min(size_of::<Self>()) {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        api.cast::<u8>().add(offset),
                        target.add(offset),
                        length,
                    )
                };
            }
        }
        Some(result)
    }

    pub fn viewport(&self) -> bool {
        self.take_frame.is_some() && self.copy_area.is_some() && self.release_frame.is_some()
    }

    pub fn full_page(&self) -> bool {
        self.copy_full_page.is_some() && self.cancel_full_page.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_physically_short_capture_table_exposes_only_complete_entries() {
        #[repr(C)]
        struct Short {
            size: u32,
            reserved: u32,
            take_frame: Option<TakeFrameFn>,
        }
        unsafe extern "C" fn take(_: *const c_char, _: CaptureReplyFn, _: *mut c_void) -> i32 {
            0
        }
        let short = Short {
            size: size_of::<Short>() as u32,
            reserved: 0,
            take_frame: Some(take),
        };
        let read = unsafe { ArdiaCaptureApi::read((&short as *const Short).cast()) }.unwrap();
        assert!(read.take_frame.is_some());
        assert!(read.copy_area.is_none());
        assert!(!read.viewport());
        assert!(!read.full_page());
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn capture_layout_is_pinned() {
        assert_eq!(size_of::<ArdiaCaptureApi>(), 48);
        assert_eq!(size_of::<ArdiaCaptureRect>(), 48);
        assert_eq!(size_of::<ArdiaCaptureImage>(), 64);
        assert_eq!(offset_of!(ArdiaCaptureImage, bytes), 48);
        assert_eq!(offset_of!(ArdiaCaptureImage, byte_length), 56);
    }
}
