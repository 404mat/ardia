use std::ffi::{CString, c_void};
use std::mem::{offset_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Value, json};

use super::{DesktopEngine, DesktopTransport};
use crate::abi::HOST_REPLIES;
use crate::capture_api::*;
use crate::engine_api::ARDIA_ENGINE_OK;
use crate::error::{EngineError, EngineResult};
use crate::reply::{Completion, CompletionStatus, Reply};
use crate::{
    BrowserEngine, CaptureArea, CaptureCapabilities, CaptureFrame, CapturedImage, EngineTabId,
};

fn frame_of(completion: &Completion) -> u64 {
    completion
        .json
        .as_ref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.get("frame").and_then(Value::as_u64))
        .unwrap_or(0)
}

fn release(completion: &Completion, release: Option<ReleaseFrameFn>) {
    let frame = frame_of(completion);
    if frame != 0
        && let Some(release) = release
    {
        unsafe { release(frame) };
    }
}

fn failed(frame: u64, reason: &str) -> Completion {
    Completion {
        status: CompletionStatus::Error,
        json: Some(json!({"frame": frame, "error": reason}).to_string()),
        bytes: None,
    }
}

unsafe fn borrowed_image(status: i32, image: *const ArdiaCaptureImage) -> Completion {
    if image.is_null() || !image.is_aligned() {
        return if status == ARDIA_CAPTURE_CANCELLED {
            Completion {
                status: CompletionStatus::Cancelled,
                ..Completion::default()
            }
        } else {
            failed(0, "the capture returned no image")
        };
    }
    let size = unsafe { image.cast::<u32>().read() } as usize;
    let frame = if size >= offset_of!(ArdiaCaptureImage, frame) + size_of::<u64>() {
        unsafe { std::ptr::addr_of!((*image).frame).read() }
    } else {
        0
    };
    if status != ARDIA_ENGINE_OK {
        let mut result = failed(frame, "the native capture failed");
        if status == ARDIA_CAPTURE_CANCELLED {
            result.status = CompletionStatus::Cancelled;
        }
        return result;
    }
    if size < size_of::<ArdiaCaptureImage>() {
        return failed(frame, "the capture image metadata is incomplete");
    }
    let image = unsafe { image.read() };
    let dimensions = image.width > 0
        && image.height > 0
        && image.width <= ARDIA_CAPTURE_MAX_DIMENSION
        && image.height <= ARDIA_CAPTURE_MAX_DIMENSION;
    let points = image.points_width.is_finite()
        && image.points_height.is_finite()
        && image.points_width > 0.0
        && image.points_height > 0.0
        && image.points_width <= f64::from(ARDIA_CAPTURE_MAX_DIMENSION) * 16.0
        && image.points_height <= f64::from(ARDIA_CAPTURE_MAX_DIMENSION) * 16.0;
    let Some(pixels) = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return failed(frame, "the capture dimensions overflow");
    };
    if !dimensions || !points || pixels > ARDIA_CAPTURE_MAX_PIXEL_BYTES || image.bytes.is_null() {
        return failed(frame, "the capture exceeds the image limits");
    }
    let Ok(length) = usize::try_from(image.byte_length) else {
        return failed(frame, "the capture byte count overflows");
    };
    let bgra = image.format == ARDIA_CAPTURE_BGRA;
    let valid = if bgra {
        frame != 0
            && image.stride as usize >= image.width as usize * 4
            && (image.stride as usize).checked_mul(image.height as usize) == Some(length)
            && length <= ARDIA_CAPTURE_MAX_PIXEL_BYTES
    } else {
        image.format == ARDIA_CAPTURE_PNG
            && frame == 0
            && image.stride == 0
            && (24..=ARDIA_CAPTURE_MAX_ENCODED_BYTES).contains(&length)
    };
    if !valid {
        return failed(frame, "the capture pixels do not fill the image");
    }
    let input = unsafe { std::slice::from_raw_parts(image.bytes, length) };
    let mut bytes = Vec::new();
    if bytes
        .try_reserve_exact(if bgra { pixels } else { length })
        .is_err()
    {
        return failed(frame, "there is no memory for the capture");
    }
    if bgra {
        for row in input.chunks_exact(image.stride as usize) {
            bytes.extend_from_slice(&row[..image.width as usize * 4]);
        }
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    } else {
        if !input.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
            || &input[12..16] != b"IHDR"
            || u32::from_be_bytes(input[16..20].try_into().unwrap()) != image.width
            || u32::from_be_bytes(input[20..24].try_into().unwrap()) != image.height
        {
            return failed(frame, "the capture PNG has different dimensions");
        }
        bytes.extend_from_slice(input);
    }
    Completion {
        status: CompletionStatus::Ok,
        json: Some(json!({"frame": frame, "format": image.format, "width": image.width, "height": image.height,
            "pointsWidth": image.points_width, "pointsHeight": image.points_height}).to_string()),
        bytes: Some(bytes),
    }
}

unsafe extern "C" fn captured(context: *mut c_void, status: i32, image: *const ArdiaCaptureImage) {
    let id = context as usize as u64;
    if catch_unwind(AssertUnwindSafe(|| {
        HOST_REPLIES.complete_with(id, || unsafe { borrowed_image(status, image) })
    }))
    .is_err()
    {
        log::warn!("a desktop capture completion panicked");
    }
}

fn submit<T: Send + 'static>(
    owner: u64,
    release_frame: Option<ReleaseFrameFn>,
    decode: impl FnOnce(Completion) -> EngineResult<T> + Send + 'static,
    invoke: impl FnOnce(crate::capture_api::CaptureReplyFn, *mut c_void) -> i32,
) -> Reply<T> {
    if HOST_REPLIES.count(owner, false) >= ARDIA_CAPTURE_MAX_JOBS {
        return Reply::err(EngineError::failed("too many pending capture operations"));
    }
    let (responder, reply) = Reply::channel();
    let id = HOST_REPLIES.register_owned(
        owner,
        Box::new(move |completion| {
            let wanted = responder.is_wanted();
            let frame = frame_of(&completion);
            let answer = decode(completion);
            if (!wanted || answer.is_err())
                && frame != 0
                && let Some(release) = release_frame
            {
                unsafe { release(frame) };
            }
            if wanted {
                responder.send(answer);
            }
        }),
        Some(Box::new(move |completion| {
            release(&completion, release_frame)
        })),
    );
    let status = invoke(captured, id as usize as *mut c_void);
    if status != ARDIA_ENGINE_OK {
        HOST_REPLIES.complete(id, failed(0, "the native capture refused the request"));
    }
    reply
}

fn png(mut completion: Completion) -> EngineResult<CapturedImage> {
    let bytes = completion.bytes.take().unwrap_or_default();
    let value = completion.into_json()?;
    if value.get("format").and_then(Value::as_u64) != Some(u64::from(ARDIA_CAPTURE_PNG)) {
        return Err(EngineError::BadReply("the capture returned no PNG".into()));
    }
    Ok(CapturedImage {
        width: value["width"].as_u64().unwrap_or(0) as u32,
        height: value["height"].as_u64().unwrap_or(0) as u32,
        png: bytes,
    })
}

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn capture_capabilities_now(&self) -> CaptureCapabilities {
        if self.on_owner().is_ok() && self.is_started() {
            CaptureCapabilities {
                overlay: self.shared.capture_overlay.load(super::Ordering::Acquire),
                ..self.shared.capture_capabilities
            }
        } else {
            CaptureCapabilities::default()
        }
    }

    pub(super) fn capture_frame_now(&self, tab: EngineTabId) -> Reply<Option<CaptureFrame>> {
        let prepared = self.on_owner().and_then(|_| {
            let api = self
                .transport
                .capture_api()
                .filter(ArdiaCaptureApi::viewport)
                .ok_or(EngineError::Unsupported("capture this viewport"))?;
            let key = CString::new(self.shared.state.lock().live_tab(tab)?.key.clone())
                .map_err(|_| EngineError::bad_argument("the tab key holds a NUL"))?;
            Ok((api, key))
        });
        let (api, key) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return Reply::err(error),
        };
        submit(
            self.transport.capture_owner(),
            api.release_frame,
            move |mut completion| {
                let frame = frame_of(&completion);
                let bad = completion.status != CompletionStatus::Ok
                    || completion
                        .json
                        .as_ref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .and_then(|value| value["format"].as_u64())
                        != Some(u64::from(ARDIA_CAPTURE_BGRA));
                let bytes = completion.bytes.take().unwrap_or_default();
                let value = completion.into_json()?;
                if bad {
                    return Err(EngineError::BadReply(
                        "the capture returned no preview".into(),
                    ));
                }
                Ok(Some(CaptureFrame {
                    frame,
                    width: value["width"].as_u64().unwrap_or(0) as u32,
                    height: value["height"].as_u64().unwrap_or(0) as u32,
                    points_width: value["pointsWidth"].as_f64().unwrap_or(0.0),
                    points_height: value["pointsHeight"].as_f64().unwrap_or(0.0),
                    bgra: bytes,
                }))
            },
            |reply, context| unsafe { api.take_frame.unwrap()(key.as_ptr(), reply, context) },
        )
    }

    pub(super) fn copy_capture_now(&self, frame: u64, area: CaptureArea) -> Reply<CapturedImage> {
        if self.on_owner().is_err() {
            return Reply::err(EngineError::WrongThread);
        }
        let Some(api) = self
            .transport
            .capture_api()
            .filter(ArdiaCaptureApi::viewport)
        else {
            return Reply::err(EngineError::Unsupported("copy a capture"));
        };
        if frame == 0
            || ![
                area.x,
                area.y,
                area.width,
                area.height,
                area.points_width,
                area.points_height,
            ]
            .into_iter()
            .all(f64::is_finite)
            || area.x < 0.0
            || area.y < 0.0
            || area.width <= 0.0
            || area.height <= 0.0
            || area.points_width <= 0.0
            || area.points_height <= 0.0
        {
            return Reply::err(EngineError::bad_argument(
                "the capture area is empty or invalid",
            ));
        }
        let rect = ArdiaCaptureRect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
            points_width: area.points_width,
            points_height: area.points_height,
        };
        submit(
            self.transport.capture_owner(),
            api.release_frame,
            png,
            |reply, context| unsafe { api.copy_area.unwrap()(frame, &rect, reply, context) },
        )
    }

    pub(super) fn release_capture_now(&self, frame: u64) {
        if self.on_owner().is_ok()
            && frame != 0
            && let Some(release) = self
                .transport
                .capture_api()
                .and_then(|api| api.release_frame)
        {
            unsafe { release(frame) };
        }
    }

    pub(super) fn begin_capture_copy_now(&self, tab: EngineTabId, job: u64) -> bool {
        if !self.capture_capabilities_now().full_page || job == 0 {
            return false;
        }
        let mut state = self.shared.state.lock();
        if state.live_tab(tab).is_err()
            || state.capture_jobs.len() >= ARDIA_CAPTURE_MAX_JOBS
            || state.capture_jobs.contains_key(&job)
        {
            return false;
        }
        state.capture_jobs.insert(job, (tab, false));
        true
    }

    pub(super) fn cancel_capture_copy_now(&self, job: u64) {
        if self.on_owner().is_err() {
            return;
        }
        let removed = self.shared.state.lock().capture_jobs.remove(&job).is_some();
        if removed
            && let Some(cancel) = self
                .transport
                .capture_api()
                .and_then(|api| api.cancel_full_page)
        {
            unsafe { cancel(job) };
        }
    }

    pub(super) fn cancel_all_capture_copies(&self) {
        let jobs: Vec<u64> = self
            .shared
            .state
            .lock()
            .capture_jobs
            .keys()
            .copied()
            .collect();
        for job in jobs {
            self.cancel_capture_copy_now(job);
        }
    }

    pub(super) fn capture_copy_is_live_now(&self, job: u64) -> bool {
        self.on_owner().is_ok() && self.capture_capabilities_now().full_page && {
            let state = self.shared.state.lock();
            state
                .capture_jobs
                .get(&job)
                .is_some_and(|(tab, _)| state.live_tab(*tab).is_ok())
        }
    }

    pub(super) fn copy_full_page_now(&self, tab: EngineTabId, job: u64) -> Reply<CapturedImage> {
        if !self.capture_copy_is_live_now(job) {
            return Reply::err(EngineError::Cancelled);
        }
        let Some(api) = self
            .transport
            .capture_api()
            .filter(ArdiaCaptureApi::full_page)
        else {
            return Reply::err(EngineError::Unsupported("copy the full page"));
        };
        let key = {
            let mut state = self.shared.state.lock();
            if state.capture_jobs.get(&job) != Some(&(tab, false)) {
                return Reply::err(EngineError::Cancelled);
            }
            match state.live_tab(tab).and_then(|tab| {
                CString::new(tab.key.clone())
                    .map_err(|_| EngineError::bad_argument("invalid tab key"))
            }) {
                Ok(key) => {
                    state.capture_jobs.insert(job, (tab, true));
                    key
                }
                Err(error) => return Reply::err(error),
            }
        };
        let shared = self.shared.clone();
        submit(
            self.transport.capture_owner(),
            api.release_frame,
            move |completion| {
                if shared.state.lock().capture_jobs.remove(&job).is_none() {
                    return Err(EngineError::Cancelled);
                }
                png(completion)
            },
            |reply, context| unsafe {
                api.copy_full_page.unwrap()(key.as_ptr(), job, reply, context)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static RELEASED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn released(frame: u64) {
        RELEASED.with(|released| released.borrow_mut().push(frame));
    }

    fn image(bytes: &[u8]) -> ArdiaCaptureImage {
        ArdiaCaptureImage {
            size: size_of::<ArdiaCaptureImage>() as u32,
            format: ARDIA_CAPTURE_BGRA,
            frame: 42,
            width: 1,
            height: 2,
            stride: 8,
            reserved: 0,
            points_width: 0.5,
            points_height: 1.0,
            bytes: bytes.as_ptr(),
            byte_length: bytes.len() as u64,
        }
    }

    #[test]
    fn borrowed_preview_pixels_are_packed_and_converted_before_returning() {
        let bytes = [1, 2, 3, 255, 99, 99, 99, 99, 4, 5, 6, 255, 88, 88, 88, 88];
        let completion = unsafe { borrowed_image(0, &image(&bytes)) };
        assert_eq!(completion.status, CompletionStatus::Ok);
        assert_eq!(completion.bytes.unwrap(), [3, 2, 1, 255, 6, 5, 4, 255]);
        for malformed in [
            ArdiaCaptureImage {
                stride: 3,
                ..image(&bytes)
            },
            ArdiaCaptureImage {
                width: u32::MAX,
                ..image(&bytes)
            },
            ArdiaCaptureImage {
                byte_length: u64::MAX,
                ..image(&bytes)
            },
            ArdiaCaptureImage {
                points_width: f64::NAN,
                ..image(&bytes)
            },
        ] {
            let completion = unsafe { borrowed_image(0, &malformed) };
            assert_eq!(completion.status, CompletionStatus::Error);
            assert!(completion.bytes.is_none());
            assert_eq!(frame_of(&completion), 42);
        }
    }

    #[test]
    fn a_dropped_request_releases_a_late_frame_and_duplicate_callbacks_are_ignored() {
        RELEASED.with(|released| released.borrow_mut().clear());
        let pending = Cell::new(None);
        let owner = super::super::NEXT_TRANSPORT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reply: Reply<()> = submit(
            owner,
            Some(released),
            |_| Ok(()),
            |callback, context| {
                pending.set(Some((callback, context)));
                0
            },
        );
        drop(reply);
        let (callback, context) = pending.take().unwrap();
        let bytes = [0; 16];
        unsafe {
            callback(context, 0, &image(&bytes));
        }
        RELEASED.with(|released| assert_eq!(*released.borrow(), [42]));
        unsafe {
            callback(context, 0, std::ptr::dangling());
        }
        RELEASED.with(|released| assert_eq!(*released.borrow(), [42]));
        assert_eq!(HOST_REPLIES.count(owner, false), 0);
    }
}
