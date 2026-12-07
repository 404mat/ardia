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
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "components/permissions/permission_prompt.h"
#include "components/permissions/permission_request.h"
#include "components/permissions/permission_util.h"
#include "components/permissions/request_type.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"

namespace ardia {
namespace {

const char* PermissionKindName(permissions::RequestType type) {
  using permissions::RequestType;
  switch (type) {
    case RequestType::kNotifications:
      return "notifications";
    case RequestType::kMultipleDownloads:
      return "multipleDownloads";
    case RequestType::kIdleDetection:
      return "idleDetection";
    case RequestType::kWindowManagement:
      return "windowManagement";
    case RequestType::kSensors:
      return "sensors";
    case RequestType::kDiskQuota:
      return "diskQuota";
    case RequestType::kPointerLock:
      return "pointerLock";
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
      delegate_->Dismiss(options);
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
  if (delegate) {
    for (const auto& request : delegate->Requests()) {
      content::RenderFrameHost* rfh =
          content::RenderFrameHost::FromID(request->get_requesting_frame_id());
      if (rfh && CliFrameRefused(rfh)) {
        return std::make_unique<AgentPermissionPrompt>(delegate, false);
      }
    }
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
  return std::make_unique<AgentPermissionPrompt>(delegate, *allow);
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
  auto result = ardia::SetTabInterceptors(contents, call.args());
  if (!result.has_value()) {
    return out.Error(result.error());
  }
  out.Ok(std::move(*result));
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
