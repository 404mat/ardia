use super::page_text::safe_download_name;

pub const WEB_ARCHIVE_EXTENSION: &str = "webarchive";
pub const VIDEO_FRAME_NAME: &str = "Video Frame";
pub const SAVING_SUFFIX: &str = ".ardia-saving";
const MAX_NAME_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorPanel {
    Show,
    Toggle,
    Inspect,
    Console,
}

pub fn saves_page(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "file"
        )
    })
}

pub fn page_file_name(title: &str, url: &str) -> String {
    let named = Some(title.trim())
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            url::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
        })
        .unwrap_or_else(|| "Untitled".into());
    let stem = safe_download_name(&named);
    let mut budget = MAX_NAME_BYTES - WEB_ARCHIVE_EXTENSION.len() - 1;
    while !stem.is_char_boundary(budget.min(stem.len())) {
        budget -= 1;
    }
    format!(
        "{}.{WEB_ARCHIVE_EXTENSION}",
        &stem[..budget.min(stem.len())]
    )
}

pub fn video_frame_name(media: Option<&str>) -> String {
    crate::context_menu_share::named_after(media, VIDEO_FRAME_NAME, "png")
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use ardia_state::TabId;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSData, NSError, NSRect, NSString, NSURL};
    use objc2_web_kit::WKWebView;

    use super::{InspectorPanel, SAVING_SUFFIX};
    use crate::webkit::{downloads, page};

    const SELECT_AFTER_SHOWING: Duration = Duration::from_millis(500);

    fn background() -> bool {
        std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| !v.is_empty() && v != "0")
    }

    fn responds(object: &AnyObject, selector: Sel) -> bool {
        unsafe { msg_send![object, respondsToSelector: selector] }
    }

    pub fn print_web(web: &WKWebView) -> bool {
        if background() {
            log::info!("[webkit] print panel (background mode, not shown)");
            return true;
        }
        unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            let operation: Option<Retained<AnyObject>> =
                msg_send![web, printOperationWithPrintInfo: &*info];
            let Some(operation) = operation else {
                log::info!("[webkit] the page has nothing to print yet");
                return false;
            };
            let view: Option<Retained<AnyObject>> = msg_send![&*operation, view];
            let bounds: NSRect = msg_send![web, bounds];
            if let Some(view) = view {
                let _: () = msg_send![&*view, setFrame: bounds];
            }
            let window: Option<Retained<AnyObject>> = msg_send![web, window];
            match window {
                Some(window) => {
                    let _: () = msg_send![
                        &*operation,
                        runOperationModalForWindow: &*window,
                        delegate: Option::<&AnyObject>::None,
                        didRunSelector: Option::<Sel>::None,
                        contextInfo: std::ptr::null_mut::<c_void>()
                    ];
                }
                None => {
                    let _: bool = msg_send![&*operation, runOperation];
                }
            }
        }
        true
    }

    pub fn print(tab: &TabId) -> bool {
        page::web_of(tab).is_some_and(|web| print_web(&web))
    }

    #[derive(Clone, Copy)]
    enum Verb {
        Show,
        Close,
        ShowConsole,
        ToggleElementSelection,
    }

    fn inspector_of(tab: &TabId) -> Option<Retained<AnyObject>> {
        let web = page::web_of(tab)?;
        if !responds(&web, sel!(_inspector)) {
            return None;
        }
        unsafe { msg_send![&*web, _inspector] }
    }

    fn is_visible(inspector: &AnyObject) -> bool {
        responds(inspector, sel!(isVisible)) && unsafe { msg_send![inspector, isVisible] }
    }

    fn is_selecting(inspector: &AnyObject) -> bool {
        responds(inspector, sel!(isElementSelectionActive))
            && unsafe { msg_send![inspector, isElementSelectionActive] }
    }

    fn send(inspector: &AnyObject, verb: Verb) {
        let selector = match verb {
            Verb::Show => sel!(show),
            Verb::Close => sel!(close),
            Verb::ShowConsole => sel!(showConsole),
            Verb::ToggleElementSelection => sel!(toggleElementSelection),
        };
        if !responds(inspector, selector) {
            return;
        }
        unsafe {
            match verb {
                Verb::Show => msg_send![inspector, show],
                Verb::Close => msg_send![inspector, close],
                Verb::ShowConsole => msg_send![inspector, showConsole],
                Verb::ToggleElementSelection => msg_send![inspector, toggleElementSelection],
            }
        }
    }

    fn select_element(tab: &TabId) {
        if let Some(inspector) = inspector_of(tab)
            && is_visible(&inspector)
            && !is_selecting(&inspector)
        {
            send(&inspector, Verb::ToggleElementSelection);
        }
    }

    pub fn show_inspector(tab: &TabId, panel: InspectorPanel) -> bool {
        let Some(web) = page::web_of(tab) else {
            return false;
        };
        unsafe {
            let preferences = web.configuration().preferences();
            if responds(&preferences, sel!(_setDeveloperExtrasEnabled:)) {
                let _: () = msg_send![&*preferences, _setDeveloperExtrasEnabled: true];
            }
        }
        let Some(inspector) = inspector_of(tab) else {
            log::info!("[webkit] Web Inspector isn't available");
            return false;
        };
        let visible = is_visible(&inspector);
        let closing = panel == InspectorPanel::Toggle && visible;
        if !closing {
            crate::webkit::telemetry::note_webkit_count("devTools");
        }
        if background() {
            log::info!("[webkit] Web Inspector (background mode, not shown): {panel:?}");
            return true;
        }
        match panel {
            _ if closing => send(&inspector, Verb::Close),
            InspectorPanel::Console => send(&inspector, Verb::ShowConsole),
            InspectorPanel::Inspect => {
                send(&inspector, Verb::Show);
                if visible {
                    select_element(tab);
                } else {
                    let tab = tab.clone();
                    crate::counted::main_queue::later_under(
                        crate::counted::token(),
                        SELECT_AFTER_SHOWING,
                        move || select_element(&tab),
                    );
                }
            }
            InspectorPanel::Show | InspectorPanel::Toggle => send(&inspector, Verb::Show),
        }
        true
    }

    pub fn web_archive(tab: &TabId, done: Box<dyn FnOnce(Option<Vec<u8>>)>) -> bool {
        let Some(web) = page::web_of(tab) else {
            return false;
        };
        let done = RefCell::new(Some(done));
        let carried = crate::counted::carried();
        let block = RcBlock::new(move |data: *mut NSData, _error: *mut NSError| {
            let _counting = carried.enter();
            let bytes = unsafe { data.as_ref() }.map(|data| data.to_vec());
            if let Some(done) = done.borrow_mut().take() {
                done(bytes);
            }
        });
        unsafe {
            let _: () = msg_send![&*web, createWebArchiveDataWithCompletionHandler: &*block];
        }
        true
    }

    fn write_file(
        bytes: &[u8],
        target: &Path,
        replacing: Option<downloads::FileIdentity>,
        source: Option<&str>,
    ) -> bool {
        let Some(folder) = target.parent() else {
            return false;
        };
        let staged = folder.join(format!(".{}{SAVING_SUFFIX}", uuid::Uuid::new_v4()));
        if std::fs::write(&staged, bytes).is_err() {
            let _ = std::fs::remove_file(&staged);
            return false;
        }
        downloads::mark_downloaded(&staged, source.unwrap_or_default(), None, source.is_none());
        let placed = downloads::place_checked(&staged, target, replacing, || {}, || {}).is_some();
        if !placed {
            let _ = std::fs::remove_file(&staged);
        }
        placed
    }

    pub fn save(
        tab: &TabId,
        folder: PathBuf,
        name: String,
        bytes: Vec<u8>,
        source: Option<String>,
        saved: Box<dyn FnOnce(bool)>,
    ) {
        if background() {
            log::info!("[webkit] save panel (background mode, not shown): {name}");
            saved(write_file(
                &bytes,
                &folder.join(&name),
                None,
                source.as_deref(),
            ));
            return;
        }
        let window: Option<Retained<AnyObject>> =
            page::web_of(tab).and_then(|web| unsafe { msg_send![&*web, window] });
        let Some(window) = window else {
            log::info!("[webkit] the page left its window before it could be saved");
            saved(false);
            return;
        };
        unsafe {
            let panel: Retained<AnyObject> = msg_send![class!(NSSavePanel), savePanel];
            let directory = NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
            let _: () = msg_send![&*panel, setDirectoryURL: &*directory];
            let _: () = msg_send![&*panel, setNameFieldStringValue: &*NSString::from_str(&name)];
            let _: () = msg_send![&*panel, setCanCreateDirectories: true];
            let keep = panel.clone();
            let saved = RefCell::new(Some(saved));
            let carried = crate::counted::carried();
            let block = RcBlock::new(move |response: isize| {
                let _counting = carried.enter();
                let Some(saved) = saved.borrow_mut().take() else {
                    return;
                };
                if response != 1 {
                    return;
                }
                let url: Option<Retained<NSURL>> = msg_send![&*keep, URL];
                let target = url
                    .and_then(|url| url.path())
                    .map(|p| PathBuf::from(p.to_string()));
                saved(target.is_some_and(|target| {
                    let replacing = downloads::identity(&target);
                    write_file(&bytes, &target, replacing, source.as_deref())
                }));
            });
            let _: () = msg_send![
                &*panel,
                beginSheetModalForWindow: &*window,
                completionHandler: &*block
            ];
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::{print, print_web, save, show_inspector, web_archive};

#[cfg(not(target_os = "macos"))]
pub fn print(_: &ardia_state::TabId) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn show_inspector(_: &ardia_state::TabId, _: InspectorPanel) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn web_archive(_: &ardia_state::TabId, _: Box<dyn FnOnce(Option<Vec<u8>>)>) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn save(
    _: &ardia_state::TabId,
    _: std::path::PathBuf,
    _: String,
    _: Vec<u8>,
    _: Option<String>,
    saved: Box<dyn FnOnce(bool)>,
) {
    saved(false);
}
