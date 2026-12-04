#include "ardia/win/extension_views.h"

#include <map>
#include <memory>
#include <utility>

#include "ardia/win/api.h"
#include "ardia/win/host.h"
#include "ardia/win/tab_state.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/task/single_thread_task_runner.h"
#include "base/strings/string_number_conversions.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/extensions/extension_view.h"
#include "chrome/browser/extensions/extension_view_host.h"
#include "chrome/browser/extensions/extension_view_host_factory.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/extensions/extension_popup_types.h"
#include "components/sessions/content/session_tab_helper.h"
#include "content/public/browser/page.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/weak_document_ptr.h"
#include "extensions/browser/extension_host_registry.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_registry_observer.h"
#include "extensions/browser/extension_util.h"
#include "extensions/common/extension.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/views/controls/webview/webview.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_observer.h"
#include "url/gurl.h"

extern std::optional<bool> (*g_ardia_open_action_popup)(BrowserWindowInterface&, const extensions::Extension&,
                                                       ShowPopupCallback&, std::string*);

extern std::optional<bool> (*g_ardia_win_active_extension_browser)(BrowserWindowInterface*);

namespace ardia_win {
namespace {

struct PendingPopup {
  std::string extension;
  HWND parent;
  content::WeakDocumentPtr document;
  ShowPopupCallback callback;
  uint64_t serial;
};

std::map<Browser*, PendingPopup>& Pending() {
  static base::NoDestructor<std::map<Browser*, PendingPopup>> pending;
  return *pending;
}
uint64_t g_popup_serial = 0;
decltype(g_ardia_open_action_popup) g_previous_popup_hook = nullptr;
decltype(g_ardia_win_active_extension_browser) g_previous_active_hook = nullptr;

std::optional<bool> ActiveExtensionBrowser(BrowserWindowInterface* browser_window) {
  if (!browser_window || !Host::Get()->Keeps(browser_window)) return std::nullopt;
  auto* browser = static_cast<Browser*>(browser_window);
  auto* contents = browser->GetTabStripModel()->GetActiveWebContents();
  auto* state = contents ? TabState::FromWebContents(contents) : nullptr;
  auto* frame = contents ? contents->GetPrimaryMainFrame() : nullptr;
  HWND parent = contents ? Host::Get()->ParentFor(contents) : nullptr;
  return contents && !contents->IsBeingDestroyed() && frame && frame->IsRenderFrameLive() &&
      frame->IsActive() && frame->GetPage().IsPrimary() && state && !state->key().empty() &&
      Host::Get()->Shows(state->key()) && Host::Get()->PageViewFor(contents) != 0 &&
      EngineWindowAttached(parent) && ::IsWindowVisible(parent) && ::GetForegroundWindow() == parent;
}

void FailPending(Browser* browser) {
  auto found = Pending().find(browser);
  if (found == Pending().end()) return;
  auto callback = std::move(found->second.callback);
  Pending().erase(found);
  if (callback) base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
      base::BindOnce(std::move(callback), nullptr));
}

std::optional<bool> ActionPopup(BrowserWindowInterface& browser_window, const extensions::Extension& extension,
                                ShowPopupCallback& callback, std::string* error) {
  if (!Host::Get()->Keeps(&browser_window)) return std::nullopt;
  auto* browser = static_cast<Browser*>(&browser_window);
  auto* contents = browser->GetTabStripModel()->GetActiveWebContents();
  auto* state = contents ? TabState::FromWebContents(contents) : nullptr;
  HWND parent = contents ? Host::Get()->ParentFor(contents) : nullptr;
  if (!state || state->key().empty() || !EngineWindowAttached(parent) ||
      !Host::Get()->Shows(state->key()) ||
      (browser->GetProfile()->IsOffTheRecord() && !extensions::util::IsIncognitoEnabled(extension.id(), browser->GetProfile()))) {
    *error = "The extension popup has no active Ardia page in this profile";
    return false;
  }
  FailPending(browser);
  const auto serial = ++g_popup_serial;
  Pending().emplace(browser, PendingPopup{extension.id(), parent,
      contents->GetPrimaryMainFrame()->GetWeakDocumentPtr(), std::move(callback), serial});
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(FROM_HERE,
      base::BindOnce([](base::WeakPtr<BrowserWindowInterface> owner, uint64_t serial) {
        if (!owner) return;
        auto* browser = static_cast<Browser*>(owner.get());
        auto found = Pending().find(browser);
        if (found != Pending().end() && found->second.serial == serial) FailPending(browser);
      }, browser->GetWeakPtr(), serial), base::Seconds(10));
  Emit("bridge", base::DictValue().Set("event", "extensionActionPopup").Set("key", state->key())
      .Set("windowHandle", base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(parent))))
      .Set("popup", base::DictValue().Set("extensionId", extension.id())));
  return true;
}


class Surface;
using SurfaceMap = std::map<content::WebContents*, std::unique_ptr<Surface>>;
SurfaceMap& Surfaces() {
  static base::NoDestructor<SurfaceMap> surfaces;
  return *surfaces;
}

class Surface : public extensions::ExtensionView,
                public extensions::ExtensionRegistryObserver,
                public extensions::ExtensionHostRegistry::Observer,
                public views::WidgetObserver {
 public:
  Surface(Browser* browser, HWND parent, std::string key, bool popup,
          std::unique_ptr<extensions::ExtensionViewHost> host)
      : browser_(browser), parent_(parent), key_(std::move(key)), popup_(popup), host_(std::move(host)) {
    host_->set_view(this);
    host_->SetCloseHandler(base::BindOnce(&Surface::ClosedByChrome, weak_factory_.GetWeakPtr()));
    registry_.Observe(extensions::ExtensionRegistry::Get(host_->browser_context()));
    hosts_.Observe(extensions::ExtensionHostRegistry::Get(host_->browser_context()));
  }

  ~Surface() override {
    weak_factory_.InvalidateWeakPtrs();
    shown_timer_.Stop();
    if (shown_) std::move(shown_).Run(nullptr);
    widget_observation_.Reset();
    registry_.Reset();
    hosts_.Reset();
    if (view_) view_->SetWebContents(nullptr);
    host_->set_view(nullptr);
    widget_.reset();
  }

  bool Init() {
    widget_ = std::make_unique<views::Widget>();
    views::Widget::InitParams params(views::Widget::InitParams::CLIENT_OWNS_WIDGET,
                                    views::Widget::InitParams::TYPE_WINDOW_FRAMELESS);
    params.name = "ArdiaExtensionView";
    params.bounds = gfx::Rect(0, 0, 1, 1);
    widget_->Init(std::move(params));
    widget_observation_.Observe(widget_.get());
    auto view = std::make_unique<views::WebView>(host_->browser_context());
    view_ = view.get();
    widget_->SetContentsView(std::move(view));
    view_->SetWebContents(contents());
    HWND window = native_window();
    if (!window || !::IsWindow(parent_)) return false;
    LONG_PTR style = ::GetWindowLongPtrW(window, GWL_STYLE);
    style &= ~(WS_POPUP | WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
    ::SetWindowLongPtrW(window, GWL_STYLE, style | WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS);
    ::SetLastError(ERROR_SUCCESS);
    HWND previous = ::SetParent(window, parent_);
    if (!previous && ::GetLastError() != ERROR_SUCCESS) return false;
    if (!::SetWindowPos(window, nullptr, 0, 0, 1, 1,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)) return false;
    widget_->ShowInactive();
    return ::IsWindow(window) && ::GetParent(window) == parent_;
  }

  void Start() { host_->CreateRendererSoon(); }
  void SetShownCallback(ShowPopupCallback callback, content::WeakDocumentPtr document) {
    shown_ = std::move(callback);
    source_document_ = document;
    shown_timer_.Start(FROM_HERE, base::Seconds(10),
        base::BindOnce([](base::WeakPtr<Surface> surface) {
          if (!surface) return;
          surface->CloseSoon();
          if (surface->shown_) std::move(surface->shown_).Run(nullptr);
        }, weak_factory_.GetWeakPtr()));
  }
  void Focus() {
    if (view_) view_->RequestFocus();
    contents()->Focus();
  }
  const std::string& key() const { return key_; }
  Browser* browser() const { return browser_; }
  HWND parent() const { return parent_; }
  content::WebContents* contents() const { return host_->host_contents(); }
  HWND native_window() const {
    auto* native = widget_ ? widget_->GetNativeWindow() : nullptr;
    return native && native->GetHost() ? native->GetHost()->GetAcceleratedWidget() : nullptr;
  }

  gfx::NativeView GetNativeView() override { return contents()->GetNativeView(); }
  void ResizeDueToAutoResize(content::WebContents*, const gfx::Size& size) override {
    if (!popup_ || size.IsEmpty()) return;
    if (auto* state = TabState::FromWebContents(contents())) {
      Emit("bridge", base::DictValue().Set("event", "preferredSize").Set("key", state->key())
          .Set("width", size.width()).Set("height", size.height()));
    }
  }
  void RenderFrameCreated(content::RenderFrameHost* frame) override {
    if (popup_ && frame == contents()->GetPrimaryMainFrame() && frame->GetView()) {
      frame->GetView()->EnableAutoResize(gfx::Size(25, 25), gfx::Size(800, 600));
    }
  }
  bool HandleKeyboardEvent(content::WebContents*, const input::NativeWebKeyboardEvent&) override { return false; }
  void OnLoaded() override {
    if (auto* state = TabState::FromWebContents(contents())) state->NoteNavigation();
    if (shown_timer_.IsRunning()) {
      shown_timer_.Stop();
      auto* source = source_document_.AsRenderFrameHostIfValid();
      auto* page = source ? content::WebContents::FromRenderFrameHost(source) : nullptr;
      auto* state = page ? TabState::FromWebContents(page) : nullptr;
      const bool valid = source && page && source == page->GetPrimaryMainFrame() &&
          source->IsActive() && state && Host::Get()->Shows(state->key()) &&
          Host::Get()->ParentFor(page) == parent_ && EngineWindowAttached(parent_) && host_->document_element_available();
      if (!valid) CloseSoon();
      if (shown_) std::move(shown_).Run(valid ? host_.get() : nullptr);
    }
  }
  void OnExtensionUnloaded(content::BrowserContext*, const extensions::Extension* extension,
                           extensions::UnloadedExtensionReason) override {
    if (extension->id() == host_->extension_id()) CloseSoon();
  }
  void OnShutdown(extensions::ExtensionRegistry*) override { registry_.Reset(); }
  void OnExtensionHostRenderProcessGone(content::BrowserContext*, extensions::ExtensionHost* host) override {
    if (host == host_.get()) CloseSoon();
  }
  void OnExtensionHostRegistryShutdown(extensions::ExtensionHostRegistry*) override { hosts_.Reset(); }
  void OnWidgetDestroying(views::Widget*) override {
    view_ = nullptr;
    widget_observation_.Reset();
    CloseSoon();
  }

 private:
  void ClosedByChrome(extensions::ExtensionHost*) { CloseSoon(); }
  void CloseSoon() {
    if (std::exchange(closing_, true)) return;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
        base::BindOnce([](base::WeakPtr<Surface> surface) {
          if (!surface) return;
          const std::string key = surface->key_;
          Host::Get()->Call("tab.close", base::DictValue().Set("key", key), surface->parent_,
              base::BindOnce([](base::DictValue) {}));
        }, weak_factory_.GetWeakPtr()));
  }

  raw_ptr<Browser> browser_;
  const HWND parent_;
  const std::string key_;
  const bool popup_;
  std::unique_ptr<extensions::ExtensionViewHost> host_;
  std::unique_ptr<views::Widget> widget_;
  raw_ptr<views::WebView> view_ = nullptr;
  bool closing_ = false;
  ShowPopupCallback shown_;
  base::OneShotTimer shown_timer_;
  content::WeakDocumentPtr source_document_;
  base::ScopedObservation<extensions::ExtensionRegistry, extensions::ExtensionRegistryObserver> registry_{this};
  base::ScopedObservation<extensions::ExtensionHostRegistry, extensions::ExtensionHostRegistry::Observer> hosts_{this};
  base::ScopedObservation<views::Widget, views::WidgetObserver> widget_observation_{this};
  base::WeakPtrFactory<Surface> weak_factory_{this};
};

Surface* Find(content::WebContents* contents) {
  auto found = Surfaces().find(contents);
  return found == Surfaces().end() ? nullptr : found->second.get();
}

}

void StartExtensionViews() {
  if (g_ardia_open_action_popup == &ActionPopup) return;
  g_previous_popup_hook = g_ardia_open_action_popup;
  g_ardia_open_action_popup = &ActionPopup;
  g_previous_active_hook = g_ardia_win_active_extension_browser;
  g_ardia_win_active_extension_browser = &ActiveExtensionBrowser;
}

void StopExtensionViews() {
  if (g_ardia_win_active_extension_browser == &ActiveExtensionBrowser) {
    g_ardia_win_active_extension_browser = g_previous_active_hook;
  }
  if (g_ardia_open_action_popup == &ActionPopup) g_ardia_open_action_popup = g_previous_popup_hook;
  while (!Pending().empty()) FailPending(Pending().begin()->first);
  Surfaces().clear();
}

content::WebContents* OpenExtensionView(Browser* browser, HWND parent, const std::string& key,
                                        const GURL& url, bool popup) {
  if (!browser || !EngineWindowAttached(parent) || !url.SchemeIs("chrome-extension") ||
      url.has_username() || url.has_password() || url.has_port()) return nullptr;
  auto* profile = browser->GetProfile();
  const auto* extension = extensions::ExtensionRegistry::Get(profile)->enabled_extensions().GetByID(std::string(url.GetHost()));
  if (!extension || (profile->IsOffTheRecord() && !extensions::util::IsIncognitoEnabled(extension->id(), profile))) return nullptr;
  auto host = popup ? extensions::ExtensionViewHostFactory::CreatePopupHost(*extension, url, browser)
                    : extensions::ExtensionViewHostFactory::CreateSidePanelHost(*extension, url, browser, nullptr);
  if (!host) return nullptr;
  auto surface = std::make_unique<Surface>(browser, parent, key, popup, std::move(host));
  if (!surface->Init()) return nullptr;
  auto* contents = surface->contents();
  sessions::SessionTabHelper::CreateForWebContents(
      contents, sessions::SessionTabHelper::DelegateLookup{});
  auto pending = Pending().find(browser);
  if (popup && pending != Pending().end() && pending->second.extension == extension->id()) {
    surface->SetShownCallback(std::move(pending->second.callback), pending->second.document);
    Pending().erase(pending);
  }
  Surfaces().emplace(contents, std::move(surface));
  return contents;
}

void StartExtensionView(content::WebContents* contents) {
  if (auto* surface = Find(contents)) surface->Start();
}

bool FocusExtensionView(content::WebContents* contents) {
  auto* surface = Find(contents);
  if (!surface) return false;
  surface->Focus();
  return true;
}

bool IsExtensionView(content::WebContents* contents) { return Find(contents) != nullptr; }
HWND ExtensionViewWindow(content::WebContents* contents) {
  auto* surface = Find(contents);
  return surface ? surface->native_window() : nullptr;
}
HWND ExtensionViewParent(content::WebContents* contents) {
  auto* surface = Find(contents);
  return surface ? surface->parent() : nullptr;
}
bool CloseExtensionView(content::WebContents* contents) {
  auto found = Surfaces().find(contents);
  if (found == Surfaces().end()) return false;
  const std::string key = found->second->key();
  Surfaces().erase(found);
  Emit("tab", base::DictValue().Set("key", key).Set("name", "windowClose").Set("data", base::DictValue()));
  return true;
}

void CloseExtensionViewsForParent(HWND parent) {
  std::vector<Browser*> pending;
  for (const auto& [browser, request] : Pending()) {
    if (request.parent == parent) pending.push_back(browser);
  }
  for (auto* browser : pending) FailPending(browser);
  std::vector<content::WebContents*> closing;
  for (const auto& [contents, surface] : Surfaces()) {
    if (surface->parent() == parent) closing.push_back(contents);
  }
  for (auto* contents : closing) CloseExtensionView(contents);
}
void CloseExtensionViewsForBrowser(Browser* browser) {
  FailPending(browser);
  std::vector<content::WebContents*> closing;
  for (const auto& [contents, surface] : Surfaces()) {
    if (surface->browser() == browser) closing.push_back(contents);
  }
  for (auto* contents : closing) CloseExtensionView(contents);
}
std::vector<base::WeakPtr<content::WebContents>> ExtensionProfileViews(Profile* original) {
  std::vector<base::WeakPtr<content::WebContents>> pages;
  for (const auto& [contents, surface] : Surfaces()) {
    if (Profile::FromBrowserContext(contents->GetBrowserContext())->GetOriginalProfile() == original) {
      pages.push_back(contents->GetWeakPtr());
    }
  }
  return pages;
}

}
