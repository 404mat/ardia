use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{BrowserEngine, EngineTabId};
use ardia_state::{BrowserState, TabId};
use ardia_ui::host_data::HostTopics;
use base64::Engine as _;
use gpui::RenderImage;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

pub const KEEP: usize = 40;
pub const PICTURE_SCALE: f64 = 0.25;
pub const PICTURE_QUALITY: u8 = 70;
pub const PICTURE_MAX_WIDTH: u32 = 480;
const CAPTURE_DEADLINE: Duration = Duration::from_secs(2);

enum StoredPicture {
    Encoded(Vec<u8>),
    Decoded(Arc<RenderImage>),
}

#[derive(Default)]
pub struct TabPictures {
    pictures: HashMap<TabId, (u64, StoredPicture)>,
    taken: u64,
    asked: HashMap<TabId, u64>,
    asks: u64,
}

impl TabPictures {
    pub fn ask(&mut self, tab: &TabId) -> u64 {
        self.asks += 1;
        self.asked.insert(tab.clone(), self.asks);
        self.asks
    }

    pub fn is_latest_ask(&self, tab: &TabId, ask: u64) -> bool {
        self.asked.get(tab) == Some(&ask)
    }

    pub fn get(&self, tab: &TabId) -> Option<Arc<RenderImage>> {
        match self.pictures.get(tab)? {
            (_, StoredPicture::Decoded(picture)) => Some(Arc::clone(picture)),
            (_, StoredPicture::Encoded(bytes)) => picture_from_bytes(bytes),
        }
    }

    pub fn get_or_decode(&mut self, tab: &TabId) -> Option<Arc<RenderImage>> {
        let entry = self.pictures.get_mut(tab)?;
        match &entry.1 {
            StoredPicture::Decoded(picture) => Some(Arc::clone(picture)),
            StoredPicture::Encoded(bytes) => {
                let decoded = picture_from_bytes(bytes)?;
                entry.1 = StoredPicture::Decoded(Arc::clone(&decoded));
                Some(decoded)
            }
        }
    }

    fn insert_stored(&mut self, tab: TabId, stored: StoredPicture) {
        self.taken += 1;
        self.pictures.insert(tab, (self.taken, stored));
        while self.pictures.len() > KEEP {
            let oldest = self
                .pictures
                .iter()
                .min_by_key(|(_, (taken, _))| *taken)
                .map(|(tab, _)| tab.clone());
            match oldest {
                Some(tab) => self.pictures.remove(&tab),
                None => break,
            };
        }
    }

    pub fn keep(&mut self, tab: TabId, picture: Arc<RenderImage>) {
        self.insert_stored(tab, StoredPicture::Decoded(picture));
    }

    pub fn keep_bytes(&mut self, tab: TabId, bytes: Vec<u8>) {
        self.insert_stored(tab, StoredPicture::Encoded(bytes));
    }

    pub fn retain_open(&mut self, open: &impl Fn(&TabId) -> bool) -> bool {
        let before = self.pictures.len();
        self.pictures.retain(|tab, _| open(tab));
        self.asked.retain(|tab, _| open(tab));
        self.pictures.len() != before
    }

    pub fn forget_closed(&mut self, state: &BrowserState) -> bool {
        self.retain_open(&|tab| state.tab(tab.as_str()).is_some())
    }

    pub fn len(&self) -> usize {
        self.pictures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }
}

pub fn may_picture(state: &BrowserState, tab: &TabId) -> bool {
    let Some(tab) = state.tab(tab.as_str()) else {
        return false;
    };
    if tab.profile_id.is_incognito() || tab.url.is_empty() {
        return false;
    }
    state
        .window(tab.window_id.as_str())
        .is_some_and(|window| window.kind != ardia_state::windows::WindowKind::Incognito)
}

pub fn capture_params() -> Value {
    json!({
        "format": "jpeg",
        "quality": PICTURE_QUALITY,
        "optimizeForSpeed": true,
    })
}

pub fn shrunk(image: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = (image.width(), image.height());
    let scale = PICTURE_SCALE.min(f64::from(PICTURE_MAX_WIDTH) / f64::from(width.max(1)));
    let to = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    if to(width) >= width {
        return image;
    }
    image::imageops::resize(
        &image,
        to(width),
        to(height),
        image::imageops::FilterType::Triangle,
    )
}

pub fn picture_bytes(reply: &Value) -> Option<Vec<u8>> {
    let data = reply.get("data")?.as_str()?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()
        .filter(|bytes| !bytes.is_empty())
}

#[cfg(target_os = "macos")]
fn decode_thumbnail_bgra(bytes: &[u8]) -> Option<image::RgbaImage> {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        w: f64,
        h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Size,
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: *const c_void;
        static kCGImageSourceCreateThumbnailWithTransform: *const c_void;
        static kCGImageSourceThumbnailMaxPixelSize: *const c_void;
        static kCGImagePropertyPixelWidth: *const c_void;
        static kCGImagePropertyPixelHeight: *const c_void;
        fn CGImageSourceCreateWithData(data: *const c_void, options: *const c_void) -> *mut c_void;
        fn CGImageSourceCopyPropertiesAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *mut c_void;
        fn CGImageSourceCreateThumbnailAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *mut c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDataCreateWithBytesNoCopy(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            bytes_deallocator: *const c_void,
        ) -> *mut c_void;
        static kCFAllocatorNull: *const c_void;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *mut c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFNumberCreate(
            allocator: *const c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> *mut c_void;
        fn CFNumberGetValue(number: *const c_void, the_type: isize, value_ptr: *mut c_void)
        -> bool;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    #[allow(clashing_extern_declarations)]
    unsafe extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGImageGetWidth(image: *mut c_void) -> usize;
        fn CGImageGetHeight(image: *mut c_void) -> usize;
        fn CGImageRelease(image: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextDrawImage(ctx: *mut c_void, rect: Rect, image: *mut c_void);
        fn CGContextRelease(ctx: *mut c_void);
    }

    const K_CF_NUMBER_SINT32: isize = 3;
    const K_CF_NUMBER_FLOAT64: isize = 6;
    const BGRA8_PREMULTIPLIED: u32 = 2 | (2 << 12);

    unsafe {
        let cf_data = CFDataCreateWithBytesNoCopy(
            ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            kCFAllocatorNull,
        );
        if cf_data.is_null() {
            return None;
        }
        let source = CGImageSourceCreateWithData(cf_data, ptr::null());
        CFRelease(cf_data);
        if source.is_null() {
            return None;
        }
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null());
        let mut src_w = 0.0f64;
        let mut src_h = 0.0f64;
        if !props.is_null() {
            let w_val = CFDictionaryGetValue(props, kCGImagePropertyPixelWidth);
            let h_val = CFDictionaryGetValue(props, kCGImagePropertyPixelHeight);
            if !w_val.is_null() {
                CFNumberGetValue(w_val, K_CF_NUMBER_FLOAT64, (&raw mut src_w).cast());
            }
            if !h_val.is_null() {
                CFNumberGetValue(h_val, K_CF_NUMBER_FLOAT64, (&raw mut src_h).cast());
            }
            CFRelease(props);
        }
        if src_w <= 0.0 || src_h <= 0.0 {
            CFRelease(source);
            return None;
        }
        let scale = PICTURE_SCALE.min(f64::from(PICTURE_MAX_WIDTH) / src_w.max(1.0));
        let target_w = ((src_w * scale).round() as u32).max(1);
        let target_h = ((src_h * scale).round() as u32).max(1);
        let max_side = target_w.max(target_h) as i32;
        let max_num = CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32,
            (&raw const max_side).cast(),
        );
        if max_num.is_null() {
            CFRelease(source);
            return None;
        }
        let keys = [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceThumbnailMaxPixelSize,
        ];
        let vals = [kCFBooleanTrue, kCFBooleanTrue, max_num.cast()];
        let opts = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            3,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(max_num);
        if opts.is_null() {
            CFRelease(source);
            return None;
        }
        let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, opts);
        CFRelease(opts);
        CFRelease(source);
        if thumb.is_null() {
            return None;
        }
        let w = CGImageGetWidth(thumb) as u32;
        let h = CGImageGetHeight(thumb) as u32;
        if w == 0 || h == 0 {
            CGImageRelease(thumb);
            return None;
        }
        let mut pixels = vec![0u8; (w as usize).checked_mul(h as usize)?.checked_mul(4)?];
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            CGImageRelease(thumb);
            return None;
        }
        let ctx = CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            w as usize,
            h as usize,
            8,
            (w as usize) * 4,
            space,
            BGRA8_PREMULTIPLIED,
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            CGImageRelease(thumb);
            return None;
        }
        CGContextDrawImage(
            ctx,
            Rect {
                origin: Point { x: 0.0, y: 0.0 },
                size: Size {
                    w: f64::from(w),
                    h: f64::from(h),
                },
            },
            thumb,
        );
        CGContextRelease(ctx);
        CGImageRelease(thumb);
        image::RgbaImage::from_raw(w, h, pixels)
    }
}

pub fn picture_from_bytes(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    #[cfg(target_os = "macos")]
    if let Some(bgra) = decode_thumbnail_bgra(bytes) {
        return Some(Arc::new(RenderImage::new([image::Frame::new(bgra)])));
    }
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    let image = shrunk(image);
    Some(Arc::new(RenderImage::new([image::Frame::new(
        ardia_ui::content::drag_card::bgra_from_rgba(image),
    )])))
}

pub fn picture_from_reply(reply: &Value) -> Option<Arc<RenderImage>> {
    picture_from_bytes(&picture_bytes(reply)?)
}

async fn capture(engine: Arc<dyn BrowserEngine>, tab: EngineTabId) -> Option<Vec<u8>> {
    let reply = engine
        .devtools_call(
            tab,
            "Page.captureScreenshot",
            Some(capture_params()),
            CAPTURE_DEADLINE,
        )
        .await;
    match reply {
        Ok(answer) => picture_bytes(&answer),
        Err(problem) => {
            log::debug!("the tab's switcher picture wasn't taken: {problem}");
            None
        }
    }
}

impl AppCoordinator {
    pub(crate) fn remember_picture(&self, tab: &TabId) {
        let state = self.store.snapshot();
        if !may_picture(&state, tab) {
            return;
        }
        let Some((engine, engine_tab)) = self.engine().zip(self.engine_tab(tab)) else {
            return;
        };
        let ask = self.bridge.lock().tab_pictures.ask(tab);
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let Some(bytes) = capture(engine, engine_tab).await else {
                return;
            };
            if let Some(me) = me.upgrade() {
                me.switcher_picture_bytes_taken(tab, ask, bytes);
            }
        });
    }

    fn switcher_picture_bytes_taken(&self, tab: TabId, ask: u64, bytes: Vec<u8>) {
        let state = self.store.snapshot();
        {
            let mut bridge = self.bridge.lock();
            bridge.tab_pictures.forget_closed(&state);
            if !may_picture(&state, &tab) || !bridge.tab_pictures.is_latest_ask(&tab, ask) {
                return;
            }
            bridge.tab_pictures.keep_bytes(tab, bytes);
        }
        self.signal.emit(HostTopics::PICTURES);
    }

    pub(crate) fn picture_of(&self, tab: &TabId) -> Option<Arc<RenderImage>> {
        self.bridge.lock().tab_pictures.get_or_decode(tab)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Arc<RenderImage> {
        Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::new(2, 2),
        )]))
    }

    #[test]
    fn the_last_forty_pictures_are_kept() {
        let mut pictures = TabPictures::default();
        for n in 0..45 {
            pictures.keep(TabId::new(format!("t{n}")), picture());
        }
        assert_eq!(pictures.len(), KEEP);
        assert!(pictures.get(&TabId::new("t0")).is_none());
        assert!(pictures.get(&TabId::new("t44")).is_some());
        pictures.keep(TabId::new("t5"), picture());
        pictures.keep(TabId::new("t45"), picture());
        assert!(
            pictures.get(&TabId::new("t5")).is_some(),
            "a retaken picture is fresh again"
        );
        assert!(pictures.get(&TabId::new("t6")).is_none());
    }

    #[test]
    fn only_the_latest_request_for_a_tab_may_land() {
        let mut pictures = TabPictures::default();
        let tab = TabId::new("t");
        let settle = pictures.ask(&tab);
        let opening = pictures.ask(&tab);
        assert!(
            !pictures.is_latest_ask(&tab, settle),
            "an older reply is dropped"
        );
        assert!(pictures.is_latest_ask(&tab, opening));
        assert!(!pictures.is_latest_ask(&TabId::new("other"), opening));
    }

    #[test]
    fn the_capture_never_asks_chromium_to_resize_the_live_page() {
        let params = capture_params();
        assert!(
            params.get("clip").is_none(),
            "a clip with a scale shrinks the live page while it is taken"
        );
        assert!(params.get("captureBeyondViewport").is_none());
        assert_eq!(params["optimizeForSpeed"], true);
        assert_eq!(params["format"], "jpeg");
    }

    #[test]
    fn a_picture_is_shrunk_to_a_quarter_and_never_wider_than_the_limit() {
        let page = shrunk(image::RgbaImage::new(1600, 1000));
        assert_eq!((page.width(), page.height()), (400, 250));
        let retina = shrunk(image::RgbaImage::new(2720, 1700));
        assert_eq!((retina.width(), retina.height()), (PICTURE_MAX_WIDTH, 300));
        let tiny = shrunk(image::RgbaImage::new(3, 2));
        assert_eq!((tiny.width(), tiny.height()), (1, 1));
    }

    #[test]
    fn a_jpeg_reply_becomes_a_picture() {
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            3,
            image::Rgba([10, 20, 30, 255]),
        ))
        .to_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
        let reply = json!({"data": base64::engine::general_purpose::STANDARD.encode(&bytes)});
        let shown = picture_from_reply(&reply).expect("a picture");
        assert_eq!(shown.size(0).width.0, 1);
        assert!(picture_from_reply(&json!({"data": ""})).is_none());
        assert!(picture_from_reply(&json!({})).is_none());
    }
}
