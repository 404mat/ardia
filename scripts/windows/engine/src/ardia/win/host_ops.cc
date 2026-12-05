#include "ardia/win/host.h"

#include <cmath>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "ardia/core/ac_host_visibility.h"
#include "ardia/linux/ac_linux_extensions.h"
#include "ardia/linux/ac_linux_app_core.h"
#include "ardia/linux/ac_linux_page_prompts_internal.h"
#include "ardia/win/ac_calls.h"
#include "ardia/win/capture.h"
#include "ardia/win/devtools.h"
#include "ardia/win/icon_fetch.h"
#include "ardia/win/extension_views.h"
#include "ardia/win/input.h"
#include "ardia/win/page_script.h"
#include "ardia/desktop/ac_desktop_page_script.h"
#include "ardia/win/private_sessions.h"
#include "ardia/win/profiles.h"
#include "ardia/win/tab_calls.h"
#include "ardia/win/tab_events.h"
#include "ardia/win/tab_state.h"
#include "base/auto_reset.h"
#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/ardia/ac_tab_restore_internal.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/devtools/devtools_contents_resizing_strategy.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/extensions/api/side_panel/side_panel_service.h"
#include "chrome/browser/extensions/extension_action_runner.h"
#include "chrome/browser/profiles/delete_profile_helper.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/profiles/profile_metrics.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_commands.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/browser_tabrestore.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "components/sessions/core/serialized_user_agent_override.h"
#include "components/version_info/version_info.h"
#include "components/zoom/zoom_controller.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "extensions/browser/extension_action.h"
#include "extensions/browser/extension_action_manager.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_util.h"
#include "extensions/common/extension.h"
#include "extensions/common/constants.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/base/base_window.h"
#include "ui/gfx/codec/png_codec.h"
#include "ui/gfx/image/image.h"
#include "ui/gfx/image/image_skia.h"
#include "ui/gfx/image/image_skia_rep.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace ardia_win {

namespace {

std::string Text(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

Reply DictReply(ValueReply reply) {
  return base::BindOnce([](ValueReply reply, base::DictValue value) {
    std::move(reply).Run(base::Value(std::move(value)));
  }, std::move(reply));
}

void Fail(ValueReply reply, std::string_view message) {
  std::move(reply).Run(base::Value(Error(message)));
}

HWND NativeWindow(Browser* browser) {
  if (!browser || !browser->GetWindow()) {
    return nullptr;
  }
  auto native = browser->GetWindow()->GetNativeWindow();
  return native && native->GetHost()
             ? native->GetHost()->GetAcceleratedWidget() : nullptr;
}

void Service(Profile* profile, const char* name, base::DictValue args,
             ValueReply reply) {
  auto call = FindEngineCall(name);
  if (!call || !profile || profile->ShutdownStarted()) {
    return Fail(std::move(reply), "the profile service is unavailable");
  }
  if (profile->IsOffTheRecord()) {
    return Fail(std::move(reply), "this service requires a regular profile");
  }
  auto* pending = new ValueReply(std::move(reply));
  const std::string path = base::WideToUTF8(profile->GetPath().value());
  const std::string json = base::WriteJson(args).value_or("{}");
  call(path.c_str(), json.c_str(), [](void* raw, const char* json) {
    std::unique_ptr<ValueReply> reply(static_cast<ValueReply*>(raw));
    auto answer = base::JSONReader::Read(json ? json : "null", base::JSON_PARSE_RFC);
    if (answer && answer->is_dict() && answer->GetDict().FindBool("ok") == false) {
      return std::move(*reply).Run(base::Value(Error("the profile service did not complete")));
    }
    std::move(*reply).Run(answer ? std::move(*answer)
                                : base::Value(Error("the service sent invalid JSON")));
  }, pending);
}

const extensions::Extension* EligibleExtension(content::BrowserContext* context, const std::string& id) {
  auto* extension = extensions::ExtensionRegistry::Get(context)->enabled_extensions().GetByID(id);
  return extension && (!context->IsOffTheRecord() || extensions::util::IsIncognitoEnabled(id, context))
      ? extension : nullptr;
}

base::DictValue Rect(const gfx::Rect& rect) {
  return base::DictValue().Set("x", rect.x()).Set("y", rect.y())
      .Set("width", rect.width()).Set("height", rect.height());
}

}

bool Host::ProfileHasForeignOwners(Profile* original) const {
  bool foreign = false;
  GlobalBrowserCollection::GetInstance()->ForEach([&](BrowserWindowInterface* browser) {
    if (browser->GetProfile()->GetOriginalProfile() == original && !Keeps(browser) &&
        !retiring_browsers_.contains(static_cast<Browser*>(browser))) foreign = true;
    return true;
  });
  return foreign;
}

std::vector<base::WeakPtr<content::WebContents>> Host::ProfilePages(Profile* original) const {
  auto pages = ExtensionProfileViews(original);
  for (const auto& [browser, hosted] : hosted_) {
    if (browser->GetProfile()->GetOriginalProfile() != original) continue;
    auto* model = browser->GetTabStripModel();
    for (int index = 0; index < model->count(); ++index) {
      pages.push_back(model->GetWebContentsAt(index)->GetWeakPtr());
    }
  }
  return pages;
}

void Host::CloseProfilePage(content::WebContents* contents) {
  if (!contents) return;
  if (auto* state = TabState::FromWebContents(contents)) {
    if (state->closing_after_unload()) return;
    if (!state->key().empty()) {
      const std::string key = state->key();
      auto answer = CloseTab(base::DictValue().Set("key", key));
      if (!answer.contains("error")) {
        Emit("tab", base::DictValue().Set("key", key).Set("name", "windowClose")
            .Set("data", base::DictValue().Set("profileDeletion", true)));
      }
      return;
    }
  }
  if (auto* browser = BrowserOf(contents)) {
    auto* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    if (index != TabStripModel::kNoTab) model->CloseWebContentsAt(index, TabCloseTypes::CLOSE_NONE);
  }
}

content::WebContents* Host::CaptureTab(std::string_view key) const {
  auto* contents = Find(std::string(key));
  auto* state = contents ? TabState::FromWebContents(contents) : nullptr;
  return state && !state->closed_by_host() && EngineWindowAttached(ParentFor(contents))
      ? contents : nullptr;
}

uint64_t Host::PageViewFor(content::WebContents* contents) const {
  if (IsExtensionView(contents)) {
    return EngineWindowAttached(ExtensionViewParent(contents))
        ? static_cast<uint64_t>(reinterpret_cast<uintptr_t>(ExtensionViewWindow(contents))) : 0;
  }
  auto* state = contents ? TabState::FromWebContents(contents) : nullptr;
  auto* browser = contents ? BrowserOf(contents) : nullptr;
  auto found = hosted_.find(browser);
  if (!state || state->closed_by_host() || !EngineWindowAttached(ParentFor(contents)) ||
      found == hosted_.end() || !found->second.app_owned_placement ||
      found->second.native_key != state->key()) return 0;
  return static_cast<uint64_t>(reinterpret_cast<uintptr_t>(NativeWindow(browser)));
}

content::WebContents* Host::PageForView(uint64_t view) const {
  if (!view) return nullptr;
  for (const auto& [key, tab] : tabs_) {
    auto* contents = CaptureTab(key);
    if (contents && PageViewFor(contents) == view) return contents;
  }
  return nullptr;
}

HWND Host::ParentFor(content::WebContents* contents) const {
  if (IsExtensionView(contents)) return ExtensionViewParent(contents);
  auto found = hosted_.find(BrowserOf(contents));
  return found == hosted_.end() ? nullptr : found->second.parent;
}

Profile* Host::LoadedProfile(const std::string& name) const {
  const auto parsed = ParseProfileName(name);
  const auto path = ProfilePath(parsed);
  if (ProfilePathUnavailable(path)) return nullptr;
  if (parsed.off_the_record) {
    auto found = private_profiles_.find(name);
    return found != private_profiles_.end() && found->second && !found->second->ShutdownStarted()
        ? found->second.get() : nullptr;
  }
  return g_browser_process->profile_manager()->GetProfileByPath(path);
}

void Host::CallOp(const std::string& verb, base::DictValue args,
                  HWND window, ValueReply reply) {
  const std::string op = Text(args, "op");
  if (verb == "profile.op") {
    const std::string name = Text(args, "profile");
    if (op == "release") {
      private_profiles_.erase(name);
      PrivateSessions::Get()->Release(name);
      return std::move(reply).Run(base::Value(base::DictValue().Set("ok", true)));
    }
    if (op == "offTheRecord") {
      if (ParseProfileName(name).off_the_record) {
        return Fail(std::move(reply), "a private profile has no private child");
      }
      const std::string alias = "incognito:" + base::NumberToString(++private_alias_) + "@" + name;
      return WithProfile(alias, base::BindOnce(
          [](base::WeakPtr<Host> host, std::string alias, ValueReply reply, Profile* profile) {
            if (!host || !profile || profile->ShutdownStarted()) {
              return Fail(std::move(reply), "the private session did not open");
            }
            host->private_profiles_[alias] = profile->GetWeakPtr();
            std::move(reply).Run(base::Value(base::DictValue().Set("profile", alias)));
          }, weak_factory_.GetWeakPtr(), alias, std::move(reply)));
    }
    if (op == "load") {
      return WithProfile(name, base::BindOnce(
          [](base::WeakPtr<Host> host, std::string name, ValueReply reply, Profile* profile) {
            if (!host || !profile || profile->ShutdownStarted()) {
              return Fail(std::move(reply), "the profile did not load");
            }
            if (profile->IsOffTheRecord()) {
              host->private_profiles_[name] = profile->GetWeakPtr();
            }
            std::move(reply).Run(base::Value(base::DictValue().Set("profile", name)));
          }, weak_factory_.GetWeakPtr(), name, std::move(reply)));
    }
    ProfileManager* manager = g_browser_process->profile_manager();
    const ProfileName parsed = ParseProfileName(name);
    Profile* profile = LoadedProfile(name);
    if (!profile || profile->ShutdownStarted()) {
      return Fail(std::move(reply), "profile not loaded");
    }
    if (op == "info") {
      return std::move(reply).Run(base::Value(base::DictValue()
          .Set("name", name).Set("path", base::WideToUTF8(profile->GetPath().value()))
          .Set("offTheRecord", profile->IsOffTheRecord()).Set("destroyed", false)));
    }
    if (parsed.off_the_record) {
      return Fail(std::move(reply), "unsupported");
    }
    if (op == "fetchIcon") {
      return FetchIcon(profile, args, std::move(reply));
    }
    if (op == "clearBrowsingData") {
      base::DictValue request;
      if (const auto* types = args.FindList("types")) {
        request.Set("types", types->Clone());
      }
      request.Set("since", args.FindDouble("sinceMs").value_or(0));
      return Service(profile, "ac_browsing_data_clear", std::move(request), std::move(reply));
    }
    if (op == "delete") {
      if (profile->GetPath() == manager->user_data_dir().Append(ProfileManager::GetInitialProfileDir())) {
        return std::move(reply).Run(base::Value(base::DictValue().Set("deleted", false)));
      }
      return DeleteProfilePath(profile->GetPath(), DictReply(std::move(reply)));
    }
    return Fail(std::move(reply), "unsupported");
  }
  if (verb == "window.op") {
    if (op == "openExtensionView") {
      const std::string key = Text(args, "key");
      const std::string name = Text(args, "profile");
      const std::string kind = Text(args, "kind");
      if (key.empty() || Find(key) || (kind != "popup" && kind != "sidePanel")) {
        return Fail(std::move(reply), "invalid extension view request");
      }
      auto* profile = LoadedProfile(name);
      if (!profile || ProfilePathUnavailable(profile->GetOriginalProfile()->GetPath())) {
        return Fail(std::move(reply), "the extension profile is unavailable");
      }
      const std::string source = Text(args, "source");
      Browser* browser = nullptr;
      if (!source.empty()) {
        auto* page = Find(source);
        if (!page || IsExtensionView(page) || page->GetBrowserContext() != profile ||
            ParentFor(page) != window || !Shows(source)) {
          return Fail(std::move(reply), "the extension source page is unavailable");
        }
        browser = BrowserOf(page);
      } else {
        for (const auto& [candidate, placement] : hosted_) {
          if (placement.parent != window || candidate->GetProfile() != profile) continue;
          if (!browser) browser = candidate;
          if (!placement.shown.empty()) {
            browser = candidate;
            break;
          }
        }
      }
      auto* view = OpenExtensionView(browser, window, key, GURL(Text(args, "url")), kind == "popup");
      if (!view) return Fail(std::move(reply), "the extension view could not open in this profile");
      tabs_[key] = view;
      TabState::Bind(view, key)->NoteNavigation();
      TabEvents::Attach(view);
      StartExtensionView(view);
      return std::move(reply).Run(base::Value(base::DictValue().Set("tab", TabState::IdOf(view))));
    }
    if (op == "duplicateTab" || op == "restoreTab") {
      const std::string key = Text(args, "key");
      if (key.empty() || Find(key)) {
        return Fail(std::move(reply), "the new tab needs an unused key");
      }
      const std::string name = Text(args, "profile");
      Profile* profile = LoadedProfile(name);
      if (!profile) {
        return Fail(std::move(reply), "the destination profile is unavailable");
      }
      Browser* browser = BrowserFor(window, profile);
      if (!browser) {
        return Fail(std::move(reply), "the tab could not open");
      }
      std::unique_ptr<content::WebContents> contents;
      content::WebContents* restored = nullptr;
      if (op == "duplicateTab") {
        content::WebContents* source = Find(Text(args, "source"));
        if (!source || IsExtensionView(source) || source->GetBrowserContext() != profile) {
          return Fail(std::move(reply), "duplicate tabs only within the same profile");
        }
        contents = source->Clone();
      } else {
        auto saved = ardia::tab_restore_internal::UnpackNavigations(Text(args, "state"));
        if (!saved) {
          return std::move(reply).Run(base::Value(base::DictValue().Set("tab", base::Value())));
        }
        base::AutoReset<bool> creating(&creating_tab_, true);
        restored = chrome::AddRestoredTab(
            browser, saved->entries, browser->GetTabStripModel()->count(), saved->selected,
            std::string(), std::nullopt, false, false, base::TimeTicks::Now(),
            base::Time::Now(), nullptr, sessions::SerializedUserAgentOverride(), {},
            false, std::nullopt);
      }
      if (!restored && !contents) {
        return Fail(std::move(reply), "the tab could not open");
      }
      content::WebContents* raw = restored ? restored : contents.get();
      if (contents) {
        base::AutoReset<bool> creating(&creating_tab_, true);
        auto* model = browser->GetTabStripModel();
        model->InsertWebContentsAt(model->count(), std::move(contents), AddTabTypes::ADD_NONE);
      }
      profile_names_[profile] = name;
      hosted_[browser].profile_name = name;
      tabs_[key] = raw;
      TabState::Bind(raw, key)->NoteNavigation();
      TabEvents::Attach(raw);
      raw->GetController().LoadIfNecessary();
      return std::move(reply).Run(base::Value(base::DictValue().Set("tab", TabState::IdOf(raw))));
    }
    return Fail(std::move(reply), "unsupported");
  }
  if (verb == "engine.op") {
    if (op == "captureCapabilities") return std::move(reply).Run(CaptureCapabilities());
    if (op == "setScrollObserver") {
      auto enabled = args.FindBool("enabled");
      if (!enabled) return Fail(std::move(reply), "a boolean observer setting is required");
      if (*enabled && !EngineQuestionHandlerAvailable()) return Fail(std::move(reply), "unsupported");
      SetScrollObserver(*enabled);
      return std::move(reply).Run(base::Value(base::DictValue().Set("enabled", *enabled)));
    }
    if (op == "pageViewQuery") {
      auto view = ardiacore::linux_app::ParseDecimalUint64(Text(args, "view"));
      if (!view || !*view) return Fail(std::move(reply), "invalid page view");
      return std::move(reply).Run(PageViewQuery(PageForView(*view), Text(args, "query")));
    }
    if (op == "setPageScript") {
      const auto* script = args.Find("script");
      if (script && !script->is_string() && !script->is_none()) {
        return Fail(std::move(reply), "page script must be a string or null");
      }
      const std::string source = Text(args, "script");
      if (source.size() > 4 * 1024 * 1024) return Fail(std::move(reply), "page script is too large");
      ardia::desktop_page::SetPageScript(source);
      return std::move(reply).Run(base::Value(base::DictValue().Set("ok", true)));
    }
    if (op == "chromiumVersion") {
      return std::move(reply).Run(base::Value(std::string(version_info::GetVersionNumber())));
    }
    return Fail(std::move(reply), "unsupported");
  }
  content::WebContents* contents = Find(Text(args, "key"));
  if (!contents) {
    return Fail(std::move(reply), "no such tab");
  }
  Browser* browser = BrowserOf(contents);
  if (op == "nativeView") {
    if (args.FindInt("which").value_or(0) == 1) {
      HWND handle = DockedDevToolsView(contents);
      if (!handle) return std::move(reply).Run(base::Value());
      return std::move(reply).Run(base::Value(base::DictValue().Set("handle",
          base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(handle))))));
    }
    if (IsExtensionView(contents)) {
      HWND handle = ExtensionViewWindow(contents);
      if (args.FindInt("which").value_or(0) != 0 || !handle) return std::move(reply).Run(base::Value());
      return std::move(reply).Run(base::Value(base::DictValue().Set("handle",
          base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(handle))))));
    }
    if (args.FindInt("which").value_or(0) != 0 || !browser) {
      return std::move(reply).Run(base::Value());
    }
    auto current = hosted_.find(browser);
    if (current != hosted_.end() &&
        ((current->second.app_owned_placement && current->second.native_key != Text(args, "key")) ||
         browser->GetTabStripModel()->count() != 1)) {
      Browser* page = NewPage(window, Profile::FromBrowserContext(contents->GetBrowserContext()));
      if (!page || !MoveTab(contents, browser, page)) {
        return Fail(std::move(reply), "the page could not get its own native window");
      }
    }
    if (!PlaceTab(contents, window)) {
      return Fail(std::move(reply), "the page could not attach to this window");
    }
    browser = BrowserOf(contents);
    auto found = hosted_.find(browser);
    HWND handle = NativeWindow(browser);
    if (!handle || found == hosted_.end()) {
      return Fail(std::move(reply), "the page has no native window");
    }
    found->second.app_owned_placement = true;
    found->second.native_key = Text(args, "key");
    auto* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    if (index != TabStripModel::kNoTab && index != model->active_index()) {
      model->ActivateTabAt(index);
    }
    return std::move(reply).Run(base::Value(base::DictValue().Set("handle",
        base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(handle))))));
  }
  if (op == "captureBlocks") return CaptureBlocks(args, std::move(reply));
  if (op == "enterPip" || op == "exitPictureInPicture") {
    auto* state = TabState::FromWebContents(contents);
    if (!state) return Fail(std::move(reply), "the page is unavailable");
    if (op == "exitPictureInPicture") return state->ExitPictureInPicture(std::move(reply));
    auto click = args.FindDouble("clickTime");
    if (!click || !std::isfinite(*click) || *click < 0) return Fail(std::move(reply), "invalid PiP request");
    return state->EnterPictureInPicture(std::move(reply));
  }
  if (op == "devToolsCall") return CallDevToolsOp(contents, args, std::move(reply));
  if (op == "forwardWheel") return std::move(reply).Run(ForwardWheel(contents, args));
  if (op == "callPage" || op == "callFrame") {
    if (!CallPageScript(contents, Text(args, "kind"), Text(args, "json"),
                        op == "callFrame" ? Text(args, "frame") : std::string())) {
      return Fail(std::move(reply), "the page frame is unavailable");
    }
    return std::move(reply).Run(base::Value(base::DictValue().Set("ok", true)));
  }
  if (op == "tabState") {
    return std::move(reply).Run(base::Value(base::DictValue()
        .Set("asksBeforeLeaving", contents->NeedToFireBeforeUnload())
        .Set("hasDevTools", DevToolsWindow::GetInstanceForInspectedWebContents(contents) != nullptr)));
  }
  if (op == "askBeforeLeaving") {
    auto* state = TabState::FromWebContents(contents);
    if (!state) {
      return Fail(std::move(reply), "the page is unavailable");
    }
    return state->AskBeforeLeaving(base::BindOnce(
        [](ValueReply reply, bool leave) {
          std::move(reply).Run(base::Value(base::DictValue().Set("leave", leave)));
        }, std::move(reply)));
  }
  if (op == "passwordPrompt" || op == "resolvePasswordPrompt") {
    if (ParentFor(contents) != window || !EngineWindowAttached(window)) {
      return Fail(std::move(reply), "the password prompt belongs to another window");
    }
    auto prompt = ardiacore::linux_page_prompts::OpenPasswordPrompt(contents);
    if (op == "passwordPrompt") {
      return std::move(reply).Run(prompt ? base::Value(std::move(*prompt)) : base::Value());
    }
    if (args.contains("password")) {
      return Fail(std::move(reply), "Passwords never travel on the page command route");
    }
    const auto* offer = args.FindString("offer");
    if (!args.contains("offer") && prompt) offer = prompt->FindString("offer");
    const auto* action = args.FindString("action");
    if (!offer || !action) {
      return Fail(std::move(reply), "invalid password prompt answer");
    }
    base::DictValue edits;
    edits.Set("offer", *offer);
    if (const auto* username = args.Find("username")) {
      edits.Set("username", username->Clone());
    }
    base::ListValue answer;
    answer.Append(*action);
    answer.Append(std::move(edits));
    auto error = ardiacore::linux_page_prompts::ResolvePasswordPrompt(contents, answer);
    if (!error.empty()) {
      return Fail(std::move(reply), error);
    }
    return std::move(reply).Run(base::Value(base::DictValue().Set("ok", true)));
  }
  if (op == "autofillPrompt") {
    auto prompt = ardiacore::linux_page_prompts::OpenAutofillPrompt(contents);
    return std::move(reply).Run(prompt ? base::Value(std::move(*prompt)) : base::Value());
  }
  if (op == "resolveAutofillPrompt") {
    const auto* raw_id = args.FindString("promptId");
    const auto* action = args.FindString("action");
    int id = 0;
    if (!raw_id || !base::StringToInt(*raw_id, &id) || id <= 0 ||
        base::NumberToString(id) != *raw_id || !action) {
      return Fail(std::move(reply), "invalid autofill answer");
    }
    auto prompt = ardiacore::linux_page_prompts::OpenAutofillPrompt(contents);
    if (!prompt || prompt->FindInt("id") != id) {
      return Fail(std::move(reply), "the autofill prompt is no longer current");
    }
    base::ListValue answer;
    answer.Append(id);
    answer.Append(*action);
    auto error = ardiacore::linux_page_prompts::ResolveAutofillPrompt(contents, answer);
    if (!error.empty()) {
      return Fail(std::move(reply), error);
    }
    return std::move(reply).Run(base::Value(base::DictValue().Set("ok", true)));
  }
  if (op == "hasLiveFrame") {
    auto* frame = contents->GetPrimaryMainFrame();
    return std::move(reply).Run(base::Value(frame && frame->IsRenderFrameLive()));
  }
  if (op == "loadIfNeeded") {
    contents->GetController().LoadIfNecessary();
  } else if (op == "setZoom") {
    const double factor = args.FindDouble("factor").value_or(0);
    if (!std::isfinite(factor) || factor <= 0) {
      return Fail(std::move(reply), "the zoom factor must be positive");
    }
    zoom::ZoomController::FromWebContents(contents)->SetZoomLevel(blink::ZoomFactorToZoomLevel(factor));
  } else if (op == "closeDevTools") {
    if (auto* tools = DevToolsWindow::GetInTabWebContents(contents, nullptr)) {
      tools->ClosePage();
    }
  } else if (op == "exitFullscreen") {
    if (contents->IsFullscreen()) {
      contents->ExitFullscreen(false);
    }
  } else if (op == "devToolsLayout") {
    const double width = args.FindDouble("width").value_or(0);
    const double height = args.FindDouble("height").value_or(0);
    if (!std::isfinite(width) || !std::isfinite(height) || width < 0 || height < 0 || width > 32768 || height > 32768) {
      return Fail(std::move(reply), "invalid DevTools layout size");
    }
    DevToolsContentsResizingStrategy strategy;
    gfx::Rect tools, page, container(0, 0, static_cast<int>(width), static_cast<int>(height));
    if (DevToolsWindow::GetInTabWebContents(contents, &strategy) && DockedDevToolsView(contents)) {
      ApplyDevToolsContentsResizingStrategy(strategy, container, &tools, &page);
    } else {
      page = container;
    }
    return std::move(reply).Run(base::Value(base::DictValue().Set("devTools", Rect(tools)).Set("page", Rect(page))));
  } else if (op == "executeExtensionAction") {
    const auto* extension = EligibleExtension(contents->GetBrowserContext(), Text(args, "extensionId"));
    auto* runner = extensions::ExtensionActionRunner::GetForWebContents(contents);
    std::string action = "none";
    auto* context = contents->GetBrowserContext();
    auto* extension_action = extension ? extensions::ExtensionActionManager::Get(context)->GetExtensionAction(*extension) : nullptr;
    auto* panels = extensions::SidePanelService::Get(context);
    const bool has_panel = extension && panels && panels->HasSidePanelActionForTab(*extension, TabState::IdOf(contents));
    if (extension && runner && (extension_action || has_panel || runner->GetBlockedActions(extension->id()))) {
      switch (runner->RunAction(extension, true)) {
        case extensions::ExtensionAction::ShowAction::kShowPopup: action = "popup"; break;
        case extensions::ExtensionAction::ShowAction::kToggleSidePanel: action = "sidePanel"; break;
        case extensions::ExtensionAction::ShowAction::kNone: break;
      }
    }
    return std::move(reply).Run(base::Value(action));
  } else if (op == "actionStates") {
    const auto* ids = args.FindList("ids");
    if (!ids || ids->size() > 1024) {
      return Fail(std::move(reply), "invalid extension ids");
    }
    auto* context = contents->GetBrowserContext();
    base::DictValue states;
    for (const auto& id : *ids) {
      if (!id.is_string() || !ardia::linux_extensions::ValidExtensionId(id.GetString())) {
        return Fail(std::move(reply), "invalid extension id");
      }
      const auto* extension = EligibleExtension(context, id.GetString());
      auto* action = extension ? extensions::ExtensionActionManager::Get(context)->GetExtensionAction(*extension) : nullptr;
      if (!action) {
        continue;
      }
      const int tab = TabState::IdOf(contents);
      ardia::linux_extensions::ActionFacts facts;
      facts.title = action->GetTitle(tab);
      facts.badge = action->GetDisplayBadgeText(tab);
      facts.badge_color = action->GetBadgeBackgroundColor(tab);
      facts.badge_text_color = action->GetBadgeTextColor(tab);
      facts.popup = action->GetPopupUrl(tab).spec();
      facts.enabled = action->GetIsVisible(tab);
      gfx::Image icon = action->GetExplicitlySetIcon(tab);
      if (icon.IsEmpty()) {
        icon = action->GetDeclarativeIcon(tab);
      }
      if (!icon.IsEmpty()) {
        auto png = gfx::PNGCodec::EncodeBGRASkBitmap(icon.ToImageSkia()->GetRepresentation(2.0f).GetBitmap(), false);
        if (png) {
          facts.icon = "data:image/png;base64," + base::Base64Encode(*png);
        }
      }
      states.Set(id.GetString(), ardia::linux_extensions::ActionState(facts));
    }
    return std::move(reply).Run(base::Value(std::move(states)));
  } else if (op == "sidePanelUrl") {
    auto* context = contents->GetBrowserContext();
    const auto* extension = EligibleExtension(context, Text(args, "extensionId"));
    auto* service = extension ? extensions::SidePanelService::Get(context) : nullptr;
    if (!service) {
      return std::move(reply).Run(base::Value());
    }
    auto options = service->GetOptions(*extension, TabState::IdOf(contents));
    return std::move(reply).Run(options.path && options.enabled.value_or(false)
        ? base::Value(extension->GetResourceURL(*options.path).spec()) : base::Value());
  } else if (op == "noteShown") {
    ardiacore::NoteTabShownByHost(contents, args.FindBool("shown").value_or(false));
  } else if (op == "noteInShownSlot") {
    ardiacore::NoteTabInShownSlot(contents);
  } else {
    base::DictValue call = args.Clone();
    const std::string method = op == "reloadIgnoringCache" ? "forceReload"
        : op == "stop" ? "stopLoading" : op == "showDevToolsPanel" ? "showDevTools" : op;
    call.Set("method", method);
    if (auto answer = CallTab(contents, call)) {
      return std::move(reply).Run(base::Value(std::move(*answer)));
    }
    auto done = DictReply(std::move(reply));
    if (!CallTabMethod(contents, method, call, done)) {
      std::move(done).Run(Error("unsupported"));
    }
    return;
  }
  std::move(reply).Run(base::Value(base::DictValue().Set("ok", true)));
}

}
