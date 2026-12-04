#include "ardia/win/devtools.h"

#include <map>
#include <memory>
#include <vector>

#include "ardia/win/api.h"
#include "ardia/win/extension_views.h"
#include "ardia/win/host.h"
#include "ardia/win/tab_state.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/strings/string_number_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/devtools/devtools_contents_resizing_strategy.h"
#include "chrome/browser/devtools/devtools_ui_controller.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/views/controls/webview/webview.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_observer.h"

extern bool (*g_ardia_win_owns_devtools)(content::WebContents*);
extern bool (*g_ardia_win_update_devtools)(content::WebContents*, content::WebContents*,
                                         const DevToolsContentsResizingStrategy&);

namespace ardia_win {
namespace {

class Surface;
struct State {
  State();
  ~State();
  base::WeakPtr<content::WebContents> inspected;
  std::unique_ptr<Surface> surface;
  DevToolsContentsResizingStrategy strategy;
  bool open = false;
  uint64_t serial = 0;
};

std::map<content::WebContents*, State>& States() {
  static base::NoDestructor<std::map<content::WebContents*, State>> states;
  return *states;
}
uint64_t g_serial = 0;

void Report(content::WebContents* inspected) {
  auto found = States().find(inspected);
  if (found == States().end()) return;
  const auto serial = ++g_serial;
  found->second.serial = serial;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
      base::BindOnce([](base::WeakPtr<content::WebContents> inspected, uint64_t serial) {
        if (!inspected) return;
        auto found = States().find(inspected.get());
        if (found == States().end() || found->second.serial != serial) return;
        auto* state = TabState::FromWebContents(inspected.get());
        HWND parent = Host::Get()->ParentFor(inspected.get());
        if (!state || state->key().empty() || !EngineWindowAttached(parent)) return;
        Emit("bridge", base::DictValue().Set("event", "devToolsChanged").Set("key", state->key())
            .Set("windowHandle", base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(parent))))
            .Set("open", found->second.open));
      }, inspected->GetWeakPtr(), serial));
}

class Surface : public content::WebContentsObserver, public views::WidgetObserver {
 public:
  Surface(content::WebContents* inspected, content::WebContents* frontend, HWND parent)
      : content::WebContentsObserver(frontend), inspected_(inspected->GetWeakPtr()), parent_(parent) {}
  ~Surface() override {
    weak_factory_.InvalidateWeakPtrs();
    observation_.Reset();
    if (view_) view_->SetWebContents(nullptr);
    Observe(nullptr);
    widget_.reset();
  }
  bool Init() {
    widget_ = std::make_unique<views::Widget>();
    views::Widget::InitParams params(views::Widget::InitParams::CLIENT_OWNS_WIDGET,
                                    views::Widget::InitParams::TYPE_WINDOW_FRAMELESS);
    params.name = "ArdiaDockedDevTools";
    params.bounds = gfx::Rect(0, 0, 1, 1);
    widget_->Init(std::move(params));
    observation_.Observe(widget_.get());
    auto view = std::make_unique<views::WebView>(web_contents()->GetBrowserContext());
    view_ = view.get();
    widget_->SetContentsView(std::move(view));
    view_->SetWebContents(web_contents());
    HWND handle = window();
    if (!handle || !::IsWindow(parent_)) return false;
    LONG_PTR style = ::GetWindowLongPtrW(handle, GWL_STYLE);
    style &= ~(WS_POPUP | WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
    ::SetWindowLongPtrW(handle, GWL_STYLE, style | WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS);
    ::SetLastError(ERROR_SUCCESS);
    HWND previous = ::SetParent(handle, parent_);
    if (!previous && ::GetLastError() != ERROR_SUCCESS) return false;
    if (!::SetWindowPos(handle, nullptr, 0, 0, 1, 1,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)) return false;
    widget_->ShowInactive();
    return ::IsWindow(handle) && ::GetParent(handle) == parent_;
  }
  HWND window() const {
    auto* native = widget_ ? widget_->GetNativeWindow() : nullptr;
    return native && native->GetHost() ? native->GetHost()->GetAcceleratedWidget() : nullptr;
  }
  HWND parent() const { return parent_; }
  content::WebContents* frontend() const { return web_contents(); }

 private:
  void WebContentsDestroyed() override {
    if (view_) view_->SetWebContents(nullptr);
    InvalidateSoon();
  }
  void OnWidgetDestroying(views::Widget*) override {
    view_ = nullptr;
    observation_.Reset();
    InvalidateSoon();
  }
  void InvalidateSoon() {
    if (invalidating_) return;
    invalidating_ = true;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
        base::BindOnce([](base::WeakPtr<Surface> surface) {
          if (!surface || !surface->inspected_) return;
          auto* inspected = surface->inspected_.get();
          auto found = States().find(inspected);
          if (found == States().end() || found->second.surface.get() != surface.get()) return;
          found->second.surface.reset();
          found->second.open = DevToolsWindow::GetInstanceForInspectedWebContents(inspected) != nullptr;
          Report(inspected);
        }, weak_factory_.GetWeakPtr()));
  }

  base::WeakPtr<content::WebContents> inspected_;
  const HWND parent_;
  std::unique_ptr<views::Widget> widget_;
  raw_ptr<views::WebView> view_ = nullptr;
  bool invalidating_ = false;
  base::ScopedObservation<views::Widget, views::WidgetObserver> observation_{this};
  base::WeakPtrFactory<Surface> weak_factory_{this};
};

State::State() = default;
State::~State() = default;

bool Owns(content::WebContents* inspected) {
  return EngineUsesV2() && !IsExtensionView(inspected) && Host::Get()->PageViewFor(inspected) != 0;
}

bool Update(content::WebContents* inspected, content::WebContents* frontend,
            const DevToolsContentsResizingStrategy& strategy) {
  if (!inspected || !Owns(inspected)) return false;
  auto& state = States()[inspected];
  state.inspected = inspected->GetWeakPtr();
  const bool open = DevToolsWindow::GetInstanceForInspectedWebContents(inspected) != nullptr;
  const bool changed = state.open != open || !state.strategy.Equals(strategy) ||
      (state.surface ? state.surface->frontend() : nullptr) != frontend;
  if (state.surface && (state.surface->frontend() != frontend ||
                        state.surface->parent() != Host::Get()->ParentFor(inspected))) state.surface.reset();
  if (frontend && !state.surface) {
    auto surface = std::make_unique<Surface>(inspected, frontend, Host::Get()->ParentFor(inspected));
    if (!surface->Init()) return false;
    state.surface = std::move(surface);
  }
  state.open = open;
  state.strategy.CopyFrom(strategy);
  if (changed) Report(inspected);
  return true;
}

}

void StartDevToolsHosting() {
  g_ardia_win_owns_devtools = &Owns;
  g_ardia_win_update_devtools = &Update;
}
void StopDevToolsHosting() {
  g_ardia_win_owns_devtools = nullptr;
  g_ardia_win_update_devtools = nullptr;
  States().clear();
}
HWND DockedDevToolsView(content::WebContents* inspected) {
  if (!inspected || !Owns(inspected)) return nullptr;
  auto* browser = GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(inspected);
  if (auto* controller = browser ? DevtoolsUIController::From(browser) : nullptr) {
    controller->UpdateDevtools(inspected, true);
  }
  auto found = States().find(inspected);
  return found != States().end() && found->second.surface ? found->second.surface->window() : nullptr;
}
void ReleaseDevToolsView(content::WebContents* inspected) { States().erase(inspected); }
void ReleaseDevToolsForParent(HWND parent) {
  std::vector<content::WebContents*> closing;
  for (const auto& [inspected, state] : States()) {
    if (!state.inspected || Host::Get()->ParentFor(inspected) == parent) closing.push_back(inspected);
  }
  for (auto* inspected : closing) ReleaseDevToolsView(inspected);
}

}
