#include "ardia/win/api.h"

#include <windows.h>

#include <algorithm>
#include <limits>
#include <mutex>
#include <memory>
#include <set>
#include <thread>
#include <optional>
#include <string>
#include <utility>

#include "ardia/linux/ac_linux_app_core.h"
#include "ardia/linux/ac_linux_page_prompts_internal.h"
#include "ardia/win/ac_calls.h"
#include "ardia/win/capture.h"
#include "ardia/win/host.h"
#include "ardia/win/main.h"
#include "ardia/win/profiles.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/ardia/ac_sensitive_args.h"
#include "chrome/browser/profiles/profile.h"

extern "C" void ac_engine_set_event_sink(ac_engine_event_t sink, void* context);

namespace ardia_win {

namespace {

ArdiaEngineEventSink g_sink = nullptr;
void* g_sink_context = nullptr;
ardiacore::linux_app::AppLifecycle g_lifecycle;
std::mutex g_runner_mutex;
scoped_refptr<base::SingleThreadTaskRunner> g_runner;
std::set<HWND> g_windows;
bool g_v2 = false;

scoped_refptr<base::SingleThreadTaskRunner> UiRunner() {
  std::lock_guard<std::mutex> lock(g_runner_mutex);
  return g_runner;
}

int32_t ARDIA_CALL PostTask(uint64_t delay,
                           ArdiaEngineTask task,
                           void* context) {
  if (!task) {
    return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }
  return g_lifecycle.TryAdmitTask([=]() {
    auto runner = UiRunner();
    if (!runner) {
      return false;
    }
    return runner->PostDelayedTask(
        FROM_HERE, base::BindOnce(
            [](ArdiaEngineTask task, uintptr_t context) {
              if (g_lifecycle.CanDeliverCallback()) {
                task(reinterpret_cast<void*>(context));
              }
            }, task, reinterpret_cast<uintptr_t>(context)),
        base::Microseconds(static_cast<int64_t>(std::min(
            delay, static_cast<uint64_t>(std::numeric_limits<int64_t>::max() / 2)))));
  });
}

const ArdiaEngineDisplay* ARDIA_CALL Display() {
  static const ArdiaEngineDisplay display = {
      sizeof(ArdiaEngineDisplay), ARDIA_ENGINE_SURFACE_WIN32, nullptr, nullptr};
  return g_lifecycle.OnUiThread() ? &display : nullptr;
}

int32_t ARDIA_CALL AttachWindow(const ArdiaEngineWindowSurface* surface) {
  if (!g_lifecycle.OnUiThread()) {
    return ARDIA_ENGINE_ERROR_WRONG_THREAD;
  }
  if (!g_lifecycle.CanDeliverCallback()) {
    return ARDIA_ENGINE_ERROR_STOPPING;
  }
  if (!surface || surface->size < offsetof(ArdiaEngineWindowSurface, nativeDisplay) ||
      !surface->windowHandle) {
    return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }
  if (surface->kind != ARDIA_ENGINE_SURFACE_WIN32) {
    return ARDIA_ENGINE_ERROR_UNSUPPORTED;
  }
  HWND window = reinterpret_cast<HWND>(static_cast<uintptr_t>(surface->windowHandle));
  DWORD process = 0;
  const DWORD thread = ::GetWindowThreadProcessId(window, &process);
  if (!::IsWindow(window) || process != ::GetCurrentProcessId() ||
      thread != ::GetCurrentThreadId()) {
    return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }
  g_windows.insert(window);
  Host::Get()->AttachParent(window);
  return ARDIA_ENGINE_OK;
}

void ARDIA_CALL DetachWindow(uint64_t handle) {
  if (!g_lifecycle.OnUiThread()) {
    return;
  }
  HWND window = reinterpret_cast<HWND>(static_cast<uintptr_t>(handle));
  if (g_windows.erase(window)) {
    Host::Get()->DetachParent(window);
  }
}


std::string Json(const base::DictValue& dict) {
  return base::WriteJson(dict).value_or("{}");
}

void Deliver(ArdiaEngineReply reply, uintptr_t context, base::DictValue result) {
  if (reply && g_lifecycle.CanDeliverReply(true)) {
    reply(reinterpret_cast<void*>(context), Json(result).c_str());
  }
}

void SetEventSink(ArdiaEngineEventSink sink, void* context) {
  if (!g_lifecycle.OnUiThread()) {
    return;
  }
  g_sink = sink;
  g_sink_context = context;
}

void HostCall(const char* verb,
              const char* args_json,
              uint64_t window_handle,
              ArdiaEngineReply reply,
              void* context) {
  if (!g_lifecycle.OnUiThread()) {
    if (auto runner = UiRunner(); runner && g_lifecycle.CanDeliverCallback()) {
      runner->PostTask(
          FROM_HERE,
          base::BindOnce(
              [](std::string verb, std::string args, uint64_t window,
                 ArdiaEngineReply reply, uintptr_t context) {
                HostCall(verb.c_str(), args.c_str(), window, reply,
                         reinterpret_cast<void*>(context));
              }, std::string(verb ? verb : ""),
              std::string(args_json ? args_json : "{}"), window_handle, reply,
              reinterpret_cast<uintptr_t>(context)));
    }
    return;
  }
  ardiacore::linux_app::AppLifecycle::ScopedInlineCall inline_call(g_lifecycle);
  if (!g_lifecycle.CanDeliverReply(true)) {
    return;
  }
  Reply done = base::BindOnce(&Deliver, reply,
                              reinterpret_cast<uintptr_t>(context));
  std::optional<base::DictValue> args = base::JSONReader::ReadDict(
      args_json && *args_json ? args_json : "{}", base::JSON_PARSE_RFC);
  if (!args) {
    std::move(done).Run(Error("bad arguments"));
    return;
  }
  const std::string_view name = verb ? verb : "";
  HWND window = reinterpret_cast<HWND>(static_cast<uintptr_t>(window_handle));
  if (g_v2 && (name == "tab.create" || name == "tab.show" || name == "window.op") &&
      !EngineWindowAttached(window)) {
    std::move(done).Run(Error("the window is not attached"));
    return;
  }
  if (name == "engine.op" || name == "profile.op" || name == "window.op" || name == "tab.op") {
    Host::Get()->CallOp(std::string(name), std::move(*args), window,
        base::BindOnce([](ArdiaEngineReply reply, uintptr_t context, base::Value value) {
          if (reply && g_lifecycle.CanDeliverReply(true)) {
            std::string json = base::WriteJson(value).value_or("null");
            reply(reinterpret_cast<void*>(context), json.c_str());
          }
        }, reply, reinterpret_cast<uintptr_t>(context)));
    return;
  }
  Host::Get()->Call(verb ? verb : "", std::move(*args),
                    reinterpret_cast<HWND>(static_cast<uintptr_t>(window_handle)),
                    std::move(done));
}

void RunEngineCall(ac_engine_call_t call,
                   bool off_the_record,
                   ardia::Secret args,
                   ArdiaEngineReply reply,
                   uintptr_t context,
                   Profile* profile) {
  if (!g_lifecycle.CanDeliverCallback()) {
    return;
  }
  if (!profile) {
    Deliver(reply, context, Error("profile not loaded"));
    return;
  }
  std::string directory =
      base::WideToUTF8(profile->GetOriginalProfile()->GetPath().value());
  struct Pending {
    ArdiaEngineReply reply;
    uintptr_t context;
  };
  auto* pending = new Pending{reply, context};
  auto deliver = [](void* raw, const char* json) {
    std::unique_ptr<Pending> pending(static_cast<Pending*>(raw));
    if (pending->reply && g_lifecycle.CanDeliverReply(true)) {
      pending->reply(reinterpret_cast<void*>(pending->context), json);
    }
  };
  if (!off_the_record) {
    call(directory.c_str(), args.value().c_str(), deliver, pending);
    return;
  }
  std::optional<base::Value> parsed =
      base::JSONReader::Read(args.value(), base::JSON_PARSE_RFC);
  if (!parsed || !parsed->is_dict()) {
    if (parsed) {
      ardia::Cleanse(*parsed);
    }
    delete pending;
    Deliver(reply, context, Error("bad arguments"));
    return;
  }
  parsed->GetDict().Set("offTheRecord", true);
  std::string marked = Json(parsed->GetDict());
  ardia::Cleanse(*parsed);
  call(directory.c_str(), marked.c_str(), deliver, pending);
  ardia::Cleanse(marked);
}

void EngineCall(const char* name,
                const char* profile_name,
                const char* args_json,
                ArdiaEngineReply reply,
                void* context) {
  if (!g_lifecycle.OnUiThread()) {
    if (auto runner = UiRunner(); runner && g_lifecycle.CanDeliverCallback()) {
      runner->PostTask(
          FROM_HERE,
          base::BindOnce(
              [](std::string name, std::string profile, ardia::Secret args,
                 ArdiaEngineReply reply, uintptr_t context) {
                EngineCall(name.c_str(), profile.c_str(), args.value().c_str(),
                           reply, reinterpret_cast<void*>(context));
              }, std::string(name ? name : ""),
              std::string(profile_name ? profile_name : ""),
              ardia::Secret(std::string(args_json ? args_json : "{}")), reply,
              reinterpret_cast<uintptr_t>(context)));
    }
    return;
  }
  ardiacore::linux_app::AppLifecycle::ScopedInlineCall inline_call(g_lifecycle);
  if (!g_lifecycle.CanDeliverReply(true)) {
    return;
  }
  ac_engine_call_t call = FindEngineCall(name ? name : "");
  if (!call) {
    Deliver(reply, reinterpret_cast<uintptr_t>(context), Error("unknown call"));
    return;
  }
  std::string profile = profile_name ? profile_name : "";
  WithProfile(profile,
              base::BindOnce(
                  &RunEngineCall, call, ParseProfileName(profile).off_the_record,
                  ardia::Secret(
                      std::string(args_json && *args_json ? args_json : "{}")),
                  reply, reinterpret_cast<uintptr_t>(context)));
}

void OnEngineEvent(void* context, const char* topic, const char* json) {
  std::optional<base::DictValue> payload =
      base::JSONReader::ReadDict(json ? json : "{}", base::JSON_PARSE_RFC);
  if (!payload) {
    return;
  }
  if (const std::string* directory = payload->FindString("profile")) {
    payload->Set("profile", NameOfProfilePath(base::FilePath(
                                base::UTF8ToWide(*directory))));
  }
  base::DictValue event;
  event.Set("topic", topic ? topic : "");
  event.Set("payload", std::move(*payload));
  Emit("engine", std::move(event));
}

const ArdiaEngineApi kApiV1 = {
    1, ARDIA_ENGINE_API_V1_SIZE, &SetEventSink, &HostCall,
    &EngineCall, &TestGateDecision, nullptr, nullptr, nullptr, nullptr,
    nullptr, nullptr, nullptr, nullptr, nullptr};

const ArdiaEngineApi kApiV2 = {
    ARDIA_ENGINE_API_VERSION, sizeof(ArdiaEngineApi), &SetEventSink, &HostCall,
    &EngineCall, &TestGateDecision, &PostTask, nullptr, nullptr, &Display,
    &AttachWindow, &DetachWindow, nullptr, nullptr, CaptureApi()};

}

const ArdiaEngineApi* EngineApi(uint32_t app_abi_version) {
  g_v2 = app_abi_version >= 2;
  return ardiacore::linux_app::SelectEngineApiTable(
      app_abi_version, &kApiV1, &kApiV2).table;
}

void BeginEngineApi() {
  {
    std::lock_guard<std::mutex> lock(g_runner_mutex);
    g_runner = base::SingleThreadTaskRunner::GetCurrentDefault();
  }
  g_lifecycle.BeginStart(std::this_thread::get_id());
  if (g_v2) {
    StartCapture();
    ardiacore::linux_page_prompts::InstallAutofillPrompts();
  }
}

void FinishEngineApiStart(bool started) {
  g_lifecycle.FinishStart(started);
  if (!started) {
    FinishEngineApiStop();
  }
}

bool BeginEngineApiStop() {
  StopCapture();
  return g_lifecycle.BeginStop();
}

void FinishEngineApiStop() {
  StopCapture();
  g_lifecycle.FinishStop();
  g_sink = nullptr;
  g_sink_context = nullptr;
  while (!g_windows.empty()) {
    DetachWindow(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(*g_windows.begin())));
  }
  std::lock_guard<std::mutex> lock(g_runner_mutex);
  g_runner = nullptr;
}

int32_t EngineApiStatus() {
  if (!g_lifecycle.OnUiThread()) {
    return ARDIA_ENGINE_ERROR_WRONG_THREAD;
  }
  return g_lifecycle.CanDeliverCallback() ? ARDIA_ENGINE_OK : ARDIA_ENGINE_ERROR_STOPPING;
}

bool EngineUsesV2() {
  return g_v2;
}

bool EngineWindowAttached(HWND window) {
  return g_lifecycle.OnUiThread() && g_windows.contains(window);
}

void ForgetEngineWindow(HWND window) {
  g_windows.erase(window);
}

void WatchEngineEvents() {
  ac_engine_set_event_sink(&OnEngineEvent, nullptr);
}

void Emit(std::string_view topic, base::DictValue payload) {
  if (!g_sink || !g_lifecycle.OnUiThread() || !g_lifecycle.CanDeliverCallback()) {
    return;
  }
  std::string name(topic);
  g_sink(g_sink_context, name.c_str(), Json(payload).c_str());
}

base::DictValue Error(std::string_view message) {
  base::DictValue result;
  result.Set("error", message);
  return result;
}

}
