// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_tab_interceptors.h"

#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/task_traits.h"
#include "base/task/thread_pool.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors_fs.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors_policy.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/select_file_policy/chrome_select_file_policy.h"
#include "components/enterprise/buildflags/buildflags.h"
#include "components/permissions/permission_prompt.h"
#include "components/permissions/permission_request.h"
#include "components/permissions/permission_util.h"
#include "components/permissions/request_type.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "url/origin.h"

#if BUILDFLAG(ENTERPRISE_CLOUD_CONTENT_ANALYSIS)
#include "chrome/browser/enterprise/connectors/analysis/content_analysis_delegate.h"
#endif

namespace ardia {
namespace {

const char* PermissionKindName(permissions::RequestType type) {
  using permissions::RequestType;
  switch (type) {
    case RequestType::kSensors:
      return "sensors";
    case RequestType::kKeyboardLock:
      return "keyboardLock";
    default:
      return nullptr;
  }
}

bool RequestsSupportTemporaryGrants(
    permissions::PermissionPrompt::Delegate* delegate) {
  if (!delegate || delegate->Requests().empty()) {
    return false;
  }
  for (const auto& request : delegate->Requests()) {
    if (!permissions::PermissionUtil::DoesSupportTemporaryGrants(
            request->GetContentSettingsType())) {
      return false;
    }
  }
  return true;
}

class AgentPermissionPrompt : public permissions::PermissionPrompt {
 public:
  AgentPermissionPrompt(Delegate* delegate, bool allow)
      : delegate_(delegate), allow_(allow) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(&AgentPermissionPrompt::Decide,
                       weak_factory_.GetWeakPtr()));
  }

  ~AgentPermissionPrompt() override = default;

  bool UpdateAnchor() override { return true; }
  TabSwitchingBehavior GetTabSwitchingBehavior() override {
    return TabSwitchingBehavior::kKeepPromptAlive;
  }
  permissions::PermissionPromptDisposition GetPromptDisposition()
      const override {
    return permissions::PermissionPromptDisposition::CUSTOM_MODAL_DIALOG;
  }
  bool IsAskPrompt() const override { return true; }
  std::optional<gfx::Rect> GetViewBoundsInScreen() const override {
    return std::nullopt;
  }
  std::vector<permissions::ElementAnchoredBubbleVariant> GetPromptVariants()
      const override {
    return {};
  }
  std::optional<permissions::feature_params::PermissionElementPromptPosition>
  GetPromptPosition() const override {
    return std::nullopt;
  }

 private:
  void Decide() {
    if (!delegate_ || delegate_->GetCurrentPrompt() != this) {
      return;
    }
    const PromptOptions options(std::monostate{});
    if (allow_ && RequestsSupportTemporaryGrants(delegate_)) {
      delegate_->AcceptThisTime(options);
    } else {
      ScopedAgentPermissionIgnore suppress(
          delegate_->GetAssociatedWebContents());
      delegate_->Ignore(options);
    }
  }

  raw_ptr<Delegate> delegate_;
  bool allow_;
  base::WeakPtrFactory<AgentPermissionPrompt> weak_factory_{this};
};

content::WebContents* ValidTabForInterceptor(const base::DictValue& args,
                                             std::string* error) {
  std::optional<int> tab = args.FindInt("tab");
  content::WebContents* contents = tab ? TabWithId(*tab) : nullptr;
  if (!contents || contents->IsBeingDestroyed()) {
    *error = "no such tab";
    return nullptr;
  }
  if (std::optional<std::string> refused = CliTabRefusal(contents)) {
    *error = std::move(*refused);
    return nullptr;
  }
  return contents;
}

std::string ValidateInterceptorPathsOnPool(
    std::vector<std::string> files,
    std::string directory) {
  std::string error;
  for (const std::string& p : files) {
    if (!ValidateInterceptorRegularFile(p, &error)) {
      return error;
    }
  }
  if (!directory.empty() && !ValidateInterceptorDirectory(directory, &error)) {
    return error;
  }
  return std::string();
}

}

std::unique_ptr<permissions::PermissionPrompt> MaybeCreateAgentPermissionPrompt(
    content::WebContents* contents,
    permissions::PermissionPrompt::Delegate* delegate) {
  if (!contents || contents->IsBeingDestroyed() ||
      CliTabRefusal(contents).has_value()) {
    return nullptr;
  }
  content::RenderFrameHost* main = contents->GetPrimaryMainFrame();
  if (!main || CliFrameRefused(main)) {
    return nullptr;
  }
  std::vector<std::string_view> kinds;
  if (delegate) {
    kinds.reserve(delegate->Requests().size());
    for (const auto& request : delegate->Requests()) {
      const char* kind = PermissionKindName(request->request_type());
      kinds.push_back(kind ? std::string_view(kind) : std::string_view());
    }
  }
  std::optional<bool> allow = EvaluateAgentPermissionDecision(contents, kinds);
  if (!allow.has_value()) {
    return nullptr;
  }
  if (*allow && delegate) {
    for (const auto& request : delegate->Requests()) {
      content::RenderFrameHost* rfh =
          content::RenderFrameHost::FromID(request->get_requesting_frame_id());
      if (rfh && CliFrameRefused(rfh)) {
        allow = false;
        break;
      }
    }
  }
  return std::make_unique<AgentPermissionPrompt>(delegate, *allow);
}

bool CanOpenSelectFileForContents(content::WebContents* contents) {
  return contents && ChromeSelectFilePolicy(contents).CanOpenSelectFileDialog();
}

ArmedFileChooserBinding CaptureFileChooserBinding(
    content::WebContents* contents,
    uint64_t nav_epoch) {
  ArmedFileChooserBinding binding;
  content::RenderFrameHost* main =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  if (!main) return binding;
  const url::Origin& main_origin = main->GetLastCommittedOrigin();
  binding.valid = true;
  binding.opaque = main_origin.opaque();
  if (!binding.opaque) binding.origin = main_origin.Serialize();
  binding.nav_epoch = nav_epoch;
  return binding;
}

bool FileChooserFrameAllowed(content::WebContents* contents,
                             content::RenderFrameHost* frame,
                             const ArmedFileChooserBinding& armed,
                             uint64_t nav_epoch) {
  if (!contents || !frame) return false;
  content::RenderFrameHost* main = contents->GetPrimaryMainFrame();
  if (!main) return false;
  const url::Origin& frame_origin = frame->GetLastCommittedOrigin();
  const url::Origin& main_origin = main->GetLastCommittedOrigin();
  if (!FileChooserOriginAllowed(frame == main, frame_origin.opaque(),
                                main_origin.opaque(),
                                frame_origin.IsSameOriginWith(main_origin))) {
    return false;
  }
  const std::string main_serialized =
      main_origin.opaque() ? std::string() : main_origin.Serialize();
  return armed.Matches(main_origin.opaque(), main_serialized, nav_epoch);
}

bool EnterpriseFileAttachedScanActive(content::WebContents* contents) {
#if BUILDFLAG(ENTERPRISE_CLOUD_CONTENT_ANALYSIS)
  if (!contents) return false;
  Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
  if (!profile) return false;
  enterprise_connectors::ContentAnalysisDelegate::Data data;
  return enterprise_connectors::ContentAnalysisDelegate::IsEnabled(
      profile, contents->GetLastCommittedURL(), &data,
      enterprise_connectors::AnalysisConnector::FILE_ATTACHED);
#else
  (void)contents;
  return false;
#endif
}

std::vector<std::string> ResolveChooserPathsOnPool(
    std::vector<std::string> paths) {
  std::vector<std::string> out;
  out.reserve(paths.size());
  for (const std::string& raw : paths) {
    std::string canonical;
    if (!ResolveValidatedInterceptorRegularFile(raw, &canonical, nullptr)) {
      return {};
    }
    out.push_back(std::move(canonical));
  }
  return out;
}

}

AC_ARGS_CALL(ac_cli_set_interceptors) {
  ardia::Reply out = call.TakeReply();
  std::string error;
  content::WebContents* contents =
      ardia::ValidTabForInterceptor(call.args(), &error);
  if (!contents) {
    return out.Error(error);
  }
  std::vector<std::string> files_to_check;
  std::string dir_to_check;
  uint64_t request_seq = 0;
  if (!ardia::PrepareTabInterceptorsPatch(contents, call.args(),
                                          &files_to_check, &dir_to_check,
                                          &request_seq, &error)) {
    return out.Error(error);
  }
  if (files_to_check.empty() && dir_to_check.empty()) {
    auto result =
        ardia::CommitTabInterceptors(contents, call.args(), request_seq);
    if (!result.has_value()) {
      return out.Error(result.error());
    }
    return out.Ok(std::move(*result));
  }
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&ardia::ValidateInterceptorPathsOnPool,
                     std::move(files_to_check), std::move(dir_to_check)),
      base::BindOnce(
          [](base::WeakPtr<content::WebContents> weak_contents,
             base::DictValue args, uint64_t request_seq, ardia::Reply reply,
             std::string disk_error) {
            if (!weak_contents || weak_contents->IsBeingDestroyed()) {
              return reply.Error("no such tab");
            }
            if (auto refused = ardia::CliTabRefusal(weak_contents.get())) {
              return reply.Error(*refused);
            }
            if (!ardia::IsCurrentTabInterceptorSeq(weak_contents.get(),
                                                   request_seq)) {
              return reply.Error("superseded by newer interceptor update");
            }
            if (!disk_error.empty()) {
              return reply.Error(disk_error);
            }
            auto result = ardia::CommitTabInterceptors(weak_contents.get(),
                                                       args, request_seq);
            if (!result.has_value()) {
              return reply.Error(result.error());
            }
            reply.Ok(std::move(*result));
          },
          contents->GetWeakPtr(), call.args().Clone(), request_seq,
          std::move(out)));
}

AC_ARGS_CALL(ac_cli_get_interceptors) {
  ardia::Reply out = call.TakeReply();
  std::string error;
  content::WebContents* contents =
      ardia::ValidTabForInterceptor(call.args(), &error);
  if (!contents) {
    return out.Error(error);
  }
  auto result = ardia::GetTabInterceptors(contents);
  if (!result.has_value()) {
    return out.Error(result.error());
  }
  out.Ok(std::move(*result));
}

AC_ARGS_CALL(ac_cli_answer_dialog) {
  ardia::Reply out = call.TakeReply();
  std::string error;
  content::WebContents* contents =
      ardia::ValidTabForInterceptor(call.args(), &error);
  if (!contents) {
    return out.Error(error);
  }
  std::optional<int> id = call.args().FindInt("id");
  if (!id || *id <= 0) {
    return out.Error("id must be a positive integer");
  }
  const bool accept = call.Bool("accept", false);
  const std::string prompt = call.String("promptText");
  auto result = ardia::AnswerTabDialog(contents, *id, accept, prompt);
  if (!result.has_value()) {
    return out.Error(result.error());
  }
  out.Ok(std::move(*result));
}
