use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ardia_ui::icon_picker::symbols::{SymbolRequest, SymbolWeight};
use ardia_ui::primitives::symbol_glyphs::{
    MaskSeed, SymbolMask, SymbolRaster, drawn_mask_seeds, prerender_masks,
};
use gpui::Image;
use parking_lot::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SymbolKey {
    name: String,
    point_tenths: u32,
    box_tenths: u32,
    weight: SymbolWeight,
    rgba: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SymbolKeyRef<'a> {
    name: &'a str,
    point_tenths: u32,
    box_tenths: u32,
    weight: SymbolWeight,
    rgba: u32,
}

trait SymbolLookup {
    fn as_ref_key(&self) -> SymbolKeyRef<'_>;
}

impl SymbolLookup for SymbolKey {
    fn as_ref_key(&self) -> SymbolKeyRef<'_> {
        SymbolKeyRef {
            name: &self.name,
            point_tenths: self.point_tenths,
            box_tenths: self.box_tenths,
            weight: self.weight,
            rgba: self.rgba,
        }
    }
}

impl SymbolLookup for SymbolKeyRef<'_> {
    fn as_ref_key(&self) -> SymbolKeyRef<'_> {
        *self
    }
}

impl std::hash::Hash for SymbolKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_ref_key().hash(state);
    }
}

impl<'a> std::borrow::Borrow<dyn SymbolLookup + 'a> for SymbolKey {
    fn borrow(&self) -> &(dyn SymbolLookup + 'a) {
        self
    }
}

impl PartialEq for dyn SymbolLookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.as_ref_key() == other.as_ref_key()
    }
}

impl Eq for dyn SymbolLookup + '_ {}

impl std::hash::Hash for dyn SymbolLookup + '_ {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_ref_key().hash(state);
    }
}

const CACHE_LIMIT: usize = 1024;

struct LruEntry<K, V> {
    key: K,
    value: V,
    prev: Option<usize>,
    next: Option<usize>,
}

struct LruCache<K, V> {
    entries: Vec<LruEntry<K, V>>,
    index: HashMap<K, usize>,
    head: Option<usize>,
    tail: Option<usize>,
    limit: usize,
}

impl<K, V> LruCache<K, V>
where
    K: Eq + std::hash::Hash + Clone,
{
    fn new(limit: usize) -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
            head: None,
            tail: None,
            limit: limit.max(1),
        }
    }

    fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Eq + std::hash::Hash + ?Sized,
    {
        let &slot = self.index.get(key)?;
        self.move_to_front(slot);
        Some(&self.entries[slot].value)
    }

    fn insert(&mut self, key: K, value: V) {
        if let Some(&slot) = self.index.get(&key) {
            self.entries[slot].value = value;
            self.move_to_front(slot);
            return;
        }
        if self.entries.len() < self.limit {
            let slot = self.entries.len();
            self.entries.push(LruEntry {
                key: key.clone(),
                value,
                prev: None,
                next: None,
            });
            self.index.insert(key, slot);
            self.attach_front(slot);
            return;
        }
        let Some(slot) = self.tail else {
            return;
        };
        self.detach(slot);
        let evicted = std::mem::replace(&mut self.entries[slot].key, key.clone());
        self.index.remove(&evicted);
        self.entries[slot].value = value;
        self.index.insert(key, slot);
        self.attach_front(slot);
    }

    fn move_to_front(&mut self, slot: usize) {
        if self.head == Some(slot) {
            return;
        }
        self.detach(slot);
        self.attach_front(slot);
    }

    fn detach(&mut self, slot: usize) {
        let prev = self.entries[slot].prev.take();
        let next = self.entries[slot].next.take();
        match prev {
            Some(prev_slot) => self.entries[prev_slot].next = next,
            None => self.head = next,
        }
        match next {
            Some(next_slot) => self.entries[next_slot].prev = prev,
            None => self.tail = prev,
        }
    }

    fn attach_front(&mut self, slot: usize) {
        let old_head = self.head;
        self.entries[slot].prev = None;
        self.entries[slot].next = old_head;
        match old_head {
            Some(head_slot) => self.entries[head_slot].prev = Some(slot),
            None => self.tail = Some(slot),
        }
        self.head = Some(slot);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.index.len()
    }
}

fn cache() -> &'static Mutex<LruCache<SymbolKey, Option<Arc<Image>>>> {
    static CACHE: OnceLock<Mutex<LruCache<SymbolKey, Option<Arc<Image>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruCache::new(CACHE_LIMIT)))
}

fn tenths(value: f32) -> u32 {
    (value.clamp(0.0, 512.0) * 10.0).round() as u32
}

pub fn symbol_image(request: SymbolRequest<'_>) -> Option<Arc<Image>> {
    if request.name.is_empty() || request.box_size <= 0.0 || request.point_size <= 0.0 {
        return None;
    }
    let key_ref = SymbolKeyRef {
        name: request.name,
        point_tenths: tenths(request.point_size),
        box_tenths: tenths(request.box_size),
        weight: request.weight,
        rgba: request.rgba,
    };
    if let Some(found) = cache().lock().get(&key_ref as &dyn SymbolLookup) {
        return found.clone();
    }
    let rendered =
        render(&request).map(|png| Arc::new(Image::from_bytes(gpui::ImageFormat::Png, png)));
    let key = SymbolKey {
        name: request.name.to_owned(),
        point_tenths: key_ref.point_tenths,
        box_tenths: key_ref.box_tenths,
        weight: key_ref.weight,
        rgba: key_ref.rgba,
    };
    cache().lock().insert(key, rendered.clone());
    rendered
}

#[cfg(target_os = "macos")]
fn render(request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
    macos::render(request)
}

pub fn symbol_mask(raster: &SymbolRaster<'_>) -> Option<SymbolMask> {
    fitted_symbol_mask(raster, 1.0)
}

#[cfg(target_os = "macos")]
pub fn fitted_symbol_mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
    macos::mask(raster, fit)
}

#[cfg(not(target_os = "macos"))]
pub fn fitted_symbol_mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
    let _ = (raster, fit);
    None
}

pub fn register_icon_symbols() {
    ardia_ui::primitives::symbol_glyphs::set_symbol_renderer(fitted_symbol_mask);
}

const WARM_DOC: &str = "symbol-warm.json";
const WARM_LIMIT: usize = 256;
const WARM_MAX_BYTES: usize = 64 * 1024;
const REMEMBER_AFTER: std::time::Duration = std::time::Duration::from_secs(8);

fn seed_weight(value: u64) -> Option<SymbolWeight> {
    [
        SymbolWeight::Regular,
        SymbolWeight::Medium,
        SymbolWeight::Semibold,
        SymbolWeight::Bold,
    ]
    .into_iter()
    .find(|weight| u64::from(weight.value()) == value)
}

pub fn parse_warm_seeds(bytes: &[u8]) -> Vec<MaskSeed> {
    let Ok(serde_json::Value::Array(rows)) = serde_json::from_slice(bytes) else {
        return Vec::new();
    };
    rows.iter()
        .take(WARM_LIMIT)
        .filter_map(|row| {
            let [name, point, weight, scale, fit] = row.as_array()?.as_slice() else {
                return None;
            };
            let number = |value: &serde_json::Value| {
                value
                    .as_f64()
                    .map(|n| n as f32)
                    .filter(|n| n.is_finite() && *n > 0.0 && *n <= 512.0)
            };
            let name = name
                .as_str()
                .filter(|name| !name.is_empty() && name.len() <= 128)?;
            Some(MaskSeed {
                name: name.to_owned(),
                point_size: number(point)?,
                weight: seed_weight(weight.as_u64()?)?,
                scale: number(scale).filter(|scale| *scale <= 8.0)?,
                fit: number(fit).filter(|fit| *fit <= 1.0)?,
            })
        })
        .collect()
}

pub fn warm_seeds_json(seeds: &[MaskSeed]) -> Vec<u8> {
    let rows: Vec<serde_json::Value> = seeds
        .iter()
        .map(|seed| {
            serde_json::json!([
                seed.name,
                seed.point_size,
                seed.weight.value(),
                seed.scale,
                seed.fit
            ])
        })
        .collect();
    serde_json::to_vec(&rows).unwrap_or_default()
}

pub fn warm_from_last_launch(data_dir: &std::path::Path) {
    let dir = ardia_state::DataDir::new(data_dir);
    let _ = std::thread::Builder::new()
        .name("ardia-symbol-warm".into())
        .spawn(move || {
            let saved = dir.read(WARM_DOC, WARM_MAX_BYTES).ok().flatten();
            let seeds = saved.as_deref().map(parse_warm_seeds).unwrap_or_default();
            prerender_masks(&seeds);
            std::thread::sleep(REMEMBER_AFTER);
            let drawn = warm_seeds_json(&drawn_mask_seeds(WARM_LIMIT));
            if saved.as_deref() != Some(drawn.as_slice())
                && let Err(problem) = dir.write_atomic(WARM_DOC, &drawn)
            {
                log::debug!("the symbol warm list wasn't saved: {problem}");
            }
        });
}

#[cfg(not(target_os = "macos"))]
fn render(request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
    let _ = request;
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::CString;
    use std::ptr::null_mut;

    use ardia_ui::icon_picker::symbols::{SymbolRequest, SymbolWeight};
    use ardia_ui::primitives::symbol_glyphs::{SymbolMask, SymbolRaster, ink_offset};
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Size {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Rect {
        origin: Point,
        size: Size,
    }

    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }

    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }

    const COMPOSITE_SOURCE_IN: usize = 3;
    const PNG_FILE_TYPE: usize = 4;
    const PIXEL_SCALE: f64 = 2.0;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        fn NSRectFillUsingOperation(rect: Rect, operation: usize);
    }

    fn font_weight(weight: SymbolWeight) -> f64 {
        match weight {
            SymbolWeight::Regular => 0.0,
            SymbolWeight::Medium => 0.23,
            SymbolWeight::Semibold => 0.3,
            SymbolWeight::Bold => 0.4,
        }
    }

    unsafe fn ns_string(text: &str) -> *mut AnyObject {
        let Ok(text) = CString::new(text) else {
            return null_mut();
        };
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    pub fn render(request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
        autoreleasepool(|_| unsafe { draw(request) })
    }

    pub fn mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
        autoreleasepool(|_| unsafe { draw_mask(raster, fit) })
    }

    unsafe fn configured_symbol(
        name: &str,
        point_size: f32,
        weight: SymbolWeight,
    ) -> *mut AnyObject {
        unsafe {
            let name = ns_string(name);
            if name.is_null() {
                return null_mut();
            }
            let base: *mut AnyObject = msg_send![
                class!(NSImage),
                imageWithSystemSymbolName: name,
                accessibilityDescription: null_mut::<AnyObject>()
            ];
            if base.is_null() {
                return null_mut();
            }
            let config: *mut AnyObject = msg_send![
                class!(NSImageSymbolConfiguration),
                configurationWithPointSize: f64::from(point_size),
                weight: font_weight(weight)
            ];
            if config.is_null() {
                base
            } else {
                msg_send![base, imageWithSymbolConfiguration: config]
            }
        }
    }

    unsafe fn draw_mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
        unsafe {
            let image = configured_symbol(raster.name, raster.point_size, raster.weight);
            if image.is_null() {
                return None;
            }
            let natural: Size = msg_send![image, size];
            let scale = f64::from(raster.scale);
            let fit = f64::from(fit);
            if !(natural.width > 0.0 && natural.height > 0.0 && scale > 0.0 && fit > 0.0) {
                return None;
            }
            let glyph = Size {
                width: natural.width * fit.min(1.0),
                height: natural.height * fit.min(1.0),
            };
            let wide = (glyph.width * scale).ceil().clamp(1.0, 4096.0) as isize;
            let high = (glyph.height * scale).ceil().clamp(1.0, 4096.0) as isize;
            let space = ns_string("NSDeviceRGBColorSpace");
            let allocated: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
            let rep: *mut AnyObject = msg_send![
                allocated,
                initWithBitmapDataPlanes: null_mut::<*mut u8>(),
                pixelsWide: wide,
                pixelsHigh: high,
                bitsPerSample: 8isize,
                samplesPerPixel: 4isize,
                hasAlpha: Bool::YES,
                isPlanar: Bool::NO,
                colorSpaceName: space,
                bytesPerRow: 0isize,
                bitsPerPixel: 0isize
            ];
            if rep.is_null() {
                return None;
            }
            let cell = Size {
                width: wide as f64 / scale,
                height: high as f64 / scale,
            };
            let _: () = msg_send![rep, setSize: cell];
            let context: *mut AnyObject =
                msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
            if context.is_null() {
                let _: () = msg_send![rep, release];
                return None;
            }
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];
            let frame = Rect {
                origin: Point {
                    x: 0.0,
                    y: cell.height - glyph.height,
                },
                size: glyph,
            };
            let _: () = msg_send![image, drawInRect: frame];
            let _: () = msg_send![context, flushGraphics];
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            let data: *const u8 = msg_send![rep, bitmapData];
            let row: isize = msg_send![rep, bytesPerRow];
            let (wide, high) = (wide as usize, high as usize);
            let alpha = if data.is_null() || (row as usize) < wide * 4 {
                None
            } else {
                let bytes = std::slice::from_raw_parts(data, row as usize * high);
                Some(
                    bytes
                        .chunks_exact(row as usize)
                        .flat_map(|line| {
                            line[..wide * 4]
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .map(|pixel| pixel[3])
                        })
                        .collect::<Vec<u8>>(),
                )
            };
            let _: () = msg_send![rep, release];
            let alpha = alpha?;
            let (width, height) = (glyph.width as f32, glyph.height as f32);
            let ink_offset = ink_offset(&alpha, wide, high, raster.scale, width, height);
            Some(SymbolMask {
                pixels_wide: wide as u32,
                pixels_high: high as u32,
                alpha,
                width,
                height,
                ink_offset,
            })
        }
    }

    #[cfg(test)]
    pub fn image_view_ink_width(
        raster: &SymbolRaster<'_>,
        frame_width: f64,
        frame_height: f64,
    ) -> Option<f32> {
        autoreleasepool(|_| unsafe {
            let image = configured_symbol(raster.name, raster.point_size, raster.weight);
            if image.is_null() {
                return None;
            }
            let natural: Size = msg_send![image, size];
            let fit = (frame_width / natural.width)
                .min(frame_height / natural.height)
                .min(1.0);
            let drawn = Size {
                width: natural.width * fit,
                height: natural.height * fit,
            };
            let bounds = Rect {
                origin: Point::default(),
                size: drawn,
            };
            let allocated: *mut AnyObject = msg_send![class!(NSImageView), alloc];
            let view: *mut AnyObject = msg_send![allocated, initWithFrame: bounds];
            if view.is_null() {
                return None;
            }
            let _: () = msg_send![view, setImageScaling: 0usize];
            let _: () = msg_send![view, setImageAlignment: 0usize];
            let _: () = msg_send![view, setImage: image];
            let scale = f64::from(raster.scale);
            let wide = (drawn.width * scale).ceil() as isize;
            let high = (drawn.height * scale).ceil() as isize;
            let space = ns_string("NSDeviceRGBColorSpace");
            let allocated: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
            let rep: *mut AnyObject = msg_send![
                allocated,
                initWithBitmapDataPlanes: null_mut::<*mut u8>(),
                pixelsWide: wide,
                pixelsHigh: high,
                bitsPerSample: 8isize,
                samplesPerPixel: 4isize,
                hasAlpha: Bool::YES,
                isPlanar: Bool::NO,
                colorSpaceName: space,
                bytesPerRow: 0isize,
                bitsPerPixel: 0isize
            ];
            if rep.is_null() {
                let _: () = msg_send![view, release];
                return None;
            }
            let _: () = msg_send![rep, setSize: drawn];
            let _: () = msg_send![view, cacheDisplayInRect: bounds, toBitmapImageRep: rep];
            let data: *const u8 = msg_send![rep, bitmapData];
            let row: isize = msg_send![rep, bytesPerRow];
            let (wide, high, row) = (wide as usize, high as usize, row as usize);
            let alpha = (!data.is_null()).then(|| {
                std::slice::from_raw_parts(data, row * high)
                    .chunks_exact(row)
                    .flat_map(|line| line[..wide * 4].as_chunks::<4>().0.iter().map(|p| p[3]))
                    .collect::<Vec<u8>>()
            });
            let _: () = msg_send![rep, release];
            let _: () = msg_send![view, release];
            super::ink_width(&alpha?, wide, raster.scale)
        })
    }

    unsafe fn draw(request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
        unsafe {
            let name = ns_string(request.name);
            if name.is_null() {
                return None;
            }
            let base: *mut AnyObject = msg_send![
                class!(NSImage),
                imageWithSystemSymbolName: name,
                accessibilityDescription: null_mut::<AnyObject>()
            ];
            if base.is_null() {
                return None;
            }
            let config: *mut AnyObject = msg_send![
                class!(NSImageSymbolConfiguration),
                configurationWithPointSize: f64::from(request.point_size),
                weight: font_weight(request.weight)
            ];
            let image: *mut AnyObject = if config.is_null() {
                base
            } else {
                msg_send![base, imageWithSymbolConfiguration: config]
            };
            if image.is_null() {
                return None;
            }
            let glyph: Size = msg_send![image, size];
            let side = f64::from(request.box_size);
            let pixels = (side * PIXEL_SCALE).round().max(1.0) as isize;
            let space = ns_string("NSDeviceRGBColorSpace");
            let allocated: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
            let rep: *mut AnyObject = msg_send![
                allocated,
                initWithBitmapDataPlanes: null_mut::<*mut u8>(),
                pixelsWide: pixels,
                pixelsHigh: pixels,
                bitsPerSample: 8isize,
                samplesPerPixel: 4isize,
                hasAlpha: Bool::YES,
                isPlanar: Bool::NO,
                colorSpaceName: space,
                bytesPerRow: 0isize,
                bitsPerPixel: 0isize
            ];
            if rep.is_null() {
                return None;
            }
            let _: () = msg_send![rep, setSize: Size { width: side, height: side }];
            let context: *mut AnyObject =
                msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
            if context.is_null() {
                let _: () = msg_send![rep, release];
                return None;
            }
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];
            let frame = Rect {
                origin: Point {
                    x: (side - glyph.width) / 2.0,
                    y: (side - glyph.height) / 2.0,
                },
                size: glyph,
            };
            let _: () = msg_send![image, drawInRect: frame];
            let channel = |shift: u32| f64::from((request.rgba >> shift) & 0xff) / 255.0;
            let color: *mut AnyObject = msg_send![
                class!(NSColor),
                colorWithSRGBRed: channel(24),
                green: channel(16),
                blue: channel(8),
                alpha: channel(0)
            ];
            if !color.is_null() {
                let _: () = msg_send![color, set];
                NSRectFillUsingOperation(
                    Rect {
                        origin: Point::default(),
                        size: Size {
                            width: side,
                            height: side,
                        },
                    },
                    COMPOSITE_SOURCE_IN,
                );
            }
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            let properties: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
            let data: *mut AnyObject =
                msg_send![rep, representationUsingType: PNG_FILE_TYPE, properties: properties];
            let bytes = if data.is_null() {
                None
            } else {
                let length: usize = msg_send![data, length];
                let start: *const std::ffi::c_void = msg_send![data, bytes];
                (!start.is_null() && length > 0)
                    .then(|| std::slice::from_raw_parts(start.cast::<u8>(), length).to_vec())
            };
            let _: () = msg_send![rep, release];
            bytes
        }
    }
}

#[cfg(test)]
fn ink_width(alpha: &[u8], wide: usize, scale: f32) -> Option<f32> {
    if wide == 0 || !alpha.len().is_multiple_of(wide) {
        return None;
    }
    let inked = |column: usize| alpha.chunks_exact(wide).any(|line| line[column] > 0);
    let first = (0..wide).find(|&column| inked(column))?;
    let last = (0..wide).rfind(|&column| inked(column))?;
    Some((last - first + 1) as f32 / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str) -> SymbolRequest<'_> {
        SymbolRequest {
            name,
            point_size: 11.0,
            box_size: 26.0,
            weight: SymbolWeight::Semibold,
            rgba: 0xffff_ffff,
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn renders_system_symbols_as_png() {
        let image = symbol_image(request("house.fill")).expect("house.fill renders");
        assert!(image.bytes().starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(symbol_image(request("not.a.real.symbol.name")).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn masks_render_at_the_backing_scale_and_unknown_names_refuse() {
        let raster = SymbolRaster {
            name: "chevron.left",
            point_size: 13.0,
            weight: SymbolWeight::Medium,
            scale: 2.0,
        };
        let mask = symbol_mask(&raster).expect("chevron.left renders");
        assert_eq!(mask.pixels_wide, (mask.width * 2.0).ceil() as u32);
        assert_eq!(mask.pixels_high, (mask.height * 2.0).ceil() as u32);
        assert_eq!(
            mask.alpha.len(),
            (mask.pixels_wide * mask.pixels_high) as usize
        );
        assert!(mask.alpha.contains(&255));
        let single = symbol_mask(&SymbolRaster {
            scale: 1.0,
            ..raster
        })
        .expect("1x renders");
        assert!(single.pixels_wide < mask.pixels_wide);
        assert!(
            symbol_mask(&SymbolRaster {
                name: "ardia.mark",
                ..raster
            })
            .is_none()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn person_pair_matches_the_old_image_view_in_plain_and_fitted_frames() {
        let raster = SymbolRaster {
            name: "person.2.fill",
            point_size: 10.0,
            weight: SymbolWeight::Semibold,
            scale: 2.0,
        };
        let natural = symbol_mask(&raster).expect("person.2.fill renders");
        let plain = ink_width(&natural.alpha, natural.pixels_wide as usize, 2.0).expect("ink");
        let plain_reference = macos::image_view_ink_width(&raster, 64.0, 64.0).expect("reference");
        assert!(
            (plain - plain_reference).abs() <= 0.5,
            "plain {plain} vs AppKit {plain_reference}"
        );
        let fit = ardia_ui::primitives::symbol_glyphs::symbol_fit(
            natural.width,
            natural.height,
            16.0,
            10.0,
        );
        let fitted = fitted_symbol_mask(&raster, fit).expect("fitted renders");
        assert!((fitted.width - natural.width * fit).abs() < 1e-3);
        assert!((fitted.height - 10.0).abs() < 1e-3);
        let ours = ink_width(&fitted.alpha, fitted.pixels_wide as usize, 2.0).expect("ink");
        let reference = macos::image_view_ink_width(&raster, 16.0, 10.0).expect("reference");
        assert!(
            (ours - reference).abs() <= 0.5,
            "fitted {ours} vs AppKit {reference}"
        );
        assert!((10.0..=12.0).contains(&reference), "AppKit {reference}");
    }

    #[test]
    fn ink_width_measures_covered_columns_in_points() {
        assert_eq!(ink_width(&[0, 9, 0, 9, 0, 0, 0, 0], 4, 2.0), Some(1.5));
        assert_eq!(ink_width(&[0; 8], 4, 2.0), None);
        assert_eq!(ink_width(&[1; 7], 4, 2.0), None);
    }

    #[test]
    fn warm_lists_round_trip_and_drop_what_does_not_parse() {
        let seeds = vec![
            MaskSeed {
                name: "sidebar.left".into(),
                point_size: 13.5,
                weight: SymbolWeight::Medium,
                scale: 2.0,
                fit: 0.75,
            },
            MaskSeed {
                name: "plus".into(),
                point_size: 12.0,
                weight: SymbolWeight::Bold,
                scale: 1.0,
                fit: 1.0,
            },
        ];
        assert_eq!(parse_warm_seeds(&warm_seeds_json(&seeds)), seeds);
        let hostile = br#"[["", 12, 400, 2, 1], ["x", -1, 400, 2, 1], ["x", 12, 401, 2, 1],
            ["x", 12, 400, 9, 1], ["x", 12, 400, 2, 1.5], "x", ["ok", 12, 400, 2, 1]]"#;
        let kept = parse_warm_seeds(hostile);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "ok");
        assert!(parse_warm_seeds(b"{not json").is_empty());
        assert!(parse_warm_seeds(b"{\"a\":1}").is_empty());
    }

    #[test]
    fn empty_requests_are_refused() {
        assert!(symbol_image(request("")).is_none());
        assert!(
            symbol_image(SymbolRequest {
                box_size: 0.0,
                ..request("house.fill")
            })
            .is_none()
        );
    }

    #[test]
    fn lru_cache_evicts_only_the_least_recently_used_entry() {
        let mut lru = LruCache::new(3);
        lru.insert("a".to_owned(), 1u32);
        lru.insert("b".to_owned(), 2u32);
        lru.insert("c".to_owned(), 3u32);
        assert_eq!(lru.len(), 3);
        assert_eq!(lru.get("a"), Some(&1));
        lru.insert("d".to_owned(), 4u32);
        assert_eq!(lru.len(), 3);
        assert_eq!(lru.get("b"), None);
        assert_eq!(lru.get("a"), Some(&1));
        assert_eq!(lru.get("c"), Some(&3));
        assert_eq!(lru.get("d"), Some(&4));

        lru.insert("c".to_owned(), 30u32);
        assert_eq!(lru.len(), 3);
        assert_eq!(lru.get("c"), Some(&30));
        lru.insert("e".to_owned(), 5u32);
        assert_eq!(lru.get("a"), None);
        assert_eq!(lru.get("d"), Some(&4));
        assert_eq!(lru.get("c"), Some(&30));
        assert_eq!(lru.get("e"), Some(&5));

        let mut single = LruCache::new(1);
        single.insert("x".to_owned(), 10u32);
        assert_eq!(single.get("x"), Some(&10));
        single.insert("y".to_owned(), 20u32);
        assert_eq!(single.len(), 1);
        assert_eq!(single.get("x"), None);
        assert_eq!(single.get("y"), Some(&20));
    }

    #[test]
    fn symbol_cache_limit_is_1024_and_preserves_hot_entries_on_overflow() {
        assert_eq!(CACHE_LIMIT, 1024);
        let mut lru: LruCache<SymbolKey, usize> = LruCache::new(CACHE_LIMIT);
        let make_key = |i: usize| SymbolKey {
            name: format!("sym.{i}"),
            point_tenths: 110,
            box_tenths: 260,
            weight: SymbolWeight::Semibold,
            rgba: 0xffff_ffff,
        };
        for i in 0..CACHE_LIMIT {
            lru.insert(make_key(i), i);
        }
        let hot_ref = SymbolKeyRef {
            name: "sym.0",
            point_tenths: 110,
            box_tenths: 260,
            weight: SymbolWeight::Semibold,
            rgba: 0xffff_ffff,
        };
        assert_eq!(lru.get(&hot_ref as &dyn SymbolLookup), Some(&0));
        lru.insert(make_key(CACHE_LIMIT), CACHE_LIMIT);
        assert_eq!(lru.len(), CACHE_LIMIT);
        assert_eq!(lru.get(&hot_ref as &dyn SymbolLookup), Some(&0));
        let cold_ref = SymbolKeyRef {
            name: "sym.1",
            point_tenths: 110,
            box_tenths: 260,
            weight: SymbolWeight::Semibold,
            rgba: 0xffff_ffff,
        };
        assert_eq!(lru.get(&cold_ref as &dyn SymbolLookup), None);
    }
}
