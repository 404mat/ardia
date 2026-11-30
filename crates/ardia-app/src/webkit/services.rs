use std::time::Duration;

use ardia_state::TabId;
use serde_json::Value;

use super::WebKitEvent;
use crate::coordinator::AppCoordinator;

pub const WORLD_SCRIPT: &str = include_str!("../../assets/webkit/world.js");
pub const PAGE_MEDIA_SCRIPT: &str = include_str!("../../assets/webkit/page_media.js");
pub const LOGINS_SCRIPT: &str = include_str!("../../assets/webkit/logins.js");
pub const AUTOFILL_SCRIPT: &str = include_str!("../../assets/webkit/autofill.js");
pub const NOTIFY_WORLD_SCRIPT: &str = include_str!("../../assets/webkit/notify_world.js");
pub const NOTIFY_PAGE_SCRIPT: &str = include_str!("../../assets/webkit/notify_page.js");
pub const AUTOFILL_HANDLER: &str = "ardiaAutofill";
pub const MAX_MESSAGE: usize = 64 << 10;
pub const FRAMES_PER_TAB: usize = 64;

#[derive(Default)]
pub struct FrameOrder {
    order: std::collections::HashMap<TabId, std::collections::VecDeque<String>>,
}

impl FrameOrder {
    pub fn note(&mut self, tab: &TabId, key: &str) -> Option<String> {
        let keys = self.order.entry(tab.clone()).or_default();
        if let Some(at) = keys.iter().position(|k| k == key) {
            keys.remove(at);
        }
        keys.push_back(key.to_owned());
        if keys.len() > FRAMES_PER_TAB {
            keys.pop_front()
        } else {
            None
        }
    }

    pub fn forget(&mut self, tab: &TabId) {
        self.order.remove(tab);
    }

    pub fn retain(&mut self, keep: impl Fn(&TabId) -> bool) {
        self.order.retain(|tab, _| keep(tab));
    }
}

pub const OWNED_KINDS: &[&str] = &[
    "nowPlaying",
    "media",
    "pip",
    "loginField",
    "loginSubmit",
    "notification",
    "mediaFault",
    "field",
    "submit",
];

#[derive(Clone, Debug, PartialEq)]
pub struct PageMessage {
    pub kind: String,
    pub data: Value,
    pub frame: String,
    pub main_frame: bool,
    pub origin: Option<String>,
    pub autofill: bool,
}

pub fn parse_body(body: &Value) -> Option<(String, Value, String)> {
    let kind = body.get("kind")?.as_str()?.to_owned();
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    let frame = body
        .get("frame")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Some((kind, data, frame))
}

pub fn origin_of(protocol: &str, host: &str, port: isize) -> Option<String> {
    let scheme = protocol.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") || host.is_empty() {
        return None;
    }
    let default = if scheme == "https" { 443 } else { 80 };
    let host = host.to_ascii_lowercase();
    Some(if port > 0 && port != default {
        format!("{scheme}://{host}:{port}")
    } else {
        format!("{scheme}://{host}")
    })
}

pub fn url_origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let port = parsed.port().map_or(0, |port| port as isize);
    origin_of(parsed.scheme(), parsed.host_str()?, port)
}

/// The reason and host to count from a `mediaFault` message: a reason the
/// app lists, sent by a frame on https from a site on the streaming list.
/// Anything else is refused, so a page can't make the app count its own text.
fn media_fault_of(data: &Value, origin: Option<&str>) -> Option<(String, String)> {
    let reason = data.get("reason")?.as_str()?;
    if !crate::webkit::telemetry::media_fault_reasons()
        .iter()
        .any(|known| known == reason)
    {
        return None;
    }
    let origin = origin?;
    if !ardia_state::engines::protected_video_site(origin) {
        return None;
    }
    let host = url::Url::parse(origin)
        .ok()?
        .host_str()?
        .to_ascii_lowercase();
    Some((reason.to_owned(), host))
}

pub fn js_string(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

pub fn later(
    coordinator: &AppCoordinator,
    delay: Duration,
    job: impl FnOnce(&AppCoordinator) + Send + 'static,
) {
    coordinator.later_under("ardia-webkit-services", crate::counted::token(), delay, job);
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{NSError, NSString};
    use objc2_web_kit::{
        WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler,
        WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    };

    use super::*;

    thread_local! {
        static FRAMES: RefCell<HashMap<(TabId, String), Retained<WKFrameInfo>>> = RefCell::new(HashMap::new());
        static FRAME_ORDER: RefCell<FrameOrder> = RefCell::new(FrameOrder::default());
        static HANDLER: RefCell<Option<Retained<AutofillHandler>>> = const { RefCell::new(None) };
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "ArdiaGpuiWebKitAutofillHandler"]
        pub struct AutofillHandler;

        unsafe impl NSObjectProtocol for AutofillHandler {}

        unsafe impl WKScriptMessageHandler for AutofillHandler {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            unsafe fn received(
                &self,
                _controller: &WKUserContentController,
                message: &WKScriptMessage,
            ) {
                forward(message, true);
            }
        }
    );

    fn handler(mtm: MainThreadMarker) -> Retained<AutofillHandler> {
        HANDLER.with(|slot| {
            slot.borrow_mut()
                .get_or_insert_with(|| unsafe { msg_send![AutofillHandler::alloc(mtm), init] })
                .clone()
        })
    }

    fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
        unsafe { WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm) }
    }

    fn add(
        controller: &WKUserContentController,
        source: &str,
        start: bool,
        main_only: bool,
        world: &WKContentWorld,
        mtm: MainThreadMarker,
    ) {
        unsafe {
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(mtm),
                &NSString::from_str(source),
                if start {
                    WKUserScriptInjectionTime::AtDocumentStart
                } else {
                    WKUserScriptInjectionTime::AtDocumentEnd
                },
                main_only,
                world,
            );
            controller.addUserScript(&script);
        }
    }

    pub fn install(controller: &WKUserContentController) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let ardia = world(mtm);
        let page = unsafe { WKContentWorld::pageWorld(mtm) };
        add(controller, WORLD_SCRIPT, true, false, &ardia, mtm);
        add(controller, PAGE_MEDIA_SCRIPT, true, false, &page, mtm);
        add(controller, LOGINS_SCRIPT, false, true, &ardia, mtm);
        add(controller, AUTOFILL_SCRIPT, false, false, &ardia, mtm);
        add(controller, NOTIFY_WORLD_SCRIPT, true, true, &ardia, mtm);
        add(controller, NOTIFY_PAGE_SCRIPT, true, true, &page, mtm);
        unsafe {
            controller.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*handler(mtm)),
                &ardia,
                &NSString::from_str(AUTOFILL_HANDLER),
            );
        }
    }

    fn json_of(body: &AnyObject) -> Option<Value> {
        if let Some(text) = body.downcast_ref::<NSString>() {
            let text = text.to_string();
            if text.len() > MAX_MESSAGE {
                return None;
            }
            return serde_json::from_str(&text).ok();
        }
        let serializer = objc2::runtime::AnyClass::get(c"NSJSONSerialization")?;
        unsafe {
            let valid: bool = msg_send![serializer, isValidJSONObject: body];
            if !valid {
                return None;
            }
            let data: Option<Retained<AnyObject>> = msg_send![
                serializer,
                dataWithJSONObject: body,
                options: 0usize,
                error: std::ptr::null_mut::<*mut NSError>()
            ];
            let data = data?;
            let length: usize = msg_send![&*data, length];
            if length > MAX_MESSAGE {
                return None;
            }
            let bytes: *const std::ffi::c_void = msg_send![&*data, bytes];
            if bytes.is_null() {
                return None;
            }
            serde_json::from_slice(std::slice::from_raw_parts(bytes.cast::<u8>(), length)).ok()
        }
    }

    fn frame_origin(frame: &WKFrameInfo) -> Option<String> {
        unsafe {
            let origin = frame.securityOrigin();
            super::origin_of(
                &origin.protocol().to_string(),
                &origin.host().to_string(),
                origin.port(),
            )
        }
    }

    fn forward(message: &WKScriptMessage, autofill: bool) -> bool {
        let Some(web) = (unsafe { message.webView() }) else {
            return false;
        };
        let body = unsafe { message.body() };
        let Some(value) = json_of(&body) else {
            return autofill;
        };
        let Some((kind, data, frame)) = parse_body(&value) else {
            return autofill;
        };
        if !autofill && !OWNED_KINDS.contains(&kind.as_str()) {
            return false;
        }
        let Some((tab, sink)) = crate::webkit::page::owner_of(&web) else {
            return true;
        };
        let info = unsafe { message.frameInfo() };
        let main_frame = unsafe { info.isMainFrame() };
        let key = if autofill {
            data.get("token")
                .and_then(Value::as_str)
                .map(|t| format!("autofill:{t}"))
                .unwrap_or_default()
        } else {
            frame.clone()
        };
        if !key.is_empty() {
            FRAMES.with(|frames| {
                let mut frames = frames.borrow_mut();
                if frames.len() > 512 {
                    frames.retain(|(owner, _), _| crate::webkit::page::has(owner));
                    FRAME_ORDER.with(|order| order.borrow_mut().retain(crate::webkit::page::has));
                }
                let evicted = FRAME_ORDER.with(|order| order.borrow_mut().note(&tab, &key));
                frames.insert((tab.clone(), key), info.clone());
                if let Some(evicted) = evicted {
                    frames.remove(&(tab.clone(), evicted));
                    ardia_telemetry::counts::count("webkit_frame_records_evicted");
                }
            });
        }
        sink(
            tab,
            WebKitEvent::Message(PageMessage {
                kind,
                data,
                frame,
                main_frame,
                origin: frame_origin(&info),
                autofill,
            }),
        );
        true
    }

    pub fn route(message: &WKScriptMessage) -> bool {
        forward(message, false)
    }

    pub fn forget_frames(tab: &TabId) {
        FRAMES.with(|frames| frames.borrow_mut().retain(|(owner, _), _| owner != tab));
        FRAME_ORDER.with(|order| order.borrow_mut().forget(tab));
    }

    pub fn frame_count(tab: &TabId) -> usize {
        FRAMES.with(|frames| {
            frames
                .borrow()
                .keys()
                .filter(|(owner, _)| owner == tab)
                .count()
        })
    }

    pub fn run(
        tab: &TabId,
        frame: Option<&str>,
        code: &str,
        done: Option<Box<dyn FnOnce(Option<Value>)>>,
    ) {
        let Some(web) = crate::webkit::page::web_of(tab) else {
            if let Some(done) = done {
                done(None);
            }
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let frame = frame.filter(|frame| !frame.is_empty());
        let info = frame.and_then(|frame| {
            FRAMES.with(|frames| {
                frames
                    .borrow()
                    .get(&(tab.clone(), frame.to_owned()))
                    .cloned()
            })
        });
        if frame.is_some() && info.is_none() {
            ardia_telemetry::counts::count("webkit_frame_commands_dropped");
            if let Some(done) = done {
                done(None);
            }
            return;
        }
        let info = info.filter(|info| unsafe { !info.isMainFrame() });
        let slot = std::cell::Cell::new(done);
        let carried = crate::counted::carried();
        let reply = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
            let _counting = carried.enter();
            let Some(done) = slot.take() else {
                return;
            };
            let value = unsafe { value.as_ref() }.and_then(|v| {
                if let Some(text) = v.downcast_ref::<NSString>() {
                    return Some(Value::String(text.to_string()));
                }
                let number: Option<f64> = v
                    .downcast_ref::<objc2_foundation::NSNumber>()
                    .map(|n| n.as_f64());
                number.map(Value::from)
            });
            done(value);
        });
        unsafe {
            web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(code),
                info.as_deref(),
                &world(mtm),
                Some(&reply),
            );
        }
    }

    pub fn web_rect(
        tab: &TabId,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> Option<(Retained<WKWebView>, objc2_foundation::NSRect)> {
        let web = crate::webkit::page::web_of(tab)?;
        let zoom: f64 = unsafe {
            let page: f64 = msg_send![&*web, pageZoom];
            let magnification: f64 = msg_send![&*web, magnification];
            page * magnification
        };
        let rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(x * zoom, y * zoom),
            objc2_foundation::NSSize::new((width * zoom).max(1.0), (height * zoom).max(1.0)),
        );
        Some((web, rect))
    }

    pub fn page_secure(tab: &TabId) -> bool {
        crate::webkit::page::web_of(tab).is_some_and(|web| unsafe {
            let secure: bool = msg_send![&*web, hasOnlySecureContent];
            secure
        })
    }

    pub fn page_url(tab: &TabId) -> Option<String> {
        #[cfg(test)]
        if let Some(url) = crate::race_lab::webkit_page_url(tab) {
            return Some(url);
        }
        let web = crate::webkit::page::web_of(tab)?;
        let url = unsafe { web.URL() }?;
        url.absoluteString().map(|s| s.to_string())
    }

    pub fn page_loading(tab: &TabId) -> bool {
        crate::webkit::page::web_of(tab).is_some_and(|web| unsafe { web.isLoading() })
    }

    pub fn frame_is_secure(tab: &TabId, key: &str) -> bool {
        FRAMES.with(|frames| {
            frames
                .borrow()
                .get(&(tab.clone(), key.to_owned()))
                .is_some_and(|info| unsafe {
                    info.securityOrigin()
                        .protocol()
                        .to_string()
                        .eq_ignore_ascii_case("https")
                })
        })
    }
}

#[cfg(target_os = "macos")]
pub use mac::{
    forget_frames, frame_count, frame_is_secure, install, page_loading, page_secure, page_url,
    route, run, web_rect,
};

#[cfg(not(target_os = "macos"))]
pub fn forget_frames(_: &TabId) {}

#[cfg(not(target_os = "macos"))]
pub fn run(_: &TabId, _: Option<&str>, _: &str, done: Option<Box<dyn FnOnce(Option<Value>)>>) {
    if let Some(done) = done {
        done(None);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn page_url(_: &TabId) -> Option<String> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn page_loading(_: &TabId) -> bool {
    false
}

impl AppCoordinator {
    pub(crate) fn on_webkit_message(&self, tab: &TabId, message: PageMessage) {
        if message.autofill {
            self.webkit_autofill_message(tab, &message);
            return;
        }
        match message.kind.as_str() {
            "nowPlaying" | "media" | "pip" => self.webkit_media_message(tab, &message),
            "loginField" if message.main_frame => self.webkit_login_field(tab, &message),
            "loginSubmit" if message.main_frame => self.webkit_login_submitted(tab, &message),
            "notification" if message.main_frame => self.webkit_notification(tab, &message),
            "mediaFault" => self.webkit_media_fault(tab, &message),
            _ => {}
        }
    }

    /// Counts a protected-media fault a streaming page reports, as the old
    /// Mac app did (`WebKitMediaFaults.event`). Only a count is kept, never
    /// the page's address or any text it sent.
    fn webkit_media_fault(&self, tab: &TabId, message: &PageMessage) {
        let Some((reason, host)) = media_fault_of(&message.data, message.origin.as_deref()) else {
            return;
        };
        let state = self.store().snapshot();
        let page = state.tab(tab.as_str());
        let muted = page.is_some_and(|page| ardia_state::mute::silenced(&state, page));
        let page_host = page
            .map(|page| crate::webkit::content_rules::host_of(&page.url))
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| host.clone());
        let blocker_active = crate::webkit::content_rules::is_filtering()
            && !crate::webkit::content_rules::host_trusted(&page_host);
        crate::webkit::telemetry::note_webkit_media_fault_from(
            &host,
            &reason,
            muted,
            blocker_active,
        );
    }

    pub(crate) fn webkit_services_committed(&self, tab: &TabId) {
        self.webkit_media_committed(tab);
        self.webkit_share_notification_permission(tab);
        self.webkit_logins_committed(tab);
    }

    pub(crate) fn webkit_services_closed(&self, tab: &TabId) {
        forget_frames(tab);
        self.webkit_logins_closed(tab);
        self.webkit_media_closed(tab);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_long_lived_page_keeps_only_its_latest_frames() {
        use super::{FRAMES_PER_TAB, FrameOrder, TabId};
        let tab = TabId::new("frames-tab");
        let other = TabId::new("frames-other");
        let mut order = FrameOrder::default();
        for n in 0..FRAMES_PER_TAB {
            assert_eq!(order.note(&tab, &format!("f{n}")), None);
        }
        assert_eq!(order.note(&tab, "f0"), None);
        assert_eq!(order.note(&tab, "late").as_deref(), Some("f1"));
        assert_eq!(order.note(&other, "f1"), None);
        order.forget(&tab);
        assert_eq!(order.note(&tab, "again"), None);
        order.retain(|t| *t != other);
        assert!(!order.order.contains_key(&other));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_classes_match_their_protocols() {
        use objc2::ClassType as _;
        crate::webkit::native_audit::assert_conforms(
            super::mac::AutofillHandler::class(),
            &[c"WKScriptMessageHandler"],
        );
    }

    use super::*;

    #[test]
    fn origins_drop_default_ports() {
        assert_eq!(
            origin_of("HTTPS", "Example.com", 443).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            origin_of("http", "a.b", 8080).as_deref(),
            Some("http://a.b:8080")
        );
        assert_eq!(origin_of("file", "", 0), None);
        assert_eq!(
            url_origin("https://x.com:443/a?b").as_deref(),
            Some("https://x.com")
        );
    }

    #[test]
    fn bodies_carry_kind_data_and_frame() {
        let body = serde_json::json!({ "kind": "nowPlaying", "data": { "a": 1 }, "frame": "f1" });
        let (kind, data, frame) = parse_body(&body).unwrap();
        assert_eq!(kind, "nowPlaying");
        assert_eq!(data["a"], 1);
        assert_eq!(frame, "f1");
        assert!(parse_body(&serde_json::json!({ "data": 1 })).is_none());
        assert_eq!(js_string("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn scripts_are_bundled() {
        for script in [
            WORLD_SCRIPT,
            PAGE_MEDIA_SCRIPT,
            LOGINS_SCRIPT,
            AUTOFILL_SCRIPT,
            NOTIFY_WORLD_SCRIPT,
            NOTIFY_PAGE_SCRIPT,
        ] {
            assert!(script.trim_start().starts_with("(() =>"));
        }
        assert!(LOGINS_SCRIPT.contains("__ardiaLogins"));
        assert!(AUTOFILL_SCRIPT.contains(AUTOFILL_HANDLER));
    }

    mod media_faults {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::NewTab;
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        use ardia_state::{Action, BrowserState, BrowserStore};
        use serde_json::{Map, Value, json};

        use super::super::*;
        use crate::webkit::telemetry::{set_allowed, take_for};

        const REASON: &str = "eme_fairplay_refused_not_supported";

        fn message(origin: Option<&str>, reason: Value) -> PageMessage {
            PageMessage {
                kind: "mediaFault".into(),
                data: json!({ "reason": reason }),
                frame: "f1".into(),
                main_frame: true,
                origin: origin.map(str::to_owned),
                autofill: false,
            }
        }

        fn coordinator(url: &str) -> (Arc<AppCoordinator>, TabId) {
            let store = Arc::new(BrowserStore::in_memory(
                BrowserState::from_session(
                    SessionData::fresh(LoadOptions::default()),
                    1_795_000_000_000,
                ),
                IdGen::with_launch("w10r"),
            ));
            let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
            let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
            app.dispatch_quietly(Action::OpenLastWindowOrNew);
            let window = app.store().snapshot().window_order[0].clone();
            app.dispatch_quietly(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            });
            let tab = app
                .store()
                .snapshot()
                .tabs
                .values()
                .find(|t| t.url == url)
                .map(|t| t.id.clone())
                .unwrap();
            (app, tab)
        }

        fn faults(taken: &Map<String, Value>) -> Vec<&String> {
            taken
                .keys()
                .filter(|key| key.starts_with("webkit_fault"))
                .collect()
        }

        #[test]
        fn only_a_known_reason_from_an_https_streaming_page_is_taken() {
            let from = |origin: Option<&str>, reason: Value| {
                media_fault_of(&json!({ "reason": reason }), origin)
            };
            assert_eq!(
                from(Some("https://www.canalplus.com"), json!(REASON)),
                Some((REASON.to_owned(), "www.canalplus.com".to_owned()))
            );
            assert_eq!(
                from(Some("https://mycanal.fr:8443"), json!(REASON)),
                Some((REASON.to_owned(), "mycanal.fr".to_owned()))
            );
            assert!(from(Some("https://netflix.com"), json!(REASON)).is_some());
            for refused in [
                from(Some("http://www.canalplus.com"), json!(REASON)),
                from(Some("https://example.com"), json!(REASON)),
                from(Some("https://notcanalplus.com"), json!(REASON)),
                from(Some("https://canalplus.com.example.com"), json!(REASON)),
                from(Some("https://www.canalplus.com"), json!("made_up")),
                from(Some("https://www.canalplus.com"), json!(7)),
                from(Some("https://www.canalplus.com"), Value::Null),
                from(None, json!(REASON)),
                from(Some("not a url"), json!(REASON)),
            ] {
                assert_eq!(refused, None);
            }
            assert_eq!(
                media_fault_of(
                    &json!({ "text": REASON }),
                    Some("https://www.canalplus.com")
                ),
                None
            );
        }

        #[test]
        fn a_canalplus_fault_is_counted_for_its_reason_and_for_canalplus() {
            let _started = crate::telemetry::test_client::start_isolated(true);
            set_allowed(true);
            let take = || take_for(ardia_telemetry::consent_now().as_ref());
            let (app, tab) = coordinator("https://www.canalplus.com/");
            let _ = take();
            app.on_webkit_message(
                &tab,
                message(Some("https://www.canalplus.com"), json!(REASON)),
            );
            app.on_webkit_message(
                &tab,
                message(Some("https://player.mycanal.fr"), json!(REASON)),
            );
            let taken = take();
            assert_eq!(taken[&format!("webkit_fault_{REASON}")], 2);
            assert_eq!(taken["webkit_fault_site_canalplus"], 2);
            assert!(!taken.contains_key("webkit_faults_muted"));
            assert!(!taken.contains_key("webkit_faults_blocker_active"));
            assert!(faults(&take()).is_empty());
            set_allowed(false);
        }

        #[test]
        fn a_muted_tab_is_counted_as_muted() {
            let _started = crate::telemetry::test_client::start_isolated(true);
            set_allowed(true);
            let take = || take_for(ardia_telemetry::consent_now().as_ref());
            let (app, tab) = coordinator("https://www.canalplus.com/");
            app.dispatch_quietly(Action::SetMuted {
                tab: tab.clone(),
                muted: true,
            });
            let _ = take();
            app.on_webkit_message(
                &tab,
                message(Some("https://www.canalplus.com"), json!(REASON)),
            );
            let taken = take();
            assert_eq!(taken["webkit_faults_muted"], 1);
            assert_eq!(taken["webkit_fault_site_canalplus"], 1);
            set_allowed(false);
        }

        #[test]
        fn another_streaming_site_is_counted_for_its_reason_only() {
            let _started = crate::telemetry::test_client::start_isolated(true);
            set_allowed(true);
            let take = || take_for(ardia_telemetry::consent_now().as_ref());
            let (app, tab) = coordinator("https://www.netflix.com/");
            let _ = take();
            app.on_webkit_message(
                &tab,
                message(Some("https://www.netflix.com"), json!(REASON)),
            );
            let taken = take();
            assert_eq!(taken[&format!("webkit_fault_{REASON}")], 1);
            assert!(!taken.contains_key("webkit_fault_site_canalplus"));
            set_allowed(false);
        }

        #[test]
        fn a_refused_report_counts_nothing() {
            let _started = crate::telemetry::test_client::start_isolated(true);
            set_allowed(true);
            let take = || take_for(ardia_telemetry::consent_now().as_ref());
            let (app, tab) = coordinator("https://www.canalplus.com/");
            let _ = take();
            for refused in [
                message(Some("http://www.canalplus.com"), json!(REASON)),
                message(Some("https://example.com"), json!(REASON)),
                message(Some("https://www.canalplus.com"), json!("made_up")),
                message(Some("https://www.canalplus.com"), json!({ "a": 1 })),
                message(None, json!(REASON)),
            ] {
                app.on_webkit_message(&tab, refused);
            }
            assert!(faults(&take()).is_empty());
            set_allowed(false);
        }

        #[test]
        fn nothing_is_counted_without_consent() {
            let _started = crate::telemetry::test_client::start_isolated(true);
            set_allowed(false);
            let (app, tab) = coordinator("https://www.canalplus.com/");
            app.on_webkit_message(
                &tab,
                message(Some("https://www.canalplus.com"), json!(REASON)),
            );
            let taken = take_for(ardia_telemetry::consent_now().as_ref());
            assert!(faults(&taken).is_empty());
        }

        #[test]
        fn the_router_owns_media_fault_messages() {
            assert!(OWNED_KINDS.contains(&"mediaFault"));
        }
    }
}
