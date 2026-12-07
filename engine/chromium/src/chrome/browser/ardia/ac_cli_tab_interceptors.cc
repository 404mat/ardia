// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_tab_interceptors.h"

#include <cstdint>
#include <deque>
#include <filesystem>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <system_error>
#include <utility>
#include <vector>

#include "ardia/core/ac_content_hooks.h"
#include "ardia/core/ac_hooks.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_owned_tabs.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors_policy.h"
#include "chrome/browser/chrome_select_file_policy.h"
#include "components/download/content/public/all_download_item_notifier.h"
#include "components/download/public/common/download_interrupt_reasons.h"
#include "components/download/public/common/download_item.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/download_item_utils.h"
#include "content/public/browser/download_manager.h"
#include "content/public/browser/file_select_listener.h"
#include "content/public/browser/javascript_dialog_manager.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "third_party/blink/public/mojom/choosers/file_chooser.mojom.h"

namespace ardia {
namespace {

const char* DialogTypeName(content::JavaScriptDialogType type) {
  switch (type) {
    case content::JAVASCRIPT_DIALOG_TYPE_ALERT:
      return "alert";
    case content::JAVASCRIPT_DIALOG_TYPE_CONFIRM:
      return "confirm";
    case content::JAVASCRIPT_DIALOG_TYPE_PROMPT:
      return "prompt";
  }
  return "alert";
}

const char* DownloadStateName(const download::DownloadItem& item) {
  switch (item.GetState()) {
    case download::DownloadItem::COMPLETE:
      return "complete";
    case download::DownloadItem::CANCELLED:
      return "cancelled";
    case download::DownloadItem::INTERRUPTED:
      return "interrupted";
    default:
      return "in_progress";
  }
}

class TabInterceptorHost
    : public content::WebContentsUserData<TabInterceptorHost>,
      public content::WebContentsObserver,
      public content::JavaScriptDialogManager,
      public download::AllDownloadItemNotifier::Observer {
 public:
  ~TabInterceptorHost() override { CancelAllPendingDialogs("closed"); }

  static TabInterceptorHost* MaybeFor(content::WebContents* contents) {
    if (!contents || contents->IsBeingDestroyed() ||
        CliTabRefusal(contents).has_value()) {
      return nullptr;
    }
    if (TabInterceptorHost* existing = FromWebContents(contents)) {
      return existing;
    }
    if (!IsCliOwnedTab(contents)) {
      return nullptr;
    }
    CreateForWebContents(contents);
    TabInterceptorHost* created = FromWebContents(contents);
    created->SetPolicy(OwnedTabDefaultInterceptorPolicy());
    return created;
  }

  static TabInterceptorHost* GetOrCreateFor(content::WebContents* contents) {
    CreateForWebContents(contents);
    return FromWebContents(contents);
  }

  const TabInterceptorPolicy& policy() const { return policy_; }

  void SetPolicy(TabInterceptorPolicy policy) {
    policy_ = std::move(policy);
    if (policy_.dialog.mode != DialogPolicyMode::kQueue) {
      CancelAllPendingDialogs("policy_changed");
    }
    EnsureDownloadNotifier();
  }

  bool DialogActive() const {
    return policy_.dialog.mode != DialogPolicyMode::kOff;
  }

  bool FileChooserActive() const {
    return policy_.file_chooser.mode != FileChooserPolicyMode::kOff;
  }

  bool PermissionActive() const {
    return policy_.permission.mode != PermissionPolicyMode::kOff;
  }

  bool AllowsPermissionKinds(const std::vector<std::string_view>& kinds) const {
    if (policy_.permission.mode != PermissionPolicyMode::kAllowlist ||
        kinds.empty()) {
      return false;
    }
    for (std::string_view kind : kinds) {
      if (kind.empty() || !IsNonSensitivePermissionKind(kind) ||
          !policy_.permission.allow.contains(std::string(kind))) {
        return false;
      }
    }
    return true;
  }

  bool AnswerDialog(int64_t id,
                    bool accept,
                    const std::string& prompt_text,
                    std::string* error) {
    auto it = pending_.find(id);
    if (it == pending_.end()) {
      if (error) *error = "no pending dialog with that id";
      return false;
    }
    PendingDialog pending = std::move(it->second);
    pending_.erase(it);
    pending.timer->Stop();
    MarkAnswered(id, accept, prompt_text, "answered");
    if (pending.callback) {
      std::move(pending.callback).Run(accept, base::UTF8ToUTF16(prompt_text));
    }
    return true;
  }

  bool HandleFileChooser(content::RenderFrameHost* frame,
                         scoped_refptr<content::FileSelectListener>* listener,
                         const blink::mojom::FileChooserParams& params) {
    if (!FileChooserActive() || !frame || !listener || !*listener ||
        !frame->IsActive()) {
      return false;
    }
    if (!ChromeSelectFilePolicy(web_contents()).CanOpenSelectFileDialog()) {
      (*listener)->FileSelectionCanceled();
      return true;
    }
    using Mode = blink::mojom::FileChooserParams::Mode;
    if (policy_.file_chooser.mode == FileChooserPolicyMode::kCancel ||
        params.mode == Mode::kSave || params.mode == Mode::kUploadFolder) {
      (*listener)->FileSelectionCanceled();
      return true;
    }
    std::vector<blink::mojom::FileChooserFileInfoPtr> chosen;
    for (const std::string& raw : policy_.file_chooser.files) {
      if (!ValidateInterceptorRegularFile(raw, nullptr)) {
        chosen.clear();
        break;
      }
      base::FilePath path = base::FilePath::FromUTF8Unsafe(raw);
      chosen.push_back(blink::mojom::FileChooserFileInfo::NewNativeFile(
          blink::mojom::NativeFileInfo::New(path, std::u16string(),
                                            std::vector<std::u16string>())));
      if (params.mode == Mode::kOpen) {
        break;
      }
    }
    if (policy_.file_chooser.once) {
      policy_.file_chooser.mode = FileChooserPolicyMode::kCancel;
      policy_.file_chooser.files.clear();
    }
    const bool fits = params.mode == Mode::kOpenMultiple
                          ? !chosen.empty()
                          : chosen.size() == 1 && params.mode == Mode::kOpen;
    if (fits) {
      (*listener)->FileSelected(std::move(chosen), base::FilePath(), params.mode);
    } else {
      (*listener)->FileSelectionCanceled();
    }
    return true;
  }

  base::DictValue Snapshot() const {
    base::DictValue out;
    out.Set("policy", SerializeInterceptorPolicy(policy_));
    base::ListValue dialog_list;
    for (const CapturedDialog& d : dialogs_) {
      dialog_list.Append(SerializeCapturedDialog(d));
    }
    out.Set("dialogs", std::move(dialog_list));
    base::ListValue download_list;
    for (const CapturedDownload& dl : downloads_) {
      download_list.Append(SerializeCapturedDownload(dl));
    }
    out.Set("downloads", std::move(download_list));
    out.Set("pendingDialogs", static_cast<int>(pending_.size()));
    return out;
  }

  void RunJavaScriptDialog(content::WebContents* web_contents,
                           content::RenderFrameHost* render_frame_host,
                           content::JavaScriptDialogType dialog_type,
                           const std::u16string& message_text,
                           const std::u16string& default_prompt_text,
                           DialogClosedCallback callback,
                           bool* did_suppress_message) override {
    if (did_suppress_message) *did_suppress_message = false;
    HandleDialog(DialogTypeName(dialog_type), base::UTF16ToUTF8(message_text),
                 base::UTF16ToUTF8(default_prompt_text),
                 render_frame_host
                     ? render_frame_host->GetLastCommittedURL().spec()
                     : std::string(),
                 std::move(callback));
  }

  void RunBeforeUnloadDialog(content::WebContents* web_contents,
                             content::RenderFrameHost* render_frame_host,
                             bool is_reload,
                             DialogClosedCallback callback) override {
    HandleDialog("beforeunload", std::string(), std::string(),
                 render_frame_host
                     ? render_frame_host->GetLastCommittedURL().spec()
                     : std::string(),
                 std::move(callback));
  }

  void CancelDialogs(content::WebContents* web_contents,
                     bool reset_state) override {
    CancelAllPendingDialogs("cancelled");
  }

  void WebContentsDestroyed() override {
    download_notifier_.reset();
    CancelAllPendingDialogs("closed");
  }

  void DidFinishNavigation(content::NavigationHandle* navigation) override {
    if (navigation->HasCommitted() && !navigation->IsSameDocument() &&
        navigation->IsInPrimaryMainFrame()) {
      CancelAllPendingDialogs("navigated");
    }
  }

  void OnDownloadCreated(content::DownloadManager* manager,
                         download::DownloadItem* item) override {
    TrackDownload(item, true);
  }

  void OnDownloadUpdated(content::DownloadManager* manager,
                         download::DownloadItem* item) override {
    TrackDownload(item, false);
  }

 private:
  friend class content::WebContentsUserData<TabInterceptorHost>;

  struct PendingDialog {
    DialogClosedCallback callback;
    std::unique_ptr<base::OneShotTimer> timer;
  };

  explicit TabInterceptorHost(content::WebContents* contents)
      : content::WebContentsUserData<TabInterceptorHost>(*contents),
        content::WebContentsObserver(contents) {}

  void EnsureDownloadNotifier() {
    if (policy_.download.mode == DownloadPolicyMode::kOff) {
      download_notifier_.reset();
      return;
    }
    if (download_notifier_ || !web_contents() ||
        !web_contents()->GetBrowserContext()) {
      return;
    }
    content::DownloadManager* manager =
        web_contents()->GetBrowserContext()->GetDownloadManager();
    if (manager) {
      download_notifier_ =
          std::make_unique<download::AllDownloadItemNotifier>(manager, this);
    }
  }

  void HandleDialog(std::string kind,
                    std::string message,
                    std::string default_prompt,
                    std::string url,
                    DialogClosedCallback callback) {
    const int64_t id = next_dialog_id_++;
    CapturedDialog entry;
    entry.id = id;
    entry.kind = std::move(kind);
    entry.message = std::move(message);
    entry.default_prompt = std::move(default_prompt);
    entry.url = std::move(url);
    if (dialogs_.size() >= kMaxCapturedDialogs) {
      dialogs_.pop_front();
    }
    if (policy_.dialog.mode == DialogPolicyMode::kAuto ||
        policy_.dialog.mode == DialogPolicyMode::kOff) {
      entry.answered = true;
      entry.accepted = policy_.dialog.accept;
      entry.prompt_text = policy_.dialog.prompt_text;
      entry.resolution = "auto";
      dialogs_.push_back(std::move(entry));
      std::move(callback).Run(policy_.dialog.accept,
                              base::UTF8ToUTF16(policy_.dialog.prompt_text));
      return;
    }
    dialogs_.push_back(std::move(entry));
    auto timer = std::make_unique<base::OneShotTimer>();
    timer->Start(FROM_HERE, base::Milliseconds(policy_.dialog.timeout_ms),
                 base::BindOnce(&TabInterceptorHost::OnDialogTimeout,
                                weak_factory_.GetWeakPtr(), id));
    pending_[id] = PendingDialog{std::move(callback), std::move(timer)};
  }

  void OnDialogTimeout(int64_t id) {
    auto it = pending_.find(id);
    if (it == pending_.end()) {
      return;
    }
    PendingDialog pending = std::move(it->second);
    pending_.erase(it);
    MarkAnswered(id, false, std::string(), "timeout");
    if (pending.callback) {
      std::move(pending.callback).Run(false, std::u16string());
    }
  }

  void CancelAllPendingDialogs(const char* reason) {
    auto pending = std::move(pending_);
    pending_.clear();
    for (auto& [id, entry] : pending) {
      if (entry.timer) {
        entry.timer->Stop();
      }
      MarkAnswered(id, false, std::string(), reason);
      if (entry.callback) {
        std::move(entry.callback).Run(false, std::u16string());
      }
    }
  }

  void MarkAnswered(int64_t id,
                    bool accepted,
                    const std::string& prompt_text,
                    const char* resolution) {
    for (CapturedDialog& d : dialogs_) {
      if (d.id == id) {
        d.answered = true;
        d.accepted = accepted;
        d.prompt_text = prompt_text;
        d.resolution = resolution;
        return;
      }
    }
  }

  void TrackDownload(download::DownloadItem* item, bool created) {
    if (!item || policy_.download.mode == DownloadPolicyMode::kOff ||
        content::DownloadItemUtils::GetWebContents(item) != web_contents()) {
      return;
    }
    if (created && policy_.download.mode == DownloadPolicyMode::kCancel) {
      item->Cancel(false);
    }
    CapturedDownload record;
    record.guid = item->GetGuid();
    record.url = item->GetURL().spec();
    record.filename = item->GetSuggestedFilename().empty()
                          ? item->GetTargetFilePath().BaseName().AsUTF8Unsafe()
                          : item->GetSuggestedFilename();
    record.state = DownloadStateName(*item);
    record.path = item->GetTargetFilePath().AsUTF8Unsafe();
    record.bytes_received = item->GetReceivedBytes();
    if (item->GetLastReason() != download::DOWNLOAD_INTERRUPT_REASON_NONE) {
      record.error =
          download::DownloadInterruptReasonToString(item->GetLastReason());
    }
    if (policy_.download.mode == DownloadPolicyMode::kRedirect &&
        item->GetState() == download::DownloadItem::COMPLETE &&
        !record.path.empty() && !redirected_guids_.contains(record.guid)) {
      RedirectCompletedDownload(item, &record);
    }
    for (CapturedDownload& existing : downloads_) {
      if (existing.guid == record.guid) {
        if (!existing.path.empty() && redirected_guids_.contains(record.guid)) {
          record.path = existing.path;
        }
        existing = std::move(record);
        return;
      }
    }
    if (downloads_.size() >= kMaxCapturedDownloads) {
      downloads_.pop_front();
    }
    downloads_.push_back(std::move(record));
  }

  void RedirectCompletedDownload(download::DownloadItem* item,
                                 CapturedDownload* record) {
    std::string dir_error;
    if (!ValidateInterceptorDirectory(policy_.download.directory, &dir_error)) {
      record->error = dir_error;
      item->DeleteFile(base::DoNothing());
      return;
    }
    const std::filesystem::path src(item->GetTargetFilePath().AsUTF8Unsafe());
    const std::string safe_name = SanitizeDownloadFilename(
        record->filename.empty() ? src.filename().string() : record->filename);
    const std::filesystem::path dst_dir(policy_.download.directory);
    std::filesystem::path dst = dst_dir / safe_name;
    std::error_code ec;
    for (int n = 1; std::filesystem::exists(dst, ec) && n < 1000; ++n) {
      dst = dst_dir / (base::NumberToString(n) + "-" + safe_name);
    }
    std::filesystem::rename(src, dst, ec);
    if (ec) {
      ec.clear();
      std::filesystem::copy_file(src, dst, ec);
      if (!ec) {
        std::error_code rm_ec;
        std::filesystem::remove(src, rm_ec);
      }
    }
    if (!ec) {
      redirected_guids_.insert(record->guid);
      record->path = dst.string();
    } else {
      record->error = ec.message();
    }
  }

  TabInterceptorPolicy policy_;
  int64_t next_dialog_id_ = 1;
  std::deque<CapturedDialog> dialogs_;
  std::map<int64_t, PendingDialog> pending_;
  std::deque<CapturedDownload> downloads_;
  std::set<std::string> redirected_guids_;
  std::unique_ptr<download::AllDownloadItemNotifier> download_notifier_;
  base::WeakPtrFactory<TabInterceptorHost> weak_factory_{this};
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(TabInterceptorHost);

content::JavaScriptDialogManager* AgentJavaScriptDialogManagerHook(
    content::WebContents* source) {
  TabInterceptorHost* host = TabInterceptorHost::MaybeFor(source);
  return host && host->DialogActive() ? host : nullptr;
}

bool AgentFileChooserHook(content::RenderFrameHost* frame,
                          scoped_refptr<content::FileSelectListener>* listener,
                          const blink::mojom::FileChooserParams& params) {
  content::WebContents* contents =
      frame ? content::WebContents::FromRenderFrameHost(frame) : nullptr;
  TabInterceptorHost* host = TabInterceptorHost::MaybeFor(contents);
  return host && host->HandleFileChooser(frame, listener, params);
}

bool AgentAllowsBackgroundFileChooserHook(content::WebContents* contents) {
  TabInterceptorHost* host = TabInterceptorHost::MaybeFor(contents);
  return host && host->FileChooserActive();
}

}

void InstallCliTabInterceptors() {
  g_ardia_agent_javascript_dialog_manager = &AgentJavaScriptDialogManagerHook;
  g_ardia_agent_file_chooser = &AgentFileChooserHook;
  g_ardia_agent_allows_background_file_chooser =
      &AgentAllowsBackgroundFileChooserHook;
}

std::optional<bool> EvaluateAgentPermissionDecision(
    content::WebContents* contents,
    const std::vector<std::string_view>& kinds) {
  TabInterceptorHost* host = TabInterceptorHost::MaybeFor(contents);
  if (!host || !host->PermissionActive()) {
    return std::nullopt;
  }
  return host->AllowsPermissionKinds(kinds);
}

base::expected<base::DictValue, std::string> SetTabInterceptors(
    content::WebContents* contents,
    const base::DictValue& args) {
  auto* host = TabInterceptorHost::GetOrCreateFor(contents);
  TabInterceptorPolicy next = host->policy();
  std::string error;
  if (!ParseInterceptorPolicyPatch(args, &next, true, &error)) {
    return base::unexpected(std::move(error));
  }
  host->SetPolicy(std::move(next));
  return host->Snapshot();
}

base::expected<base::DictValue, std::string> GetTabInterceptors(
    content::WebContents* contents) {
  if (auto* host = TabInterceptorHost::MaybeFor(contents)) {
    return host->Snapshot();
  }
  base::DictValue empty;
  empty.Set("policy", SerializeInterceptorPolicy(TabInterceptorPolicy()));
  empty.Set("dialogs", base::ListValue());
  empty.Set("downloads", base::ListValue());
  empty.Set("pendingDialogs", 0);
  return empty;
}

base::expected<base::DictValue, std::string> AnswerTabDialog(
    content::WebContents* contents,
    int64_t id,
    bool accept,
    const std::string& prompt_text) {
  auto* host = TabInterceptorHost::MaybeFor(contents);
  if (!host) {
    return base::unexpected("no pending dialog on this tab");
  }
  std::string error;
  if (!host->AnswerDialog(id, accept, prompt_text, &error)) {
    return base::unexpected(std::move(error));
  }
  return host->Snapshot();
}

}
