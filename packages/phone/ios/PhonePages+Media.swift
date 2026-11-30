import ArdiaBrowser
import WebKit

extension PhonePages {
  func liveWebViews() -> [WKWebView] {
    tabIDs.values.compactMap(engine.existingWebTab).compactMap(\.webView)
  }

  func pageID(of webView: WKWebView?) -> String? {
    guard let webView else { return nil }
    return tabIDs.first { engine.existingWebTab($0.value)?.webView === webView }?.key
  }

  func isPrivatePage(_ pageID: String) -> Bool {
    tabIDs[pageID].map(engine.tabs.isPrivate) ?? true
  }

  func makeMedia() -> WebMedia {
    WebMedia(defaults: defaults, host: WebMedia.Host(
      pageID: { [weak self] webView in self?.pageID(of: webView) },
      webView: { [weak self] pageID in self?.page(pageID)?.webView },
      isPrivate: { [weak self] pageID in self?.isPrivatePage(pageID) ?? true },
      anyPrivateTab: { [weak self] in !(self?.engine.tabs.privateTabs.isEmpty ?? true) },
      liveWebViews: { [weak self] in self?.liveWebViews() ?? [] },
      keepLive: { [weak self] audible, paused in
        guard let self else { return }
        self.engine.keepsLive = Set(audible.compactMap { self.tabIDs[$0] })
        self.engine.keepsLiveWhileMemoryAllows = Set(paused.compactMap { self.tabIDs[$0] })
      },
      send: { [weak self] event in self?.pageSink?(event) },
      installScripts: { [weak self] scripts in self?.engine.setExtraPageScripts(scripts) }
    ))
  }
}
