#include "ardia/desktop/ac_desktop_page_script.h"

#include "ardia/desktop/mojom/page_config.mojom.h"
#include "base/no_destructor.h"
#include "content/public/browser/browser_thread.h"
#include "content/public/browser/render_process_host.h"
#include "ipc/ipc_channel_proxy.h"
#include "mojo/public/cpp/bindings/associated_remote.h"

namespace ardia::desktop_page {
namespace {

struct ScriptState {
  bool configured = false;
  std::string script;
};

ScriptState& State() {
  static base::NoDestructor<ScriptState> state;
  return *state;
}

}

void SetPageScript(const std::string& script) {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  State().configured = true;
  State().script = script;
  for (auto it = content::RenderProcessHost::AllHostsIterator(); !it.IsAtEnd(); it.Advance()) {
    content::RenderProcessHost* host = it.GetCurrentValue();
    if (host->IsInitializedAndNotDead()) SendPageScript(host);
  }
}

void SendPageScript(content::RenderProcessHost* host) {
  if (!State().configured || !host) return;
  IPC::ChannelProxy* channel = host->GetChannel();
  if (!channel) return;
  mojo::AssociatedRemote<mojom::RendererConfig> config;
  channel->GetRemoteAssociatedInterface(&config);
  config->SetPageScript(State().script);
}

}
