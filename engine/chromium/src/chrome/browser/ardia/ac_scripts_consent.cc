// Copyright 2026 Ardia. Apache-2.0.

#include <atomic>
#include <optional>

#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_scripts_policy.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/extensions/extension_service.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "extensions/browser/extension_system.h"

namespace ardia {
namespace {

std::atomic<bool> g_scripts_consent{false};

}

bool ScriptsConsent() {
  return g_scripts_consent.load(std::memory_order_acquire);
}

void SetScriptsConsent(bool allowed) {
  if (g_scripts_consent.exchange(allowed, std::memory_order_acq_rel) ==
      allowed) {
    return;
  }
  ProfileManager* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (!manager) {
    return;
  }
  for (Profile* profile : manager->GetLoadedProfiles()) {
    extensions::ExtensionSystem* system =
        extensions::ExtensionSystem::Get(profile);
    if (extensions::ExtensionService* service =
            system ? system->extension_service() : nullptr) {
      service->CheckManagementPolicy();
    }
  }
}

}

AC_ARGS_CALL(ac_scripts_set_consent) {
  ardia::Reply out = call.TakeReply();
  const std::optional<bool> allowed = call.args().FindBool("allowed");
  if (!allowed) {
    return out.Error("allowed must be true or false");
  }
  ardia::SetScriptsConsent(*allowed);
  out.Send(base::DictValue().Set("allowed", ardia::ScriptsConsent()));
}
