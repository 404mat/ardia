#include "ardia/desktop/ac_desktop_renderer_page_config.h"

#include <string>

#include "ardia/desktop/mojom/page_config.mojom.h"
#include "base/functional/bind.h"
#include "base/no_destructor.h"
#include "content/public/renderer/render_thread.h"
#include "content/public/renderer/render_thread_observer.h"
#include "mojo/public/cpp/bindings/associated_receiver_set.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"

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

class RendererConfig : public content::RenderThreadObserver,
                       public mojom::RendererConfig {
 public:
  void RegisterMojoInterfaces(blink::AssociatedInterfaceRegistry* interfaces) override {
    interfaces->AddInterface<mojom::RendererConfig>(
        base::BindRepeating(&RendererConfig::Bind, base::Unretained(this)));
  }
  void UnregisterMojoInterfaces(blink::AssociatedInterfaceRegistry* interfaces) override {
    interfaces->RemoveInterface(mojom::RendererConfig::Name_);
  }
  void SetPageScript(const std::string& script) override {
    State().configured = true;
    State().script = script;
  }
 private:
  void Bind(mojo::PendingAssociatedReceiver<mojom::RendererConfig> receiver) {
    receivers_.Add(this, std::move(receiver));
  }
  mojo::AssociatedReceiverSet<mojom::RendererConfig> receivers_;
};

}

void InstallRendererConfig() {
  static bool installed = false;
  if (installed) return;
  installed = true;
  static base::NoDestructor<RendererConfig> config;
  content::RenderThread::Get()->AddObserver(config.get());
}

std::optional<std::string_view> ConfiguredPageScript() {
  return State().configured ? std::optional<std::string_view>(State().script)
                            : std::nullopt;
}

}
