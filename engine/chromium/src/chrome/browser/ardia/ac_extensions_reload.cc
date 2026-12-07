#include "chrome/browser/ardia/ac_engine.h"

#include <optional>
#include <string>
#include <utility>

#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/location.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/thread_pool.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_scripts_policy.h"
#include "chrome/browser/profiles/profile.h"
#include "components/crx_file/id_util.h"
#include "extensions/browser/api/management/management_api.h"
#include "extensions/browser/api/management/management_api_delegate.h"
#include "extensions/browser/extension_registrar.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/uninstall_reason.h"
#include "extensions/browser/unpacked_installer.h"
#include "extensions/common/extension.h"
#include "extensions/common/extension_id.h"
#include "extensions/common/extension_set.h"
#include "extensions/common/file_util.h"
#include "extensions/common/manifest.h"
#include "extensions/common/manifest_constants.h"

namespace ardia {
namespace {

using extensions::Extension;
using extensions::ExtensionRegistry;

const Extension* Find(Profile* profile, const std::string& id) {
  return ExtensionRegistry::Get(profile)->GetExtensionById(
      id, ExtensionRegistry::EVERYTHING);
}

const extensions::ManagementAPIDelegate* ManagementDelegate(Profile* profile) {
  return extensions::ManagementAPI::GetFactoryInstance()
      ->Get(profile)
      ->GetDelegate();
}

std::string ReloadIdProblem(const base::FilePath& load_path,
                            const std::string& expected_id) {
  std::string error;
  std::optional<base::DictValue> manifest =
      extensions::file_util::LoadManifest(load_path, &error);
  if (!manifest) {
    return error.empty() ? std::string("The extension's manifest can't be read")
                         : error;
  }
  std::string loads_as;
  if (const base::Value* key =
          manifest->Find(extensions::manifest_keys::kPublicKey)) {
    std::string key_bytes;
    if (!key->is_string() ||
        !Extension::ParsePEMKeyBytes(key->GetString(), &key_bytes)) {
      return "The extension's manifest key isn't valid";
    }
    loads_as = crx_file::id_util::GenerateId(key_bytes);
  } else {
    const base::FilePath absolute = base::MakeAbsoluteFilePath(load_path);
    loads_as = crx_file::id_util::GenerateIdForPath(
        absolute.empty() ? load_path : absolute);
  }
  if (loads_as != expected_id) {
    return "The extension would reload under another id";
  }
  return std::string();
}

void ReloadLoaded(base::WeakPtr<Profile> profile,
                  std::string id,
                  extensions::ExtensionIdSet installed_before,
                  base::ScopedClosureRunner scripts_install,
                  Reply reply,
                  const Extension* loaded,
                  const base::FilePath&,
                  const std::u16string& error) {
  scripts_install.RunAndReset();
  if (!loaded) {
    return reply.Error(error.empty() ? std::string("The extension didn't reload")
                                     : base::UTF16ToUTF8(error));
  }
  if (!profile) {
    return reply.Error("The profile closed");
  }
  if (loaded->id() != id) {
    if (!installed_before.contains(loaded->id())) {
      std::u16string ignored;
      ManagementDelegate(profile.get())
          ->UninstallExtension(profile.get(), loaded->id(),
                               extensions::UNINSTALL_REASON_INTERNAL_MANAGEMENT,
                               &ignored);
    }
    return reply.Error("The extension reloaded under another id");
  }
  const Extension* installed =
      ExtensionRegistry::Get(profile.get())->GetInstalledExtension(id);
  if (!installed || installed->path() != loaded->path()) {
    return reply.Error("The reloaded extension isn't installed");
  }
  reply.Send(base::DictValue().Set("id", id));
}

void ReloadChecked(base::WeakPtr<Profile> profile,
                   std::string id,
                   base::FilePath load_path,
                   Reply reply,
                   std::string problem) {
  if (!problem.empty()) {
    return reply.Error(problem);
  }
  if (!profile) {
    return reply.Error("The profile closed");
  }
  const Extension* extension = Find(profile.get(), id);
  if (!extension || extension->path() != load_path) {
    return reply.Error("The extension changed while it was checked");
  }
  base::ScopedClosureRunner scripts_install;
  if (NamesScriptsFolder(load_path)) {
    scripts_install = BeginScriptsInstall();
  }
  extensions::ExtensionIdSet installed_before =
      ExtensionRegistry::Get(profile.get())
          ->GenerateInstalledExtensionsSet()
          .GetIDs();
  scoped_refptr<extensions::UnpackedInstaller> installer =
      extensions::UnpackedInstaller::Create(profile.get());
  installer->set_be_noisy_on_failure(false);
  installer->set_completion_callback(base::BindOnce(
      &ReloadLoaded, profile, id, std::move(installed_before),
      std::move(scripts_install), std::move(reply)));
  installer->Load(load_path);
}

}
}

using ardia::Reply;

AC_PROFILE_CALL(ac_extensions_reload) {
  Profile* profile = call.profile();
  const std::string id = call.String("id");
  const extensions::Extension* extension = ardia::Find(profile, id);
  if (!extension) {
    return call.TakeReply().Error("No such extension");
  }
  if (!extensions::Manifest::IsUnpackedLocation(extension->location())) {
    extensions::ExtensionRegistrar::Get(profile)
        ->ReloadExtensionWithQuietFailure(id);
    return call.TakeReply().Ok();
  }
  const base::FilePath load_path = extension->path();
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&ardia::ReloadIdProblem, load_path, id),
      base::BindOnce(&ardia::ReloadChecked, profile->GetWeakPtr(), id,
                     load_path, call.TakeReply()));
}
