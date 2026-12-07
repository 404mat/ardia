use std::cell::RefCell;
use std::collections::BTreeMap;

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::NSString;
use objc2_web_kit::{
    WKContentWorld, WKScriptMessage, WKScriptMessageHandlerWithReply, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use serde_json::Value;

use crate::plugins::v3::scripts::WebKitScript;
use crate::plugins::v3::webkit_bridge::{
    self, Answer as Outcome, HANDLER_NAME, Inbound, MAX_PENDING, STOPPED, WebKitPlan, admits,
    world_name,
};
use crate::webkit::answer::Answer;

type Reply = Answer<Result<String, String>>;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiPluginScriptBridge"]
    pub struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    unsafe impl WKScriptMessageHandlerWithReply for Handler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        unsafe fn received(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
            reply: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
        ) {
            received(message, reply);
        }
    }
);

impl Handler {
    fn create(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

struct Controller {
    weak: Weak<WKUserContentController>,
    private: bool,
    bridged: Vec<String>,
}

struct Owner {
    scripts: Vec<Retained<WKUserScript>>,
    styles: Vec<WebKitScript>,
    allow_private: bool,
    inbound: Option<Inbound>,
}

#[derive(Default)]
struct Registry {
    controllers: Vec<Controller>,
    views: Vec<Weak<WKWebView>>,
    owners: BTreeMap<String, Owner>,
    pending: BTreeMap<u64, (String, Reply)>,
    next: u64,
    handler: Option<Retained<Handler>>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

fn world(mtm: MainThreadMarker, owner: &str) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&NSString::from_str(&world_name(owner)), mtm) }
}

fn made(mtm: MainThreadMarker, owner: &str, script: &WebKitScript) -> Retained<WKUserScript> {
    let world = if script.main_world {
        unsafe { WKContentWorld::pageWorld(mtm) }
    } else {
        world(mtm, owner)
    };
    let time = if script.at_start {
        WKUserScriptInjectionTime::AtDocumentStart
    } else {
        WKUserScriptInjectionTime::AtDocumentEnd
    };
    unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(&script.source),
            time,
            !script.all_frames,
            &world,
        )
    }
}

fn reinstall(
    controller: &WKUserContentController,
    gone: &[Retained<WKUserScript>],
    added: &[Retained<WKUserScript>],
) {
    let current = unsafe { controller.userScripts() };
    let kept: Vec<Retained<WKUserScript>> = current
        .iter()
        .filter(|script| {
            !gone
                .iter()
                .any(|old| Retained::as_ptr(old) == Retained::as_ptr(script))
        })
        .collect();
    unsafe { controller.removeAllUserScripts() };
    for script in kept.iter().chain(added) {
        unsafe { controller.addUserScript(script) };
    }
}

fn bridge_on(
    controller: &WKUserContentController,
    handler: &Handler,
    mtm: MainThreadMarker,
    owner: &str,
) {
    unsafe {
        controller.addScriptMessageHandlerWithReply_contentWorld_name(
            ProtocolObject::from_ref(handler),
            &world(mtm, owner),
            &NSString::from_str(HANDLER_NAME),
        )
    };
}

fn bridge_off(controller: &WKUserContentController, mtm: MainThreadMarker, owner: &str) {
    unsafe {
        controller.removeScriptMessageHandlerForName_contentWorld(
            &NSString::from_str(HANDLER_NAME),
            &world(mtm, owner),
        )
    };
}

pub fn attach(controller: &WKUserContentController, private: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        registry
            .controllers
            .retain(|known| known.weak.load().is_some());
        if registry
            .controllers
            .iter()
            .any(|known| known.weak.load().is_some_and(|known| &*known == controller))
        {
            return;
        }
        let mut bridged = Vec::new();
        let handler = registry.handler.clone();
        for (owner, entry) in &registry.owners {
            if !admits(private, entry.allow_private) {
                continue;
            }
            for script in &entry.scripts {
                unsafe { controller.addUserScript(script) };
            }
            if let (Some(_), Some(handler)) = (&entry.inbound, &handler) {
                bridge_on(controller, handler, mtm, owner);
                bridged.push(owner.clone());
            }
        }
        registry.controllers.push(Controller {
            weak: Weak::from(controller),
            private,
            bridged,
        });
    });
}

pub fn attach_view(web: &WKWebView) {
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        registry.views.retain(|known| known.load().is_some());
        if !registry
            .views
            .iter()
            .any(|known| known.load().is_some_and(|known| &*known == web))
        {
            registry.views.push(Weak::from(web));
        }
    });
}

fn live_views(registry: &Registry, allow_private: bool) -> Vec<(Retained<WKWebView>, bool)> {
    registry
        .views
        .iter()
        .filter_map(Weak::load)
        .filter_map(|web| {
            let controller = unsafe { web.configuration().userContentController() };
            let private = registry
                .controllers
                .iter()
                .find(|known| known.weak.load().is_some_and(|known| known == controller))?
                .private;
            Some((web, admits(private, allow_private)))
        })
        .collect()
}

fn evaluate(mtm: MainThreadMarker, web: &WKWebView, owner: &str, js: &str) {
    unsafe {
        web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(js),
            None,
            &world(mtm, owner),
            None,
        )
    };
}

pub fn set(owner: &str, plan: WebKitPlan) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let added: Vec<Retained<WKUserScript>> = plan
        .scripts
        .iter()
        .map(|script| made(mtm, owner, script))
        .collect();
    let styles: Vec<WebKitScript> = plan
        .scripts
        .iter()
        .filter(|script| script.style)
        .cloned()
        .collect();
    let cleared = plan.scripts.is_empty() && plan.inbound.is_none();
    let (dropped, restyle) = REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let old = if cleared {
            registry.owners.remove(owner)
        } else {
            registry.owners.insert(
                owner.to_owned(),
                Owner {
                    scripts: added.clone(),
                    styles: styles.clone(),
                    allow_private: plan.allow_private,
                    inbound: plan.inbound.clone(),
                },
            )
        };
        let had_styles = old.as_ref().is_some_and(|old| !old.styles.is_empty());
        let gone = old.map(|old| old.scripts).unwrap_or_default();
        let handler = match plan.inbound {
            Some(_) => Some(
                registry
                    .handler
                    .get_or_insert_with(|| Handler::create(mtm))
                    .clone(),
            ),
            None => None,
        };
        registry
            .controllers
            .retain(|known| known.weak.load().is_some());
        for entry in &mut registry.controllers {
            let Some(controller) = entry.weak.load() else {
                continue;
            };
            let admitted = !cleared && admits(entry.private, plan.allow_private);
            reinstall(&controller, &gone, if admitted { &added } else { &[] });
            let has = entry.bridged.iter().any(|known| known == owner);
            match (&handler, admitted, has) {
                (Some(handler), true, false) => {
                    bridge_on(&controller, handler, mtm, owner);
                    entry.bridged.push(owner.to_owned());
                }
                (None, _, true) | (_, false, true) => {
                    bridge_off(&controller, mtm, owner);
                    entry.bridged.retain(|known| known != owner);
                }
                _ => {}
            }
        }
        let dropped: Vec<Reply> = if handler.is_none() {
            let ids: Vec<u64> = registry
                .pending
                .iter()
                .filter(|(_, (known, _))| known == owner)
                .map(|(id, _)| *id)
                .collect();
            ids.iter()
                .filter_map(|id| registry.pending.remove(id))
                .map(|(_, reply)| reply)
                .collect()
        } else {
            Vec::new()
        };
        let restyle = if had_styles || !styles.is_empty() {
            live_views(&registry, plan.allow_private)
        } else {
            Vec::new()
        };
        (dropped, restyle)
    });
    drop(dropped);
    for (web, admitted) in restyle {
        let shown: &[WebKitScript] = if admitted && !cleared { &styles } else { &[] };
        evaluate(
            mtm,
            &web,
            owner,
            &webkit_bridge::style_sync_js(owner, shown),
        );
    }
}

fn give(
    reply: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
    outcome: Result<String, String>,
) {
    match outcome {
        Ok(text) => {
            let text = NSString::from_str(&text);
            reply.call((
                Retained::as_ptr(&text) as *mut AnyObject,
                std::ptr::null_mut(),
            ));
        }
        Err(problem) => {
            let problem = NSString::from_str(&problem);
            reply.call((
                std::ptr::null_mut(),
                Retained::as_ptr(&problem) as *mut NSString,
            ));
        }
    }
}

fn received(
    message: &WKScriptMessage,
    reply: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
) {
    let name = unsafe { message.world().name() }
        .map(|name| name.to_string())
        .unwrap_or_default();
    let body = unsafe { message.body() };
    let text = body.downcast_ref::<NSString>().map(|text| text.to_string());
    let Some(owner) = webkit_bridge::owner_of_world(&name).map(str::to_owned) else {
        return give(reply, Err("this world has no plugin bridge".into()));
    };
    let frame = match text.as_deref().map(webkit_bridge::page_frame) {
        Some(Ok(frame)) => frame,
        Some(Err(problem)) => return give(reply, Err(problem)),
        None => return give(reply, Err("a bridge message must be text".into())),
    };
    let kept = reply.copy();
    let routed = REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let inbound = registry
            .owners
            .get(&owner)
            .and_then(|entry| entry.inbound.clone())
            .ok_or_else(|| STOPPED.to_owned())?;
        if !frame.request {
            return Ok((inbound, None));
        }
        let waiting = registry
            .pending
            .values()
            .filter(|(known, _)| *known == owner)
            .count();
        if waiting >= MAX_PENDING {
            return Err(format!(
                "at most {MAX_PENDING} requests can wait for the plugin"
            ));
        }
        registry.next += 1;
        let id = registry.next;
        let answer = Answer::new(Err(STOPPED.to_owned()), move |outcome| give(&kept, outcome));
        registry.pending.insert(id, (owner.clone(), answer));
        Ok((inbound, Some(id)))
    });
    match routed {
        Err(problem) => give(reply, Err(problem)),
        Ok((inbound, None)) => {
            inbound(frame.to_bridge(None));
            give(reply, Ok("null".into()));
        }
        Ok((inbound, Some(id))) => inbound(frame.to_bridge(Some(id))),
    }
}

pub fn bridge_frame(owner: &str, frame: &Value) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if let Some((id, outcome)) = webkit_bridge::response_of(frame) {
        let waiting = REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            let ours = registry
                .pending
                .get(&id)
                .is_some_and(|(known, _)| known == owner);
            ours.then(|| registry.pending.remove(&id))
                .flatten()
                .map(|(_, reply)| reply)
        });
        if let Some(waiting) = waiting {
            waiting.give(match outcome {
                Outcome::Ok(text) => Ok(text),
                Outcome::Err(problem) => Err(problem),
            });
        }
        return;
    }
    if frame.get("type").and_then(Value::as_str) != Some("message") {
        return;
    }
    let targets = REGISTRY.with(|registry| {
        let registry = registry.borrow();
        match registry.owners.get(owner) {
            Some(entry) if entry.inbound.is_some() => live_views(&registry, entry.allow_private),
            _ => Vec::new(),
        }
    });
    let js = webkit_bridge::deliver_js(frame);
    for (web, admitted) in targets {
        if admitted {
            evaluate(mtm, &web, owner, &js);
        }
    }
}
