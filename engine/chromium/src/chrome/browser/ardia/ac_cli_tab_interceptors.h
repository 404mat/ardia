// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_H_

#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "base/types/expected.h"
#include "base/values.h"
#include "components/permissions/permission_prompt.h"

namespace content {
class WebContents;
}

namespace ardia {

void InstallCliTabInterceptors();

void EnsureOwnedTabInterceptors(content::WebContents* contents);

std::optional<bool> EvaluateAgentPermissionDecision(
    content::WebContents* contents,
    const std::vector<std::string_view>& kinds);

std::unique_ptr<permissions::PermissionPrompt> MaybeCreateAgentPermissionPrompt(
    content::WebContents* contents,
    permissions::PermissionPrompt::Delegate* delegate);

base::expected<base::DictValue, std::string> SetTabInterceptors(
    content::WebContents* contents,
    const base::DictValue& args);

base::expected<base::DictValue, std::string> GetTabInterceptors(
    content::WebContents* contents);

base::expected<base::DictValue, std::string> AnswerTabDialog(
    content::WebContents* contents,
    int64_t id,
    bool accept,
    const std::string& prompt_text);

}

#endif
