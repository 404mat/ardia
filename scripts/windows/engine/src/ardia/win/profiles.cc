#include "ardia/win/profiles.h"

#include <optional>
#include <set>
#include <memory>
#include <vector>
#include <string>
#include <utility>

#include "ardia/win/private_sessions.h"
#include "ardia/win/host.h"
#include "ardia/win/tab_state.h"
#include "base/callback_list.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "chrome/browser/profiles/profile_manager_observer.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/weak_document_ptr.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/profiles/profile_metrics.h"
#include "chrome/browser/profiles/profile_attributes_storage.h"
#include "chrome/browser/profiles/delete_profile_helper.h"
#include "chrome/browser/profiles/nuke_profile_directory_utils.h"

namespace ardia_win {

namespace {

std::set<base::FilePath>& DeletingProfiles() {
  static base::NoDestructor<std::set<base::FilePath>> deleting;
  return *deleting;
}

constexpr char kDirectoryPrefix[] = "Ardia ";

constexpr char kEscape = '_';
constexpr char kHexDigits[] = "0123456789abcdef";

bool KeptAsIs(char c) {
  return (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-';
}

int HexValue(char c) {
  if (c >= '0' && c <= '9') {
    return c - '0';
  }
  if (c >= 'a' && c <= 'f') {
    return c - 'a' + 10;
  }
  return -1;
}

std::optional<std::string> UnescapedDirectory(std::string_view directory) {
  std::string name;
  for (size_t i = 0; i < directory.size(); ++i) {
    const char c = directory[i];
    if (KeptAsIs(c)) {
      name.push_back(c);
      continue;
    }
    if (c != kEscape || i + 2 >= directory.size()) {
      return std::nullopt;
    }
    const int high = HexValue(directory[i + 1]);
    const int low = HexValue(directory[i + 2]);
    if (high < 0 || low < 0) {
      return std::nullopt;
    }
    name.push_back(static_cast<char>(high * 16 + low));
    i += 2;
  }
  return name;
}

void Deliver(std::string name,
             bool off_the_record,
             base::OnceCallback<void(Profile*)> callback,
             Profile* profile) {
  if (profile && ProfilePathUnavailable(profile->GetOriginalProfile()->GetPath())) {
    return std::move(callback).Run(nullptr);
  }
  if (profile && off_the_record) {
    PrivateSessions::Get()->Open(name, profile, std::move(callback));
    return;
  }
  std::move(callback).Run(profile);
}

}

ProfileName ParseProfileName(std::string_view name,
                             std::string_view empty_original) {
  ProfileName parsed;
  size_t at = name.find('@');
  std::string_view original = name;
  if (at != std::string_view::npos) {
    parsed.off_the_record = true;
    original = name.substr(at + 1);
  }
  if (original.empty()) {
    original = empty_original;
  }
  if (original.empty()) {
    return parsed;
  }
  parsed.directory = kDirectoryPrefix;
  for (char c : original) {
    if (KeptAsIs(c)) {
      parsed.directory.push_back(c);
    } else {
      const unsigned char byte = static_cast<unsigned char>(c);
      parsed.directory.push_back(kEscape);
      parsed.directory.push_back(kHexDigits[byte >> 4]);
      parsed.directory.push_back(kHexDigits[byte & 0xf]);
    }
  }
  return parsed;
}

base::FilePath ProfilePath(const ProfileName& name) {
  ProfileManager* manager = g_browser_process->profile_manager();
  if (name.directory.empty()) {
    return manager->user_data_dir().Append(
        ProfileManager::GetInitialProfileDir());
  }
  return manager->user_data_dir().Append(base::UTF8ToWide(name.directory));
}

bool ProfilePathUnavailable(const base::FilePath& path) {
  return DeletingProfiles().contains(path) || IsProfileDirectoryMarkedForDeletion(path);
}

namespace {

class ProfileDeletion : public ProfileObserver, public ProfileManagerObserver,
                        public std::enable_shared_from_this<ProfileDeletion> {
 public:
  ProfileDeletion(base::FilePath path, Reply reply)
      : path_(std::move(path)), reply_(std::move(reply)) {}

  ~ProfileDeletion() override = default;

  void OnProfileWillBeDestroyed(Profile* profile) override {
    Host::Get()->ForgetProfile(profile);
    observation_.Reset();
  }

  void OnProfileMarkedForPermanentDeletion(Profile* profile) override {
    if (profile && profile->GetPath() == path_) TryFinishDeletion();
  }

  void OnDeletionCancelled(const base::FilePath& path) {
    if (path == path_) Fail("Chromium cancelled the profile deletion");
  }

  void OnProfileManagerDestroying() override {
    mark_observation_.Reset();
    Fail("the profile manager stopped before confirming deletion");
  }

  void Start() {
    auto* manager = g_browser_process->profile_manager();
    Profile* original = manager->GetProfileByPath(path_);
    if (!original || original->ShutdownStarted() || Host::Get()->ProfileHasForeignOwners(original)) {
      return Fail("the profile has another live owner or is unavailable");
    }
    original_ = original->GetWeakPtr();
    observation_.Observe(original);
    for (const auto& contents : Host::Get()->ProfilePages(original)) {
      if (contents && contents->GetPrimaryMainFrame()) {
        pages_.push_back({contents, contents->GetPrimaryMainFrame()->GetWeakDocumentPtr()});
      }
    }
    ConfirmNext();
  }

 private:
  struct Page {
    base::WeakPtr<content::WebContents> contents;
    content::WeakDocumentPtr document;
  };

  bool Running() const {
    return EngineApiStatus() == ARDIA_ENGINE_OK && original_ && !original_->ShutdownStarted();
  }

  void Finish(base::DictValue answer) {
    if (!reply_) return;
    auto keep_alive = std::move(pending_mark_);
    deletion_cancelled_ = {};
    mark_observation_.Reset();
    observation_.Reset();
    DeletingProfiles().erase(path_);
    Reply reply = std::move(reply_);
    std::move(reply).Run(std::move(answer));
  }

  void Fail(std::string_view message) { Finish(Error(message)); }

  void ConfirmNext() {
    if (!Running()) return Fail("the profile deletion was interrupted");
    if (Host::Get()->ProfileHasForeignOwners(original_.get())) {
      return Fail("the profile has another live owner");
    }
    if (next_ == pages_.size()) return Retire();
    auto& page = pages_[next_];
    if (!page.contents) return NextPage();
    if (page.document.AsRenderFrameHostIfValid() != page.contents->GetPrimaryMainFrame()) {
      return Fail("a profile page changed during deletion; try again");
    }
    auto* state = TabState::FromWebContents(page.contents.get());
    if ((state && state->closing_after_unload()) || !page.contents->NeedToFireBeforeUnload()) return NextPage();
    auto* host = Host::Get();
    if (!state || state->key().empty() || !host->CanPresentProfileQuestion(page.contents.get())) {
      return Fail("the page that needs confirmation cannot be shown");
    }
    if (!host->Shows(state->key()) || ::GetForegroundWindow() != host->ParentFor(page.contents.get())) {
      const auto now = base::TimeTicks::Now();
      if (presentation_deadline_.is_null()) {
        presentation_deadline_ = now + base::Seconds(5);
        Emit("bridge", base::DictValue().Set("event", "activation").Set("key", state->key())
            .Set("reason", "profileDeletion"));
      } else if (now >= presentation_deadline_) {
        return Fail("the page that needs confirmation did not become visible");
      }
      return QueueConfirm(base::Milliseconds(50));
    }
    state->AskBeforeLeaving(base::BindOnce([](std::shared_ptr<ProfileDeletion> request, bool leave) {
      if (!leave) return request->Fail("a page refused to close; the profile was kept");
      request->NextPage();
    }, shared_from_this()));
  }

  void NextPage() {
    ++next_;
    presentation_deadline_ = base::TimeTicks();
    QueueConfirm(base::TimeDelta());
  }

  void QueueConfirm(base::TimeDelta delay) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce([](std::shared_ptr<ProfileDeletion> request) {
          request->ConfirmNext();
        }, shared_from_this()), delay);
  }

  void Retire() {
    if (!Running()) return Fail("the profile deletion was interrupted");
    for (const auto& page : pages_) {
      if (page.contents && page.document.AsRenderFrameHostIfValid() != page.contents->GetPrimaryMainFrame()) {
        return Fail("a profile page changed during deletion; try again");
      }
      auto* state = page.contents ? TabState::FromWebContents(page.contents.get()) : nullptr;
      if (page.contents && page.contents->NeedToFireBeforeUnload() &&
          !(state && state->closing_after_unload()) && !(state && state->HasLeaveApproval())) {
        return Fail("a page close confirmation expired; try again");
      }
    }
    for (const auto& page : pages_) {
      if (page.contents) Host::Get()->CloseProfilePage(page.contents.get());
    }
    deadline_ = base::TimeTicks::Now() + base::Seconds(20);
    WaitForPages();
  }

  void WaitForPages() {
    if (EngineApiStatus() != ARDIA_ENGINE_OK) return Fail("the profile deletion was interrupted");
    if (!original_) return RequestDeletion();
    if (original_->ShutdownStarted()) return Wait();
    if (Host::Get()->ProfileHasForeignOwners(original_.get())) {
      return Fail("the profile has another live owner");
    }
    if (!Host::Get()->ProfilePages(original_.get()).empty()) return Wait();
    PrivateSessions::Get()->ReleaseProfile(original_.get());
    if (!original_) return RequestDeletion();
    if (!original_->GetAllOffTheRecordProfiles().empty()) return Wait();
    RequestDeletion();
  }

  void TryFinishDeletion() {
    if (!reply_ || !IsProfileDirectoryMarkedForDeletion(path_)) return;
    if (original_) Host::Get()->ForgetProfile(original_.get());
    Finish(base::DictValue().Set("deleted", true));
  }

  void RequestDeletion() {
    auto* manager = g_browser_process->profile_manager();
    mark_observation_.Observe(manager);
    deletion_cancelled_ = AddProfileDeletionCancelledCallback(
        base::BindRepeating(&ProfileDeletion::OnDeletionCancelled, base::Unretained(this)));
    pending_mark_ = shared_from_this();
    manager->GetDeleteProfileHelper().MaybeScheduleProfileForDeletion(
        path_, base::BindOnce([](std::shared_ptr<ProfileDeletion> request, Profile*) {
          request->TryFinishDeletion();
        }, shared_from_this()), ProfileMetrics::DELETE_PROFILE_SETTINGS);
    TryFinishDeletion();
  }

  void Wait() {
    if (base::TimeTicks::Now() >= deadline_) {
      return Fail("the profile still has live pages or private sessions; try again");
    }
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce([](std::shared_ptr<ProfileDeletion> request) {
          request->WaitForPages();
        }, shared_from_this()), base::Milliseconds(50));
  }

  base::FilePath path_;
  Reply reply_;
  base::CallbackListSubscription deletion_cancelled_;
  std::shared_ptr<ProfileDeletion> pending_mark_;
  base::WeakPtr<Profile> original_;
  base::TimeTicks deadline_;
  base::TimeTicks presentation_deadline_;
  std::vector<Page> pages_;
  size_t next_ = 0;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
  base::ScopedObservation<ProfileManager, ProfileManagerObserver> mark_observation_{this};
};

}

void DeleteProfilePath(const base::FilePath& path, Reply reply) {
  auto* manager = g_browser_process->profile_manager();
  if (path == manager->user_data_dir().Append(ProfileManager::GetInitialProfileDir())) {
    return std::move(reply).Run(Error("the default profile cannot be deleted"));
  }
  if (!DeletingProfiles().insert(path).second) {
    return std::move(reply).Run(Error("this profile is already being deleted"));
  }
  std::make_shared<ProfileDeletion>(path, std::move(reply))->Start();
}

void WithProfile(std::string_view name,
                 base::OnceCallback<void(Profile*)> callback,
                 std::string_view empty_original) {
  ProfileName parsed = ParseProfileName(name, empty_original);
  ProfileManager* manager = g_browser_process->profile_manager();
  base::FilePath path = ProfilePath(parsed);
  if (ProfilePathUnavailable(path)) {
    std::move(callback).Run(nullptr);
    return;
  }
  if (Profile* loaded = manager->GetProfileByPath(path)) {
    Deliver(std::string(name), parsed.off_the_record, std::move(callback),
            loaded);
    return;
  }
  manager->CreateProfileAsync(
      path,
      base::BindOnce(&Deliver, std::string(name), parsed.off_the_record,
                     std::move(callback)));
}

std::string NameOfProfilePath(const base::FilePath& path) {
  std::string directory = base::WideToUTF8(path.BaseName().value());
  std::string_view prefix = kDirectoryPrefix;
  if (!directory.starts_with(prefix)) {
    return std::string();
  }
  std::string_view escaped = std::string_view(directory).substr(prefix.size());
  return UnescapedDirectory(escaped).value_or(std::string(escaped));
}

std::string NameOfProfile(Profile* profile) {
  if (!profile) {
    return std::string();
  }
  std::string original =
      NameOfProfilePath(profile->GetOriginalProfile()->GetPath());
  if (profile->IsOffTheRecord()) {
    return "private@" + original;
  }
  return original;
}

}
