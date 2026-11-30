use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_ui::media::share::{DisplaySource, SourceKind};
use parking_lot::Mutex;

pub const SOURCES_REFRESH: Duration = Duration::from_millis(2500);
pub const PREVIEW_REFRESH: Duration = Duration::from_millis(5000);
pub const SCREEN_RECORDING_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

pub type Notify = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Cache {
    windows: Vec<DisplaySource>,
    windows_at: Option<Instant>,
    windows_loading: bool,
    thumbs: HashMap<String, (Arc<gpui::Image>, Instant)>,
    thumbs_loading: bool,
    preview_picker: String,
    previews_counted: std::collections::HashSet<String>,
}

#[derive(Clone)]
struct PreviewBatch {
    consent: crate::counted::Token,
    asked: usize,
    started: Instant,
}

impl PreviewBatch {
    fn first_of(cache: &mut Cache, picker: &str, ids: &[String]) -> Option<Self> {
        if cache.preview_picker != picker {
            cache.preview_picker = picker.to_owned();
            cache.previews_counted.clear();
        }
        let segment = ids.first()?.split(':').next().unwrap_or_default();
        cache
            .previews_counted
            .insert(segment.to_owned())
            .then(|| Self {
                consent: crate::counted::token(),
                asked: ids.len(),
                started: Instant::now(),
            })
    }

    fn found(&self, missing: usize) {
        let consent = self.consent.as_ref();
        let took = (self.started.elapsed().as_secs_f64() * 1000.0).round() as u64;
        ardia_telemetry::counts::add_for(consent, "share_previews_asked", self.asked as u64);
        ardia_telemetry::counts::add_for(consent, "share_previews_missing", missing as u64);
        ardia_telemetry::counts::add_for(consent, "share_preview_ms", took);
        ardia_telemetry::counts::add_for(consent, "share_preview_batches", 1);
    }

    fn failed(&self) {
        ardia_telemetry::counts::add_for(self.consent.as_ref(), "share_preview_failures", 1);
    }
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<R>(f: impl FnOnce(&mut Cache) -> R) -> R {
    let mut guard = CACHE.lock();
    f(guard.get_or_insert_with(Cache::default))
}

pub fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| v == "1")
}

pub fn may_capture(source: &str) -> bool {
    if !background() || !(source.starts_with("screen:") || source.starts_with("window:")) {
        return true;
    }
    log::info!(
        "background mode: {} capture refused, it would ask macOS for Screen Recording",
        source.split(':').next().unwrap_or_default()
    );
    false
}

pub fn source_number(source: &str) -> Option<(SourceKind, u32)> {
    let mut parts = source.split(':');
    let kind = match parts.next()? {
        "screen" => SourceKind::Screen,
        "window" => SourceKind::Window,
        _ => return None,
    };
    let number = parts.next()?.parse().ok()?;
    Some((kind, number))
}

pub fn screen_title(name: &str, index: usize) -> String {
    let name = name.trim();
    let generic = name
        .strip_prefix("Screen ")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
    if name.is_empty() || generic {
        format!("Display {}", index + 1)
    } else {
        name.to_owned()
    }
}

fn rgba_png(width: usize, height: usize, bytes_per_row: usize, bgra: &[u8]) -> Option<Vec<u8>> {
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let start = row * bytes_per_row;
        let line = bgra.get(start..start + width * 4)?;
        for px in line.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            &rgba,
            width as u32,
            height as u32,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(out)
}

use image::ImageEncoder;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use block2::RcBlock;
    use objc2::AnyThread;
    use objc2::rc::Retained;
    use objc2_app_kit::NSScreen;
    use objc2_core_graphics::{CGDataProvider, CGImage};
    use objc2_foundation::{MainThreadMarker, NSArray, NSError, NSNumber, NSString};
    use objc2_screen_capture_kit::{
        SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
    };

    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    pub fn allowed() -> bool {
        !background() && unsafe { CGPreflightScreenCaptureAccess() }
    }

    pub fn request() -> bool {
        if allowed() {
            return true;
        }
        if background() {
            log::info!("background mode: Screen Recording request not shown");
            return false;
        }
        if unsafe { CGRequestScreenCaptureAccess() } {
            return true;
        }
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(SCREEN_RECORDING_SETTINGS)
            .spawn();
        false
    }

    pub fn screens() -> Vec<DisplaySource> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Vec::new();
        };
        let key = NSString::from_str("NSScreenNumber");
        NSScreen::screens(mtm)
            .iter()
            .enumerate()
            .filter_map(|(index, screen)| {
                let number = screen
                    .deviceDescription()
                    .objectForKey(&key)
                    .and_then(|value| value.downcast::<NSNumber>().ok())?
                    .unsignedIntValue();
                let frame = screen.frame();
                Some(DisplaySource {
                    id: format!("screen:{number}:0"),
                    kind: SourceKind::Screen,
                    name: screen_title(&screen.localizedName().to_string(), index),
                    app: String::new(),
                    pid: None,
                    width: frame.size.width,
                    height: frame.size.height,
                })
            })
            .collect()
    }

    fn window_source(window: &SCWindow) -> Option<DisplaySource> {
        unsafe {
            if window.windowLayer() != 0 || !window.isOnScreen() {
                return None;
            }
            let frame = window.frame();
            if frame.size.width < 50.0 || frame.size.height < 50.0 {
                return None;
            }
            let owner = window.owningApplication();
            let app = owner
                .as_ref()
                .map(|a| a.applicationName().to_string())
                .unwrap_or_default();
            let title = window.title().map(|t| t.to_string()).unwrap_or_default();
            Some(DisplaySource {
                id: format!("window:{}:0", window.windowID()),
                kind: SourceKind::Window,
                name: if title.is_empty() { app.clone() } else { title },
                app,
                pid: owner.map(|a| a.processID()),
                width: frame.size.width,
                height: frame.size.height,
            })
        }
    }

    pub fn with_content(done: impl Fn(Option<&SCShareableContent>) + 'static) {
        let carried = crate::counted::carried();
        let block = RcBlock::new(
            move |content: *mut SCShareableContent, _error: *mut NSError| {
                let _counting = carried.enter();
                done(unsafe { content.as_ref() });
            },
        );
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                true, true, &block,
            );
        }
    }

    pub fn refresh_windows(notify: Notify) {
        with_content(move |content| {
            let windows: Vec<DisplaySource> = content
                .map(|c| {
                    unsafe { c.windows() }
                        .iter()
                        .filter_map(|w| window_source(&w))
                        .collect()
                })
                .unwrap_or_default();
            with_cache(|cache| {
                cache.windows = windows;
                cache.windows_at = Some(Instant::now());
                cache.windows_loading = false;
            });
            notify();
        });
    }

    fn filter_for(source: &str, content: &SCShareableContent) -> Option<Retained<SCContentFilter>> {
        let (kind, number) = source_number(source)?;
        unsafe {
            match kind {
                SourceKind::Window => content
                    .windows()
                    .iter()
                    .find(|w| w.windowID() == number)
                    .map(|w| {
                        SCContentFilter::initWithDesktopIndependentWindow(
                            SCContentFilter::alloc(),
                            &w,
                        )
                    }),
                SourceKind::Screen => content
                    .displays()
                    .iter()
                    .find(|d| d.displayID() == number)
                    .map(|d| {
                        SCContentFilter::initWithDisplay_excludingWindows(
                            SCContentFilter::alloc(),
                            &d,
                            &NSArray::new(),
                        )
                    }),
                SourceKind::Tab => None,
            }
        }
    }

    fn encode(image: &CGImage) -> Option<Arc<gpui::Image>> {
        let width = CGImage::width(Some(image));
        let height = CGImage::height(Some(image));
        let row = CGImage::bytes_per_row(Some(image));
        let provider = CGImage::data_provider(Some(image))?;
        let data = CGDataProvider::data(Some(&provider))?;
        let png = rgba_png(width, height, row, &data.to_vec())?;
        Some(Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            png,
        )))
    }

    pub(super) fn capture(
        ids: Vec<String>,
        width: f64,
        batch: Option<PreviewBatch>,
        notify: Notify,
    ) {
        with_content(move |content| {
            let Some(content) = content else {
                with_cache(|cache| cache.thumbs_loading = false);
                if let Some(batch) = &batch {
                    batch.failed();
                }
                return;
            };
            let pending = Arc::new(std::sync::atomic::AtomicUsize::new(ids.len()));
            let missing = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let finish = {
                let pending = Arc::clone(&pending);
                let notify = Arc::clone(&notify);
                let batch = batch.clone();
                move |got: bool| {
                    if !got {
                        missing.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                    if pending.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) == 1 {
                        with_cache(|cache| cache.thumbs_loading = false);
                        if let Some(batch) = &batch {
                            batch.found(missing.load(std::sync::atomic::Ordering::Acquire));
                        }
                        notify();
                    }
                }
            };
            for id in &ids {
                let Some(filter) = filter_for(id, content) else {
                    finish(false);
                    continue;
                };
                let config = unsafe { SCStreamConfiguration::new() };
                let rect = unsafe { filter.contentRect() };
                let height = if rect.size.width > 0.0 {
                    (width * rect.size.height / rect.size.width)
                        .round()
                        .max(1.0)
                } else {
                    width
                };
                unsafe {
                    config.setWidth(width as usize);
                    config.setHeight(height as usize);
                    config.setShowsCursor(false);
                }
                let id = id.clone();
                let finish = finish.clone();
                let carried = crate::counted::carried();
                let block = RcBlock::new(move |image: *mut CGImage, _error: *mut NSError| {
                    let _counting = carried.enter();
                    let found = unsafe { image.as_ref() }.and_then(encode);
                    let got = found.is_some();
                    if let Some(found) = found {
                        with_cache(|cache| {
                            cache.thumbs.insert(id.clone(), (found, Instant::now()));
                        });
                    }
                    finish(got);
                });
                unsafe {
                    SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
                        &filter,
                        &config,
                        Some(&block),
                    );
                }
            }
        });
    }
}

pub fn screen_recording_allowed() -> bool {
    #[cfg(target_os = "macos")]
    {
        mac::allowed()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn request_screen_recording() -> bool {
    #[cfg(target_os = "macos")]
    {
        mac::request()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn sources_with(notify: Notify) -> Vec<DisplaySource> {
    #[cfg(target_os = "macos")]
    {
        let mut out = mac::screens();
        if background() {
            return out;
        }
        let stale = with_cache(|cache| {
            let stale = !cache.windows_loading
                && cache
                    .windows_at
                    .is_none_or(|at| at.elapsed() >= SOURCES_REFRESH);
            if stale {
                cache.windows_loading = true;
            }
            out.extend(cache.windows.iter().cloned());
            stale
        });
        if stale && screen_recording_allowed() {
            mac::refresh_windows(notify);
        } else if stale {
            with_cache(|cache| cache.windows_loading = false);
        }
        out
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = notify;
        Vec::new()
    }
}

pub fn thumbnails(
    ids: &[String],
    width: f64,
    picker: &str,
    notify: Notify,
) -> HashMap<String, Arc<gpui::Image>> {
    if background() || ids.is_empty() || width < 1.0 {
        return HashMap::new();
    }
    let (found, stale, batch) = with_cache(|cache| {
        let found: HashMap<String, Arc<gpui::Image>> = ids
            .iter()
            .filter_map(|id| {
                cache
                    .thumbs
                    .get(id)
                    .map(|(image, _)| (id.clone(), Arc::clone(image)))
            })
            .collect();
        let stale = !cache.thumbs_loading
            && ids.iter().any(|id| {
                cache
                    .thumbs
                    .get(id)
                    .is_none_or(|(_, at)| at.elapsed() >= PREVIEW_REFRESH)
            });
        let batch = stale
            .then(|| PreviewBatch::first_of(cache, picker, ids))
            .flatten();
        if stale {
            cache.thumbs_loading = true;
        }
        (found, stale, batch)
    });
    if stale {
        #[cfg(target_os = "macos")]
        mac::capture(ids.to_vec(), width, batch, notify);
        #[cfg(not(target_os = "macos"))]
        let _ = (notify, batch);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_ids_parse_and_screens_get_friendly_names() {
        assert_eq!(source_number("screen:69:0"), Some((SourceKind::Screen, 69)));
        assert_eq!(
            source_number("window:1234:0"),
            Some((SourceKind::Window, 1234))
        );
        assert_eq!(source_number("web-contents-media-stream://1:2"), None);
        assert_eq!(screen_title("Screen 2", 1), "Display 2");
        assert_eq!(screen_title("", 0), "Display 1");
        assert_eq!(
            screen_title("Built-in Retina Display", 0),
            "Built-in Retina Display"
        );
    }

    fn previews(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn share_counts(on: Option<&ardia_telemetry::Consent>) -> [u64; 5] {
        let counts = ardia_telemetry::counts::take(on);
        let field = |name: &str| counts.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
        [
            field("share_previews_asked"),
            field("share_previews_missing"),
            field("share_preview_batches"),
            field("share_preview_failures"),
            field("share_preview_ms"),
        ]
    }

    #[test]
    fn only_the_first_preview_batch_of_each_picker_segment_is_counted() {
        let _sharing = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        let mut cache = Cache::default();
        let windows = previews(&["window:1:0", "window:2:0", "window:3:0"]);
        let screens = previews(&["screen:69:0"]);

        let first = PreviewBatch::first_of(&mut cache, "pick-1", &windows).expect("counted");
        assert!(
            PreviewBatch::first_of(&mut cache, "pick-1", &windows).is_none(),
            "the 5 second refreshes of one segment aren't counted again"
        );
        std::thread::sleep(Duration::from_millis(20));
        first.found(1);
        let [asked, missing, batches, failures, ms] = share_counts(on.as_ref());
        assert_eq!([asked, missing, batches, failures], [3, 1, 1, 0]);
        assert!(ms >= 20, "the batch took {ms} ms");

        PreviewBatch::first_of(&mut cache, "pick-1", &screens)
            .expect("another segment of the same picker is counted")
            .failed();
        let [asked, _, batches, failures, _] = share_counts(on.as_ref());
        assert_eq!([asked, batches, failures], [0, 0, 1]);

        PreviewBatch::first_of(&mut cache, "pick-2", &windows)
            .expect("the next picker counts its first batch again")
            .found(0);
        let [asked, missing, batches, _, _] = share_counts(on.as_ref());
        assert_eq!([asked, missing, batches], [3, 0, 1]);
        assert!(PreviewBatch::first_of(&mut cache, "pick-2", &[]).is_none());
    }

    #[test]
    fn a_preview_batch_counts_under_the_consent_it_began_in() {
        let sharing = crate::telemetry::test_client::start(true);
        let before = ardia_telemetry::consent_now();
        let mut cache = Cache::default();
        let batch = PreviewBatch::first_of(&mut cache, "pick", &previews(&["screen:1:0"]))
            .expect("counted");
        sharing.client.replace_install_id();
        let after = ardia_telemetry::consent_now();
        assert_ne!(before, after);
        batch.found(0);
        assert_eq!(share_counts(after.as_ref())[0], 0);
    }

    #[test]
    fn bgra_frames_turn_into_png() {
        let png = rgba_png(1, 1, 4, &[1, 2, 3, 255]).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert!(rgba_png(2, 1, 8, &[0; 4]).is_none());
    }
}
