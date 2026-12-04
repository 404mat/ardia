#ifndef ARDIA_WIN_API_H_
#define ARDIA_WIN_API_H_

#include <windows.h>

#include <optional>
#include <string_view>

#include "base/functional/callback.h"
#include "base/values.h"
#include "ardia/win/public/EngineApi.h"

namespace ardia_win {

using Reply = base::OnceCallback<void(base::DictValue)>;
using ValueReply = base::OnceCallback<void(base::Value)>;

const ArdiaEngineApi* EngineApi(uint32_t app_abi_version);
void BeginEngineApi();
void FinishEngineApiStart(bool started);
bool BeginEngineApiStop();
void FinishEngineApiStop();
bool EngineWindowAttached(HWND window);
uint64_t WindowAttachmentGeneration(HWND window);
bool EngineUsesV2();
bool EngineQuestionHandlerAvailable();
std::optional<base::DictValue> AskEngineQuestion(base::DictValue question);
int32_t EngineApiStatus();
void ForgetEngineWindow(HWND window);

void WatchEngineEvents();

void Emit(std::string_view topic, base::DictValue payload);

base::DictValue Error(std::string_view message);

}

#endif
