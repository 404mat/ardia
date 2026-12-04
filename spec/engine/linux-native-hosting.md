# Linux native page hosting

The Linux GPUI host returns the outer Chromium browser X11 window as the page's decimal native-view token. Chromium's BrowserView keeps the inspected page and docked DevTools inside that one window. DevTools is not a second X11 child window, so `nativeView` with `which:1` returns no handle. GPUI attaches the composite window once and Chromium handles its dock position, divider and renderer sizing.

`devToolsLayout` reports Chromium's `DevToolsContentsResizingStrategy` within the supplied container size. It remains useful to place capture and targeting over the inspected page. The host sends the existing `devToolsChanged` bridge event for native open, close and docking changes. Console and Elements requests use Chromium's corresponding toggle actions. Detached DevTools remains a Chromium-owned native window.

Picture in picture uses `LinuxPageMedia` and Chromium's window manager. Native browser controls enter an active video media session through `MediaSession::EnterPictureInPicture`. The element fallback consumes real transient activation from a frame in the owning primary page. A caller timestamp does not establish activation. Pending requests hold the original document and attempt identifier and cancel on document replacement, destruction or host shutdown.
