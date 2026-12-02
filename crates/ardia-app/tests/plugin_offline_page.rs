#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use ardia_app::plugins::page_view::{hold_offline, offline_held};
    use objc2::MainThreadOnly;
    let mtm = objc2::MainThreadMarker::new().expect("runs on the main thread");
    let configuration = unsafe { objc2_web_kit::WKWebViewConfiguration::new(mtm) };
    assert!(!offline_held(&configuration), "a fresh page starts online");
    assert!(
        hold_offline(&configuration),
        "this macOS can hold a page offline"
    );
    assert!(offline_held(&configuration), "the offline settings stuck");
    let web = unsafe {
        objc2_web_kit::WKWebView::initWithFrame_configuration(
            objc2_web_kit::WKWebView::alloc(mtm),
            objc2_foundation::NSRect::ZERO,
            &configuration,
        )
    };
    let kept = unsafe { web.configuration() };
    assert!(
        offline_held(&kept),
        "the web view kept the offline settings"
    );
    println!("plugin_offline_page: ok");
}
