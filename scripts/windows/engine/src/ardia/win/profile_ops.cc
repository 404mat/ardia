#include "ardia/win/profile_ops.h"

#include <string>
#include <utility>

#include "ardia/win/profiles.h"
#include "base/base_paths.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/path_service.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/extensions/component_loader.h"
#include "chrome/browser/profiles/profile.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/common/extension.h"
#include "extensions/common/mojom/manifest.mojom-shared.h"

namespace ardia_win {

namespace {

std::string Text(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

base::FilePath BundledExtensionsFolder() {
  base::FilePath launcher;
  if (!base::PathService::Get(base::FILE_EXE, &launcher)) {
    return base::FilePath();
  }
  return base::MakeAbsoluteFilePath(
      launcher.DirName().Append(L"Resources").Append(L"Extensions"));
}

base::FilePath BundledExtension(const std::string& requested) {
  const base::FilePath path(base::UTF8ToWide(requested));
  if (!path.IsAbsolute() || path.ReferencesParent()) {
    return base::FilePath();
  }
  const base::FilePath folder = BundledExtensionsFolder();
  const base::FilePath root = base::MakeAbsoluteFilePath(path);
  if (folder.empty() || root.empty() || !folder.IsParent(root) ||
      !base::PathExists(root.Append(L"manifest.json"))) {
    return base::FilePath();
  }
  return root;
}

void LoadComponentExtension(base::FilePath root,
                            Reply reply,
                            Profile* profile) {
  if (!profile || profile->IsOffTheRecord()) {
    std::move(reply).Run(Error("the profile did not load"));
    return;
  }
  for (const auto& extension :
       extensions::ExtensionRegistry::Get(profile)->enabled_extensions()) {
    if (extension->location() ==
            extensions::mojom::ManifestLocation::kComponent &&
        extension->path() == root) {
      std::move(reply).Run(base::DictValue().Set("id", extension->id()));
      return;
    }
  }
  extensions::ComponentLoader* loader =
      extensions::ComponentLoader::Get(profile);
  const std::string id = loader ? loader->AddOrReplace(root) : std::string();
  if (id.empty()) {
    std::move(reply).Run(Error("the extension did not load"));
    return;
  }
  std::move(reply).Run(base::DictValue().Set("id", id));
}

}

void RunProfileOp(base::DictValue args, Reply reply) {
  const std::string op = Text(args, "op");
  if (op != "loadComponentExtension") {
    std::move(reply).Run(Error("unsupported"));
    return;
  }
  base::FilePath root = BundledExtension(Text(args, "path"));
  if (root.empty()) {
    std::move(reply).Run(Error("not a bundled extension"));
    return;
  }
  WithProfile(Text(args, "profile"),
              base::BindOnce(&LoadComponentExtension, std::move(root),
                             std::move(reply)));
}

}
