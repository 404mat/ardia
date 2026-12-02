use std::collections::HashMap;
use std::time::Duration;

use ardia_engine::CapturedImage;
use ardia_state::windows::ToastKind;
use ardia_state::{Action, TabId, WindowId};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

pub const CAPTURING: &str = "Capturing the full page…";
pub const OF_PAGES: &str = "captures_of_pages";
const METRICS_DEADLINE: Duration = Duration::from_secs(2);
const PICTURE_DEADLINE: Duration = Duration::from_secs(20);
const MOST_PIXELS: f64 = 16_384.0;

#[derive(Default)]
pub struct FullPages {
    runs: HashMap<TabId, (u64, WindowId)>,
    progress: HashMap<WindowId, Progress>,
    last: u64,
}

#[derive(Default)]
struct Progress {
    pending: usize,
    sticky: Vec<u64>,
}

pub struct Finished {
    pub still_coming: usize,
    pub dismiss: Vec<u64>,
}

impl FullPages {
    pub fn begin(&mut self, tab: &TabId, window: &WindowId) -> Option<(u64, bool)> {
        if self.runs.contains_key(tab) {
            return None;
        }
        self.last += 1;
        self.runs.insert(tab.clone(), (self.last, window.clone()));
        let progress = self.progress.entry(window.clone()).or_default();
        progress.pending += 1;
        Some((self.last, progress.sticky.is_empty()))
    }

    pub fn is_running(&self, tab: &TabId) -> bool {
        self.runs.contains_key(tab)
    }

    pub fn is_current(&self, tab: &TabId, attempt: u64) -> bool {
        self.runs.get(tab).is_some_and(|(run, _)| *run == attempt)
    }

    pub fn note_sticky(&mut self, window: &WindowId, toast: u64) {
        self.progress
            .entry(window.clone())
            .or_default()
            .sticky
            .push(toast);
    }

    pub fn finish(&mut self, tab: &TabId, attempt: u64) -> Option<(WindowId, Finished)> {
        if !self.is_current(tab, attempt) {
            return None;
        }
        let (_, window) = self.runs.remove(tab)?;
        let progress = self.progress.entry(window.clone()).or_default();
        progress.pending = progress.pending.saturating_sub(1);
        let still_coming = progress.pending;
        let dismiss = if still_coming == 0 {
            std::mem::take(&mut progress.sticky)
        } else {
            Vec::new()
        };
        if still_coming == 0 {
            self.progress.remove(&window);
        }
        Some((
            window,
            Finished {
                still_coming,
                dismiss,
            },
        ))
    }

    pub fn drop_tab(&mut self, tab: &TabId) -> Option<(WindowId, Finished)> {
        let attempt = self.runs.get(tab)?.0;
        self.finish(tab, attempt)
    }
}

pub fn still_coming_note(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("capturing 1 more page…".to_owned()),
        more => Some(format!("capturing {more} more pages…")),
    }
}

pub fn screenshot_params(metrics: &Value) -> Option<(Value, f64)> {
    let css_width = metrics.pointer("/cssContentSize/width")?.as_f64()?;
    let css_height = metrics.pointer("/cssContentSize/height")?.as_f64()?;
    if !(css_width > 0.0 && css_height > 0.0) {
        return None;
    }
    let device_width = metrics
        .pointer("/contentSize/width")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let per_css = if device_width > 0.0 {
        device_width / css_width
    } else {
        2.0
    };
    let scale = (MOST_PIXELS / (css_height * per_css))
        .min(1.0)
        .max(1.0 / per_css);
    let shown = css_height.min((MOST_PIXELS / (per_css * scale)).floor());
    let params = json!({
        "format": "png",
        "captureBeyondViewport": true,
        "fromSurface": true,
        "clip": { "x": 0, "y": 0, "width": css_width, "height": shown, "scale": scale },
    });
    Some((params, per_css))
}

impl AppCoordinator {
    pub(crate) fn capture_full_page_in(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if !super::captures_page(&listed.url) {
            return;
        }
        let window = listed.window_id.clone();
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return;
        };
        let Some((attempt, first)) = self.bridge.lock().capture.pages.begin(tab, &window) else {
            return;
        };
        if self.bridge.lock().capture.tab_of(&window).as_ref() == Some(tab) {
            self.end_capture_in(&window);
        }
        let consent = crate::counted::token();
        ardia_telemetry::counts::add_for(consent.as_ref(), super::STARTED, 1);
        if first {
            let toast = self.capture_sticky_toast(
                &window,
                CAPTURING.to_owned(),
                super::COPIED_SYMBOL,
                None,
            );
            self.bridge.lock().capture.pages.note_sticky(&window, toast);
        }
        let metrics = engine.devtools_call(
            engine_tab,
            "Page.getLayoutMetrics",
            Some(json!({})),
            METRICS_DEADLINE,
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let shot = match metrics.await.ok().as_ref().and_then(screenshot_params) {
                Some((params, backing)) => {
                    let cover = engine.cover_page(engine_tab, false).await.ok().flatten();
                    let reply = engine
                        .devtools_call(
                            engine_tab,
                            "Page.captureScreenshot",
                            Some(params),
                            PICTURE_DEADLINE,
                        )
                        .await;
                    if let Some(cover) = cover {
                        let _ = engine.uncover_page(engine_tab, cover, true);
                    }
                    reply
                        .ok()
                        .and_then(|reply| {
                            reply.get("data").and_then(Value::as_str).map(str::to_owned)
                        })
                        .map(|data| (data, backing))
                }
                None => None,
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let Some((data, backing)) = shot else {
                me.full_page_done(&tab, attempt, consent, None);
                return;
            };
            let weak = me.weak();
            let counted = consent.clone();
            let decoding = tab.clone();
            let started =
                crate::counted::thread_under("ardia-capture-page", consent.clone(), move || {
                    let png = base64::engine::general_purpose::STANDARD
                        .decode(data.as_bytes())
                        .ok();
                    if let Some(me) = weak.upgrade() {
                        me.post_under(counted.clone(), move |me| {
                            me.full_page_decoded(&decoding, attempt, counted, png, backing)
                        });
                    }
                });
            if started.is_err() {
                me.full_page_done(&tab, attempt, consent, None);
            }
        });
    }

    fn full_page_decoded(
        &self,
        tab: &TabId,
        attempt: u64,
        consent: crate::counted::Token,
        png: Option<Vec<u8>>,
        backing: f64,
    ) {
        if !self.bridge.lock().capture.pages.is_current(tab, attempt) {
            return;
        }
        let (Some(engine), Some(png)) = (self.engine(), png) else {
            self.full_page_done(tab, attempt, consent, None);
            return;
        };
        let reply = engine.copy_capture_image(png, backing);
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let copied = reply.await.ok();
            if let Some(me) = me.upgrade() {
                me.full_page_done(&tab, attempt, consent, copied);
            }
        });
    }

    fn full_page_done(
        &self,
        tab: &TabId,
        attempt: u64,
        consent: crate::counted::Token,
        copied: Option<CapturedImage>,
    ) {
        let Some((window, finished)) = self.bridge.lock().capture.pages.finish(tab, attempt) else {
            return;
        };
        for toast in finished.dismiss {
            let _ = self.dispatch_quietly(Action::DismissToast {
                window: window.clone(),
                id: toast,
            });
        }
        let note = still_coming_note(finished.still_coming);
        let (message, symbol, save, field) = match copied {
            Some(image) => {
                let size = format!("{} × {}", image.width, image.height);
                let detail = note
                    .as_ref()
                    .map_or(size.clone(), |note| format!("{size} · {note}"));
                let save = self.keep_capture(&window, tab, image.png);
                (
                    format!("{}\n{detail}", super::COPIED),
                    super::COPIED_SYMBOL,
                    save,
                    OF_PAGES,
                )
            }
            None => {
                let message = match &note {
                    Some(note) => format!("{}\n{}", super::NOT_CAPTURED, capitalized(note)),
                    None => super::NOT_CAPTURED.to_owned(),
                };
                (message, super::FAILED_SYMBOL, None, super::FAILED)
            }
        };
        ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
        if finished.still_coming > 0 {
            let toast = self.capture_sticky_toast(&window, message, symbol, save);
            self.bridge.lock().capture.pages.note_sticky(&window, toast);
        } else {
            self.capture_toast(&window, message, symbol, save);
        }
    }

    pub(crate) fn drop_full_page(&self, tab: &TabId) {
        let Some((window, finished)) = self.bridge.lock().capture.pages.drop_tab(tab) else {
            return;
        };
        ardia_telemetry::counts::count(super::CANCELLED);
        for toast in finished.dismiss {
            let _ = self.dispatch_quietly(Action::DismissToast {
                window: window.clone(),
                id: toast,
            });
        }
    }

    pub(crate) fn capture_sticky_toast(
        &self,
        window: &WindowId,
        message: String,
        symbol: &str,
        action: Option<String>,
    ) -> u64 {
        let now = ardia_state::store::now_ms();
        let mut toast =
            ardia_ui::popovers::toast::toast(message, ToastKind::Info, action.as_deref(), now);
        toast.icon = Some(symbol.to_owned());
        toast.expires_at = None;
        let id = toast.id;
        let _ = self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast,
        });
        id
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> TabId {
        TabId::new(id)
    }

    fn window() -> WindowId {
        WindowId::new("w1")
    }

    #[test]
    fn one_run_per_tab_and_only_the_first_in_a_window_shows_progress() {
        let mut pages = FullPages::default();
        let (first, shows) = pages.begin(&tab("a"), &window()).unwrap();
        assert!(shows);
        pages.note_sticky(&window(), 10);
        assert!(pages.begin(&tab("a"), &window()).is_none());
        let (_, shows) = pages.begin(&tab("b"), &window()).unwrap();
        assert!(!shows);
        let (_, finished) = pages.finish(&tab("a"), first).unwrap();
        assert_eq!(finished.still_coming, 1);
        assert!(finished.dismiss.is_empty());
    }

    #[test]
    fn the_last_result_in_a_window_dismisses_every_sticky_toast() {
        let mut pages = FullPages::default();
        let (a, _) = pages.begin(&tab("a"), &window()).unwrap();
        pages.note_sticky(&window(), 10);
        let (b, _) = pages.begin(&tab("b"), &window()).unwrap();
        pages.finish(&tab("a"), a).unwrap();
        pages.note_sticky(&window(), 11);
        let (_, finished) = pages.finish(&tab("b"), b).unwrap();
        assert_eq!(finished.still_coming, 0);
        assert_eq!(finished.dismiss, vec![10, 11]);
    }

    #[test]
    fn a_dropped_run_never_finishes_again() {
        let mut pages = FullPages::default();
        let (a, _) = pages.begin(&tab("a"), &window()).unwrap();
        assert!(pages.drop_tab(&tab("a")).is_some());
        assert!(pages.finish(&tab("a"), a).is_none());
        assert!(!pages.is_running(&tab("a")));
    }

    #[test]
    fn a_tall_page_is_scaled_down_to_fit_but_not_below_one_pixel_per_css_pixel() {
        let metrics = json!({ "cssContentSize": { "width": 900.0, "height": 3000.0 }, "contentSize": { "width": 1800.0, "height": 6000.0 } });
        let (params, backing) = screenshot_params(&metrics).unwrap();
        assert_eq!(backing, 2.0);
        assert_eq!(params["clip"]["scale"], 1.0);
        assert_eq!(params["clip"]["height"], 3000.0);
        let tall = json!({ "cssContentSize": { "width": 900.0, "height": 9430.0 }, "contentSize": { "width": 1800.0 } });
        let (params, _) = screenshot_params(&tall).unwrap();
        let scale = params["clip"]["scale"].as_f64().unwrap();
        assert!((scale - 16_384.0 / (9430.0 * 2.0)).abs() < 1e-9);
        let huge = json!({ "cssContentSize": { "width": 900.0, "height": 40_000.0 }, "contentSize": { "width": 1800.0 } });
        let (params, _) = screenshot_params(&huge).unwrap();
        assert_eq!(params["clip"]["scale"], 0.5);
        assert_eq!(params["clip"]["height"], 16_384.0);
        assert!(
            screenshot_params(&json!({ "cssContentSize": { "width": 0.0, "height": 10.0 } }))
                .is_none()
        );
    }

    #[test]
    fn the_note_counts_the_pages_still_coming() {
        assert_eq!(still_coming_note(0), None);
        assert_eq!(still_coming_note(1).unwrap(), "capturing 1 more page…");
        assert_eq!(still_coming_note(2).unwrap(), "capturing 2 more pages…");
        assert_eq!(
            capitalized("capturing 1 more page…"),
            "Capturing 1 more page…"
        );
    }
}
