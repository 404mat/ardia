#include <cassert>
#include <cstddef>
#include <functional>
#include <optional>
#include <string>

constexpr size_t kLinuxNowPlayingBytesMax = 1280 * 1024;
constexpr size_t kLinuxPageMessageBytesMax = 64 * 1024;
constexpr size_t kLinuxPageMessageKindMax = 32;
namespace blink {
enum class PermissionType { NOTIFICATIONS };
namespace mojom { enum class PermissionStatus { GRANTED, DENIED }; }
}
namespace network::mojom { enum class PermissionsPolicyFeature { kDisplayCapture }; }
namespace content {
struct RenderFrameHost;
struct PermissionDescriptorUtil { static int CreatePermissionDescriptorForPermissionType(blink::PermissionType) { return 0; } };
struct PermissionController {
  bool allowed = false;
  blink::mojom::PermissionStatus GetPermissionStatusForCurrentDocument(int, RenderFrameHost*) {
    return allowed ? blink::mojom::PermissionStatus::GRANTED : blink::mojom::PermissionStatus::DENIED;
  }
};
struct BrowserContext {
  PermissionController permissions;
  PermissionController* GetPermissionController() { return &permissions; }
};
struct Page { bool primary = true; bool IsPrimary() const { return primary; } };
struct RenderFrameHost {
  bool active = true;
  bool live = true;
  bool main = true;
  bool scriptable = true;
  bool activation = true;
  bool display_capture = true;
  Page page;
  BrowserContext context;
  bool IsActive() const { return active; }
  bool IsRenderFrameLive() const { return live; }
  Page& GetPage() { return page; }
  bool IsInPrimaryMainFrame() const { return main; }
  BrowserContext* GetBrowserContext() { return &context; }
  bool IsFeatureEnabled(network::mojom::PermissionsPolicyFeature) const { return display_capture; }
  bool HasTransientUserActivation() const { return activation; }
};
}
namespace base {
constexpr int JSON_PARSE_RFC = 0;
struct JSONReader {
  static std::optional<int> Read(const std::string& json, int, int depth) {
    assert(depth == 32);
    return json == "malformed" ? std::nullopt : std::optional(1);
  }
};
}
bool Scriptable(content::RenderFrameHost* frame) { return frame->scriptable; }
double Now() { return 0; }
struct Bucket { bool allow = true; bool Admit(double, size_t) { return allow; } };
struct LinuxPageDocumentBudget {
  Bucket now_playing;
  Bucket budget;
  static LinuxPageDocumentBudget* GetOrCreateForCurrentDocument(content::RenderFrameHost*) {
    static LinuxPageDocumentBudget value;
    return &value;
  }
};
struct Hook {
  std::function<bool(content::RenderFrameHost&, const std::string&, const std::string&)> fn;
  bool Run(content::RenderFrameHost& frame, const std::string& kind, const std::string& json) {
    return fn(frame, kind, json);
  }
};
struct Hooks { Hook raw; };
struct Channel {
  std::optional<Hooks> hooks_;
  ARDIA_PAGE_POST
};
int main() {
  Channel channel;
  content::RenderFrameHost frame;
  int delivered = 0;
  channel.hooks_ = Hooks{Hook{[&](content::RenderFrameHost& actual, const auto&, const auto&) {
    assert(&actual == &frame);
    ++delivered;
    return true;
  }}};
  assert(channel.PostRaw(frame, "hello", "{}") && delivered == 1);
  for (bool* flag : {&frame.active, &frame.live, &frame.scriptable, &frame.page.primary}) {
    *flag = false;
    assert(!channel.PostRaw(frame, "hello", "{}"));
    *flag = true;
  }
  assert(!channel.PostRaw(frame, "notification", "{}"));
  frame.context.permissions.allowed = true;
  assert(channel.PostRaw(frame, "notification", "{}"));
  frame.main = false;
  assert(!channel.PostRaw(frame, "notification", "{}"));
  assert(channel.PostRaw(frame, "fieldFocus", "{}"));
  frame.main = true;
  frame.activation = false;
  assert(!channel.PostRaw(frame, "displayMedia", "{}"));
  frame.activation = true;
  frame.display_capture = false;
  assert(!channel.PostRaw(frame, "displayMedia", "{}"));
  frame.display_capture = true;
  assert(channel.PostRaw(frame, "displayMedia", "{}"));
  assert(!channel.PostRaw(frame, "hello", "malformed"));
  assert(!channel.PostRaw(frame, "", "{}"));
  assert(!channel.PostRaw(frame, std::string(33, 'k'), "{}"));
  assert(!channel.PostRaw(frame, std::string("a\0b", 3), "{}"));
  assert(!channel.PostRaw(frame, "hello", std::string(kLinuxPageMessageBytesMax + 1, ' ')));
  assert(channel.PostRaw(frame, "nowPlaying", std::string(kLinuxNowPlayingBytesMax, ' ')));
  assert(!channel.PostRaw(frame, "nowPlaying", std::string(kLinuxNowPlayingBytesMax + 1, ' ')));
  auto* budget = LinuxPageDocumentBudget::GetOrCreateForCurrentDocument(&frame);
  budget->budget.allow = false;
  assert(!channel.PostRaw(frame, "hello", "{}"));
  budget->now_playing.allow = false;
  assert(!channel.PostRaw(frame, "nowPlaying", "{}"));
}
