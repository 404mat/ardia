#include "ardia/win/page_script.h"

#include <utility>

#include "ardia/desktop/ac_desktop_page_script.h"
#include "ardia/linux/ac_linux_page_channel.h"
#include "ardia/linux/ac_linux_autoplay.h"
#include "ardia/win/autoplay.h"
#include "ardia/win/api.h"
#include "ardia/win/host.h"
#include "ardia/win/hooks.h"
#include "ardia/win/tab_state.h"
#include "base/functional/bind.h"
#include "base/strings/string_number_conversions.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"
#include "url/origin.h"

extern void (*g_ardia_linux_page_host_binder)(content::RenderFrameHost&,
                                             blink::AssociatedInterfaceRegistry&);

namespace ardia_win {

namespace { bool g_started = false; }

bool PageScriptAdapterAvailable() { return g_started; }

void StartPageScripts() {
  g_started = true;
  g_ardia_linux_page_host_binder = &ardiacore::RegisterLinuxPageHostBinder;
  g_ardia_win_send_page_script = &ardia::desktop_page::SendPageScript;
}

void StopPageScripts() {
  if (!g_started) return;
  g_started = false;
  g_ardia_linux_page_host_binder = nullptr;
  g_ardia_win_send_page_script = nullptr;
  ardia::desktop_page::SetPageScript("");
}

void AttachPageScript(content::WebContents* contents) {
  if (!EngineUsesV2() || !contents) return;
  auto* state = TabState::FromWebContents(contents);
  if (!state) return;
  auto weak = contents->GetWeakPtr();
  ardiacore::LinuxPageChannelHooks hooks;
  hooks.raw = base::BindRepeating(
      [](base::WeakPtr<content::WebContents> contents, content::RenderFrameHost& frame,
         const std::string& kind, const std::string& json) {
        if (!contents) return false;
        auto* state = TabState::FromWebContents(contents.get());
        HWND parent = Host::Get()->ParentFor(contents.get());
        if (!state || state->key().empty() || !EngineWindowAttached(parent)) return false;
        Emit("bridge", base::DictValue().Set("event", "pageMessage")
            .Set("key", state->key())
            .Set("windowHandle", base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(parent))))
            .Set("kind", kind).Set("json", json)
            .Set("frame", ardiacore::LinuxPageChannel::FrameId(&frame))
            .Set("main", frame.IsInPrimaryMainFrame())
            .Set("origin", frame.GetLastCommittedOrigin().Serialize()));
        return true;
      }, weak);
  ardiacore::LinuxPageChannel::GetOrCreate(contents)->Attach(std::move(hooks));
}

bool CallPageScript(content::WebContents* contents, const std::string& kind,
                    const std::string& json, const std::string& frame) {
  return contents && ardiacore::LinuxPageChannel::GetOrCreate(contents)->CallPage(kind, json, frame);
}

}

namespace ardiacore {

bool LinuxAutoplayBlocked(const GURL& url, content::BrowserContext* context) {
  return ardia_win::AutoplayBlocked(url, context);
}

bool SetLinuxBlockAutoplayEverywhere(bool enabled) {
  return ardia_win::SetBlockAutoplay(enabled);
}

void InstallLinuxAutoplayPolicy() {
  ardia_win::InstallAutoplayPolicy();
}

void FollowLinuxAutoplay(content::WebContents* contents, base::RepeatingClosure changed) {
  ardia_win::WatchAutoplay(contents, std::move(changed));
}

}
