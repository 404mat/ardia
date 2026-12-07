use std::cell::RefCell;
use std::collections::BTreeMap;

use objc2::rc::{Retained, Weak};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_foundation::NSString;
use objc2_web_kit::{
    WKContentWorld, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
};

use crate::plugins::v3::scripts::WebKitScript;

#[derive(Default)]
struct Registry {
    controllers: Vec<Weak<WKUserContentController>>,
    owners: BTreeMap<String, Vec<Retained<WKUserScript>>>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

pub fn world_name(owner: &str) -> String {
    format!("ardia-{owner}")
}

fn made(mtm: MainThreadMarker, owner: &str, script: &WebKitScript) -> Retained<WKUserScript> {
    let world = if script.main_world {
        unsafe { WKContentWorld::pageWorld(mtm) }
    } else {
        unsafe { WKContentWorld::worldWithName(&NSString::from_str(&world_name(owner)), mtm) }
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

pub fn attach(controller: &WKUserContentController) {
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        registry.controllers.retain(|known| known.load().is_some());
        if registry
            .controllers
            .iter()
            .any(|known| known.load().is_some_and(|known| &*known == controller))
        {
            return;
        }
        registry.controllers.push(Weak::from(controller));
        for scripts in registry.owners.values() {
            for script in scripts {
                unsafe { controller.addUserScript(script) };
            }
        }
    });
}

pub fn set(owner: &str, scripts: Vec<WebKitScript>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let added: Vec<Retained<WKUserScript>> = scripts
        .iter()
        .map(|script| made(mtm, owner, script))
        .collect();
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let gone = if added.is_empty() {
            registry.owners.remove(owner)
        } else {
            registry.owners.insert(owner.to_owned(), added.clone())
        }
        .unwrap_or_default();
        registry.controllers.retain(|known| known.load().is_some());
        for controller in registry.controllers.iter().filter_map(Weak::load) {
            reinstall(&controller, &gone, &added);
        }
    });
}

pub fn count(owner: &str) -> usize {
    REGISTRY.with(|registry| registry.borrow().owners.get(owner).map_or(0, Vec::len))
}
