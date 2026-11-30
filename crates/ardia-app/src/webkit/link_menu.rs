pub const COPY_LINK_ID: &str = "WKMenuItemIdentifierCopyLink";
pub const COPY_LINK_TITLE: &str = "Copy Link Address";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCopy {
    pub url: String,
    pub removed_tracker: bool,
}

pub fn link_copy(address: &str) -> Option<LinkCopy> {
    if address.is_empty() {
        return None;
    }
    let url = ardia_state::omnibox::url::clean_url(address);
    let removed_tracker = url != address;
    Some(LinkCopy {
        url,
        removed_tracker,
    })
}

pub fn note_copied(copy: &LinkCopy) {
    ardia_telemetry::counts::count("url_copies_from_webkit_menu");
    if copy.removed_tracker {
        ardia_telemetry::counts::count("url_copies_cleaned");
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
    use objc2::{AllocAnyThread, MainThreadMarker, define_class, msg_send, sel};
    use objc2_foundation::NSString;

    use super::{COPY_LINK_ID, COPY_LINK_TITLE, link_copy, note_copied};

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaGpuiWebKitLinkCopy"]
        pub struct LinkCopyTarget;

        unsafe impl NSObjectProtocol for LinkCopyTarget {}

        impl LinkCopyTarget {
            #[unsafe(method(copyLinkAddress:))]
            fn copy_link_address(&self, sender: Option<&AnyObject>) {
                let Some(sender) = sender else {
                    return;
                };
                let address: Option<Retained<AnyObject>> =
                    unsafe { msg_send![sender, representedObject] };
                let Some(address) = address.and_then(|a| a.downcast::<NSString>().ok()) else {
                    return;
                };
                let Some(copy) = link_copy(&address.to_string()) else {
                    return;
                };
                if write_text(&copy.url) {
                    note_copied(&copy);
                }
            }
        }
    );

    thread_local! {
        static TARGET: Retained<LinkCopyTarget> = unsafe { msg_send![LinkCopyTarget::alloc(), init] };
    }

    fn write_text(text: &str) -> bool {
        unsafe {
            let class = objc2::class!(NSPasteboard);
            let board: Option<Retained<AnyObject>> =
                match crate::sync_engine::actions::pasteboard_name() {
                    Some(name) => msg_send![class, pasteboardWithName: &*NSString::from_str(&name)],
                    None => msg_send![class, generalPasteboard],
                };
            let Some(board) = board else {
                return false;
            };
            let kind = NSString::from_str("public.utf8-plain-text");
            let _: isize = msg_send![&*board, clearContents];
            msg_send![&*board, setString: &*NSString::from_str(text), forType: &*kind]
        }
    }

    fn link_of(element: &AnyObject) -> Option<String> {
        unsafe {
            let responds: bool = msg_send![element, respondsToSelector: sel!(hitTestResult)];
            if !responds {
                return None;
            }
            let hit: Option<Retained<AnyObject>> = msg_send![element, hitTestResult];
            let hit = hit?;
            let url: Option<Retained<AnyObject>> = msg_send![&*hit, absoluteLinkURL];
            let text: Option<Retained<NSString>> = msg_send![&*url?, absoluteString];
            text.map(|t| t.to_string()).filter(|t| !t.is_empty())
        }
    }

    pub(crate) fn adjust(menu: &AnyObject, element: &AnyObject) {
        let Some(_main) = MainThreadMarker::new() else {
            return;
        };
        let Some(link) = link_of(element) else {
            return;
        };
        unsafe {
            let items: Retained<AnyObject> = msg_send![menu, itemArray];
            let count: usize = msg_send![&*items, count];
            for index in 0..count {
                let item: Retained<AnyObject> = msg_send![&*items, objectAtIndex: index];
                let identifier: Option<Retained<NSString>> = msg_send![&*item, identifier];
                if identifier.is_none_or(|id| id.to_string() != COPY_LINK_ID) {
                    continue;
                }
                let _: () = msg_send![&*item, setTitle: &*NSString::from_str(COPY_LINK_TITLE)];
                let _: () = msg_send![&*item, setRepresentedObject: &*NSString::from_str(&link)];
                let _: () = msg_send![&*item, setAction: sel!(copyLinkAddress:)];
                TARGET.with(|target| {
                    let _: () = msg_send![&*item, setTarget: &**target];
                });
            }
        }
    }

    pub(crate) fn finish(
        menu: &AnyObject,
        element: &AnyObject,
        handler: &block2::DynBlock<dyn Fn(*mut AnyObject)>,
    ) {
        adjust(menu, element);
        handler.call((menu as *const AnyObject as *mut AnyObject,));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_link_address_removes_trackers_and_says_so() {
        let copy = link_copy("https://shop.example/item?utm_source=news&id=7").expect("copy");
        assert!(!copy.url.contains("utm_source"), "{}", copy.url);
        assert!(copy.url.contains("id=7"));
        assert!(copy.removed_tracker);
        let plain = link_copy("https://shop.example/item?id=7").expect("copy");
        assert_eq!(plain.url, "https://shop.example/item?id=7");
        assert!(!plain.removed_tracker);
        assert_eq!(link_copy(""), None);
    }
}
