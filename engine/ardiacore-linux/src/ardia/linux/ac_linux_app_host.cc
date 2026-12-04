#include "ardia/linux/ac_linux_app_host.h"

#include <dlfcn.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <limits>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

#include "ardia/core/ac_hooks.h"
#include "ardia/desktop/ac_desktop_page_capture.h"
#include "ardia/desktop/ac_desktop_page_script.h"
#include "ardia/desktop/ac_desktop_input_hooks.h"
#include "ardia/core/ac_host_visibility.h"
#include "ardia/core/ac_launch_switches.h"
#include "ardia/linux/ac_linux_app_core.h"
#include "ardia/linux/ac_linux_app_call.h"
#include "ardia/linux/ac_linux_app_launch_policy.h"
#include "ardia/linux/ac_linux_fd_watch.h"
#include "ardia/linux/ac_linux_favicons.h"
#include "ardia/linux/ac_linux_extension_service.h"
#include "ardia/linux/ac_linux_extension_views.h"
#include "ardia/linux/ac_linux_hosted_frame_view.h"
#include "ardia/linux/ac_linux_launch_config.h"
#include "ardia/linux/ac_linux_launch_urls.h"
#include "ardia/linux/ac_linux_page_prompts.h"
#include "ardia/linux/ac_linux_page_media.h"
#include "ardia/linux/ac_linux_pip_player.h"
#include "ardia/linux/ac_linux_auto_pip_service.h"
#include "ardia/linux/ac_linux_page_channel.h"
#include "ardia/linux/ac_linux_tab_sleep.h"
#include "ardia/linux/ac_linux_x11_host.h"
#include "ardia/linux/ac_linux_wayland_host.h"
#include "ui/platform_window/extensions/wayland_extension.h"
#include "ardia/linux/public/ardia_engine_api.h"
#include "base/auto_reset.h"
#include "base/base64.h"
#include "base/callback_list.h"
#include "base/command_line.h"
#include "base/containers/span.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/location.h"
#include "base/logging.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/process/kill.h"
#include "base/scoped_observation.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/stringprintf.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_sensitive_args.h"
#include "chrome/browser/ardia/ac_tab_restore_internal.h"
#include "chrome/browser/ardia/public/ac_engine.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/devtools/chrome_devtools_manager_delegate.h"
#include "chrome/browser/devtools/devtools_toggle_action.h"
#include "chrome/browser/devtools/devtools_contents_resizing_strategy.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#include "chrome/browser/lifetime/application_lifetime_desktop.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "chrome/browser/picture_in_picture/auto_picture_in_picture_tab_helper.h"
#include "chrome/browser/profiles/delete_profile_helper.h"
#include "chrome/browser/profiles/profile_metrics.h"
#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"
#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"
#include "chrome/browser/profiles/profile_destroyer.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/profiles/profile_manager_observer.h"
#include "chrome/browser/profiles/nuke_profile_directory_utils.h"
#include "chrome/browser/resource_coordinator/lifecycle_unit_state.mojom.h"
#include "chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_tabrestore.h"
#include "chrome/browser/ui/browser_window/public/browser_collection_observer.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/exclusive_access/exclusive_access_manager.h"
#include "chrome/browser/ui/navigator/browser_navigator.h"
#include "chrome/browser/ui/navigator/browser_navigator_params.h"
#include "chrome/browser/ui/recently_audible_helper.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model_delegate.h"
#include "chrome/browser/ui/tabs/tab_strip_model_observer.h"
#include "chrome/browser/ui/unload_controller.h"
#include "components/blocked_content/popup_blocker_tab_helper.h"
#include "components/blocked_content/url_list_manager.h"
#include "components/favicon/content/content_favicon_driver.h"
#include "extensions/common/extension.h"
#include "extensions/browser/extension_util.h"
#include "components/favicon/core/favicon_driver_observer.h"
#include "components/find_in_page/find_notification_details.h"
#include "components/find_in_page/find_result_observer.h"
#include "components/find_in_page/find_tab_helper.h"
#include "components/find_in_page/find_types.h"
#include "components/input/native_web_keyboard_event.h"
#include "components/keep_alive_registry/keep_alive_types.h"
#include "components/keep_alive_registry/scoped_keep_alive.h"
#include "components/prefs/pref_service.h"
#include "components/performance_manager/public/decorators/page_live_state_decorator.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/sessions/core/serialized_user_agent_override.h"
#include "components/tabs/public/tab_interface.h"
#include "components/version_info/version_info.h"
#include "components/zoom/page_zoom.h"
#include "components/zoom/zoom_controller.h"
#include "components/zoom/zoom_observer.h"
#include "content/public/browser/browser_thread.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/page.h"
#include "content/public/browser/weak_document_ptr.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/ssl_status.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "content/public/common/page_zoom.h"
#include "net/base/net_errors.h"
#include "net/cert/cert_status_flags.h"
#include "net/cert/x509_certificate.h"
#include "net/http/http_response_headers.h"
#include "net/ssl/ssl_connection_status_flags.h"
#include "third_party/blink/public/common/input/web_input_event.h"
#include "third_party/blink/public/common/input/web_keyboard_event.h"
#include "third_party/blink/public/common/input/web_mouse_wheel_event.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "third_party/skia/include/core/SkColor.h"
#include "ui/ozone/public/ozone_platform.h"
#include "ui/base/base_window.h"
#include "ui/base/ime/text_input_client.h"
#include "ui/base/clipboard/clipboard.h"
#include "ui/base/clipboard/scoped_clipboard_writer.h"
#include "ui/base/mojom/window_show_state.mojom.h"
#include "ui/base/page_transition_types.h"
#include "ui/base/window_open_disposition.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/events/event.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_observer.h"
#include "ui/views/view.h"
#include "url/gurl.h"
#include "url/origin.h"

class BrowserFrameView;
class BrowserView;
class BrowserWidget;

extern bool g_ardia_linux_hosts_normal_windows;
extern std::unique_ptr<BrowserFrameView> (*g_ardia_linux_frame_view)(
    BrowserWidget* widget,
    BrowserView* browser_view);
extern void (*g_ardia_linux_before_shutdown)();
extern bool (*g_ardia_linux_defer_quit)();
extern void (*g_ardia_linux_page_host_binder)(content::RenderFrameHost&, blink::AssociatedInterfaceRegistry&);

namespace ardiacore {

namespace {

using linux_app::AppLifecycle;
using linux_app::AppPhase;
using linux_app::AttachedWindows;
using linux_app::CheckedInt;
using linux_app::CreateLinuxHostedFrameView;
using linux_app::DeviceScaleForBrowser;
using linux_app::FocusedX11Window;
using linux_app::FocusX11PageWindow;
using linux_app::FormatDecimalUint64;
using linux_app::FrameRect;
using linux_app::HideX11PageWindow;
using linux_app::IsRunningOnX11;
using linux_app::LinuxDisplayInfo;
using linux_app::LinuxFdWatchRegistry;
using linux_app::ParkX11PageWindow;
using linux_app::PrepareX11PageWindow;
using linux_app::ParseDecimalUint64;
using linux_app::QuestionExchange;
using linux_app::ReparentX11WindowToRoot;
using linux_app::ScaleFrameRect;
using linux_app::SelectEngineApiTable;
using linux_app::ShowX11PageInParent;
using linux_app::TableSelection;
using linux_app::ValidateWindowSurface;
using linux_app::WindowGeometry;
using linux_app::X11WindowExists;
using linux_app::X11WindowGeometry;
using linux_app::X11WindowIsChildOf;
using linux_app::X11WindowIsDescendantOf;
using linux_app::X11WindowOf;

constexpr char kOfferedPrefix[] = "ardiacore:";
constexpr base::TimeDelta kOfferDeadline = base::Seconds(30);
constexpr base::TimeDelta kTerminateCheckInterval = base::Seconds(30);
constexpr net::CertStatus kCertErrorMask =
    net::CERT_STATUS_ALL_ERRORS &
    ~(net::CERT_STATUS_NO_REVOCATION_MECHANISM |
      net::CERT_STATUS_UNABLE_TO_CHECK_REVOCATION);

std::string SerializeJson(const base::ValueView value) {
  return base::WriteJson(value).value_or("{}");
}

base::DictValue OkDict() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

base::DictValue ErrorDict(std::string_view message) {
  base::DictValue result;
  result.Set("error", message);
  return result;
}

std::string StringArg(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

using PageWheel = blink::WebMouseWheelEvent;

std::optional<PageWheel::Phase> ParseWheelPhase(std::string_view phase) {
  if (phase == "none") return PageWheel::kPhaseNone;
  if (phase == "mayBegin") return PageWheel::kPhaseMayBegin;
  if (phase == "began") return PageWheel::kPhaseBegan;
  if (phase == "changed") return PageWheel::kPhaseChanged;
  if (phase == "stationary") return PageWheel::kPhaseStationary;
  if (phase == "ended") return PageWheel::kPhaseEnded;
  if (phase == "cancelled") return PageWheel::kPhaseCancelled;
  return std::nullopt;
}

std::string WheelPhaseName(PageWheel::Phase phase) {
  switch (phase) {
    case PageWheel::kPhaseMayBegin: return "mayBegin";
    case PageWheel::kPhaseBegan: return "began";
    case PageWheel::kPhaseChanged: return "changed";
    case PageWheel::kPhaseStationary: return "stationary";
    case PageWheel::kPhaseEnded: return "ended";
    case PageWheel::kPhaseCancelled: return "cancelled";
    default: return "none";
  }
}

std::optional<PageWheel> ParsePageWheel(const base::DictValue& data) {
  auto x = data.FindDouble("x");
  auto y = data.FindDouble("y");
  auto dx = data.FindDouble("dx");
  auto dy = data.FindDouble("dy");
  auto time = data.FindDouble("time");
  auto precise = data.FindBool("precise");
  auto phase = ParseWheelPhase(StringArg(data, "phase"));
  auto momentum = ParseWheelPhase(StringArg(data, "momentum"));
  if (!x || !y || !dx || !dy || !time || !precise || !phase || !momentum ||
      !std::isfinite(*x) || !std::isfinite(*y) || !std::isfinite(*dx) ||
      !std::isfinite(*dy) || !std::isfinite(*time) || *x < 0 || *y < 0 ||
      *x > 100000 || *y > 100000 || std::abs(*dx) > 100000 ||
      std::abs(*dy) > 100000 || *time < 0 || *time > 1e12) return std::nullopt;
  PageWheel wheel(blink::WebInputEvent::Type::kMouseWheel,
                  blink::WebInputEvent::kNoModifiers,
                  base::TimeTicks() + base::Seconds(*time));
  wheel.SetPositionInWidget(*x, *y);
  wheel.phase = *phase;
  wheel.momentum_phase = *momentum;
  wheel.delta_units = *precise ? ui::ScrollGranularity::kScrollByPrecisePixel
                              : ui::ScrollGranularity::kScrollByPixel;
  const float unit = *precise ? 1.0f : ui::MouseWheelEvent::kWheelDelta;
  wheel.delta_x = *dx * unit;
  wheel.delta_y = *dy * unit;
  wheel.wheel_ticks_x = wheel.delta_x / ui::MouseWheelEvent::kWheelDelta;
  wheel.wheel_ticks_y = wheel.delta_y / ui::MouseWheelEvent::kWheelDelta;
  wheel.event_action = PageWheel::GetPlatformSpecificDefaultEventAction(wheel);
  return wheel;
}

base::DictValue PageWheelData(const PageWheel& wheel) {
  const bool precise = wheel.delta_units == ui::ScrollGranularity::kScrollByPrecisePixel;
  base::DictValue data;
  data.Set("x", wheel.PositionInWidget().x());
  data.Set("y", wheel.PositionInWidget().y());
  data.Set("dx", precise ? wheel.delta_x : wheel.wheel_ticks_x);
  data.Set("dy", precise ? wheel.delta_y : wheel.wheel_ticks_y);
  data.Set("precise", precise);
  data.Set("phase", WheelPhaseName(wheel.phase));
  data.Set("momentum", WheelPhaseName(wheel.momentum_phase));
  data.Set("time", wheel.TimeStamp().since_origin().InSecondsF());
  return data;
}

std::optional<int> OptionalIntArg(const base::DictValue& args,
                                  std::string_view key) {
  if (std::optional<int> value = args.FindInt(key)) {
    return *value;
  }
  if (std::optional<double> value = args.FindDouble(key)) {
    return CheckedInt(*value);
  }
  return std::nullopt;
}

struct CaptureBlockQuery {
  uint64_t frame;
  float x;
  float y;
  float backing;
  int timeout;
};

std::optional<CaptureBlockQuery> ParseCaptureBlockQuery(const base::DictValue& args) {
  const auto frame = ParseDecimalUint64(StringArg(args, "frame"));
  const auto x = args.FindDouble("x");
  const auto y = args.FindDouble("y");
  const auto backing = args.FindDouble("backing");
  const auto timeout = OptionalIntArg(args, "timeoutMs");
  if (!frame || *frame == 0 || !x || !y || !backing || !timeout ||
      !std::isfinite(*x) || !std::isfinite(*y) || !std::isfinite(*backing) ||
      *x < 0 || *y < 0 || *x > 100000 || *y > 100000 ||
      *backing <= 0 || *backing > 16 || *timeout < 1 || *timeout > 1000) return std::nullopt;
  return CaptureBlockQuery{*frame, static_cast<float>(*x), static_cast<float>(*y),
                           static_cast<float>(*backing), *timeout};
}

std::string KeyboardText(
    const std::array<char16_t, blink::WebKeyboardEvent::kTextLengthCap>& text) {
  size_t length = 0;
  while (length < text.size() && text[length] != 0) {
    ++length;
  }
  return base::UTF16ToUTF8(std::u16string_view(text.data(), length));
}

uint32_t KeyModifiersOf(int blink_modifiers) {
  uint32_t result = 0;
  if (blink_modifiers & blink::WebInputEvent::kCapsLockOn) {
    result |= 1u << 16;
  }
  if (blink_modifiers & blink::WebInputEvent::kShiftKey) {
    result |= 1u << 17;
  }
  if (blink_modifiers & blink::WebInputEvent::kControlKey) {
    result |= 1u << 18;
  }
  if (blink_modifiers & blink::WebInputEvent::kAltKey) {
    result |= 1u << 19;
  }
  if (blink_modifiers & blink::WebInputEvent::kMetaKey) {
    result |= 1u << 20;
  }
  if (blink_modifiers & blink::WebInputEvent::kIsKeyPad) {
    result |= 1u << 21;
  }
  return result;
}

std::string HexFingerprint(base::span<const uint8_t> bytes) {
  std::string text;
  for (uint8_t byte : bytes) {
    if (!text.empty()) {
      text.push_back(':');
    }
    text += base::StringPrintf("%02X", byte);
  }
  return text;
}

std::string OriginOf(const GURL& url) {
  if (!url.SchemeIsHTTPOrHTTPS() || url.host().empty()) {
    return std::string();
  }
  std::string origin = std::string(url.scheme()) + "://" + std::string(url.host());
  if (url.has_port()) {
    origin += ":" + std::string(url.port());
  }
  return origin;
}

const char* TlsVersionName(int connection_status) {
  switch (net::SSLConnectionStatusToVersion(connection_status)) {
    case net::SSL_CONNECTION_VERSION_TLS1:
      return "TLS 1.0";
    case net::SSL_CONNECTION_VERSION_TLS1_1:
      return "TLS 1.1";
    case net::SSL_CONNECTION_VERSION_TLS1_2:
      return "TLS 1.2";
    case net::SSL_CONNECTION_VERSION_TLS1_3:
      return "TLS 1.3";
    case net::SSL_CONNECTION_VERSION_QUIC:
      return "QUIC";
    default:
      return nullptr;
  }
}

base::DictValue CertPrincipalDict(const net::CertPrincipal& principal) {
  base::ListValue organizations;
  for (const std::string& org : principal.organization_names) {
    organizations.Append(org);
  }
  base::DictValue result;
  result.Set("commonName", principal.common_name);
  result.Set("displayName", principal.GetDisplayName());
  result.Set("organizations", std::move(organizations));
  result.Set("country", principal.country_name);
  return result;
}

base::ListValue CertErrorList(net::CertStatus status) {
  static constexpr std::pair<net::CertStatus, const char*> kErrors[] = {
      {net::CERT_STATUS_COMMON_NAME_INVALID, "nameMismatch"},
      {net::CERT_STATUS_DATE_INVALID, "dateInvalid"},
      {net::CERT_STATUS_AUTHORITY_INVALID, "authorityInvalid"},
      {net::CERT_STATUS_REVOKED, "revoked"},
      {net::CERT_STATUS_INVALID, "invalid"},
      {net::CERT_STATUS_WEAK_SIGNATURE_ALGORITHM, "weakSignature"},
      {net::CERT_STATUS_NON_UNIQUE_NAME, "nonUniqueName"},
      {net::CERT_STATUS_WEAK_KEY, "weakKey"},
      {net::CERT_STATUS_PINNED_KEY_MISSING, "pinnedKeyMissing"},
      {net::CERT_STATUS_NAME_CONSTRAINT_VIOLATION, "nameConstraint"},
      {net::CERT_STATUS_VALIDITY_TOO_LONG, "validityTooLong"},
      {net::CERT_STATUS_CERTIFICATE_TRANSPARENCY_REQUIRED,
       "certificateTransparency"},
  };
  base::ListValue names;
  for (const auto& [bit, name] : kErrors) {
    if (status & bit) {
      names.Append(name);
    }
  }
  return names;
}

base::DictValue SecurityInfoFor(content::WebContents* contents) {
  base::DictValue info;
  if (!contents) {
    info.Set("level", "none");
    return info;
  }
  content::NavigationEntry* entry = contents->GetController().GetVisibleEntry();
  const GURL url = entry ? entry->GetURL() : contents->GetVisibleURL();
  const std::string origin = OriginOf(url);
  info.Set("url", url.spec());
  info.Set("origin", origin.empty() ? base::Value() : base::Value(origin));
  if (url.SchemeIs("http") || url.SchemeIs("ws")) {
    info.Set("level", "insecure");
    return info;
  }
  if (!url.SchemeIs("https") && !url.SchemeIs("wss")) {
    info.Set("level", !url.is_empty() && url != GURL("about:blank") ? "local" : "none");
    return info;
  }
  if (!entry) {
    info.Set("level", "none");
    return info;
  }
  const content::SSLStatus& ssl = entry->GetSSL();
  const net::CertStatus errors = ssl.cert_status & kCertErrorMask;
  const int content_status = ssl.content_status;
  const char* level = "secure";
  if (errors || !ssl.certificate) {
    level = "certificateError";
  } else if (content_status &
             (content::SSLStatus::RAN_INSECURE_CONTENT |
              content::SSLStatus::DISPLAYED_INSECURE_CONTENT |
              content::SSLStatus::RAN_CONTENT_WITH_CERT_ERRORS |
              content::SSLStatus::DISPLAYED_CONTENT_WITH_CERT_ERRORS)) {
    level = "mixed";
  }
  info.Set("level", level);
  info.Set("certificateErrors", CertErrorList(errors));
  if (content_status & (content::SSLStatus::RAN_INSECURE_CONTENT |
                        content::SSLStatus::RAN_CONTENT_WITH_CERT_ERRORS)) {
    info.Set("mixedContent", "ran");
  } else if (content_status &
             (content::SSLStatus::DISPLAYED_INSECURE_CONTENT |
              content::SSLStatus::DISPLAYED_CONTENT_WITH_CERT_ERRORS)) {
    info.Set("mixedContent", "displayed");
  } else {
    info.Set("mixedContent", base::Value());
  }
  info.Set("isEV", (ssl.cert_status & net::CERT_STATUS_IS_EV) != 0);
  if (const char* tls = TlsVersionName(ssl.connection_status)) {
    info.Set("protocol", tls);
  }
  if (const net::X509Certificate* cert = ssl.certificate.get()) {
    const net::SHA256HashValue sha256 =
        net::X509Certificate::CalculateFingerprint256(cert->cert_buffer());
    base::DictValue cert_info;
    cert_info.Set("subject", CertPrincipalDict(cert->subject()));
    cert_info.Set("issuer", CertPrincipalDict(cert->issuer()));
    cert_info.Set("validFrom", cert->valid_start().InMillisecondsFSinceUnixEpoch());
    cert_info.Set("validUntil", cert->valid_expiry().InMillisecondsFSinceUnixEpoch());
    cert_info.Set("chainLength",
                  static_cast<int>(cert->intermediate_buffers().size() + 1));
    cert_info.Set("serialNumber", HexFingerprint(cert->serial_number()));
    cert_info.Set("sha256", HexFingerprint(sha256));
    info.Set("certificate", std::move(cert_info));
  }
  return info;
}

base::DictValue MediaStateFor(content::WebContents* contents) {
  base::DictValue data;
  if (!contents) {
    data.Set("playing", false);
    data.Set("audible", false);
    data.Set("muted", false);
    return data;
  }
  bool playing = contents->IsCurrentlyAudible();
  if (auto* helper = RecentlyAudibleHelper::FromWebContents(contents)) {
    playing = helper->WasRecentlyAudible();
  }
  data.Set("playing", playing);
  data.Set("audible", contents->IsCurrentlyAudible());
  data.Set("muted", contents->IsAudioMuted());
  return data;
}

struct ParsedDesktopProfile {
  std::string directory;
  bool off_the_record = false;
};

bool SafeProfileDirectoryComponent(std::string_view name) {
  return !name.empty() && name != "." && name != ".." &&
         name.find('/') == std::string_view::npos &&
         name.find('\\') == std::string_view::npos &&
         name.find('\0') == std::string_view::npos;
}

std::optional<ParsedDesktopProfile> ParseDesktopProfile(std::string_view name) {
  ParsedDesktopProfile parsed;
  std::string_view original = name;
  if (const size_t at = name.find('@'); at != std::string_view::npos) {
    parsed.off_the_record = true;
    original = name.substr(at + 1);
  }
  if (original.empty() || original == "Default") {
    parsed.directory = "Default";
    return parsed;
  }
  if (original.starts_with("Profile ")) {
    if (!SafeProfileDirectoryComponent(original)) {
      return std::nullopt;
    }
    parsed.directory = std::string(original);
    return parsed;
  }
  if (!SafeProfileDirectoryComponent(original)) {
    return std::nullopt;
  }
  parsed.directory = "Profile " + std::string(original);
  return parsed;
}

std::string DesktopNameOfProfilePath(const base::FilePath& path) {
  const std::string base_name = path.BaseName().value();
  if (base_name.empty() || base_name == "Default") {
    return std::string();
  }
  constexpr std::string_view kProfilePrefix = "Profile ";
  if (base_name.starts_with(kProfilePrefix)) {
    return base_name.substr(kProfilePrefix.size());
  }
  return base_name;
}

std::string DesktopNameOfProfile(Profile* profile) {
  if (!profile) {
    return std::string();
  }
  const std::string original =
      DesktopNameOfProfilePath(profile->GetOriginalProfile()->GetPath());
  return profile->IsOffTheRecord() ? "@" + original : original;
}

base::FilePath DesktopProfilePath(ProfileManager* manager,
                                  const ParsedDesktopProfile& parsed) {
  return parsed.directory == "Default"
             ? manager->user_data_dir().Append(
                   ProfileManager::GetInitialProfileDir())
             : manager->user_data_dir().AppendASCII(parsed.directory);
}

std::set<base::FilePath>& DeletingDesktopProfiles() {
  static base::NoDestructor<std::set<base::FilePath>> paths;
  return *paths;
}

bool DesktopProfileDeleting(Profile* profile) {
  return profile && DeletingDesktopProfiles().contains(profile->GetOriginalProfile()->GetPath());
}

Profile* LoadedDesktopProfile(std::string_view name) {
  ProfileManager* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  const auto parsed = ParseDesktopProfile(name);
  if (!manager || !parsed) {
    return nullptr;
  }
  const base::FilePath path = DesktopProfilePath(manager, *parsed);
  if (DeletingDesktopProfiles().contains(path)) return nullptr;
  Profile* profile = manager->GetProfileByPath(path);
  if (profile && parsed->off_the_record) {
    profile = profile->GetPrimaryOTRProfile(false);
  }
  return profile && !profile->ShutdownStarted() ? profile : nullptr;
}

void ResolveDesktopProfile(std::string_view name,
                           bool create_otr_if_needed,
                           base::OnceCallback<void(Profile*)> done) {
  ProfileManager* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (!manager) {
    std::move(done).Run(nullptr);
    return;
  }
  const std::optional<ParsedDesktopProfile> parsed = ParseDesktopProfile(name);
  if (!parsed) {
    std::move(done).Run(nullptr);
    return;
  }
  const base::FilePath path = DesktopProfilePath(manager, *parsed);
  if (DeletingDesktopProfiles().contains(path)) {
    std::move(done).Run(nullptr);
    return;
  }
  if (parsed->off_the_record && !create_otr_if_needed) {
    Profile* loaded = manager->GetProfileByPath(path);
    std::move(done).Run(loaded ? loaded->GetPrimaryOTRProfile(false) : nullptr);
    return;
  }
  auto finish = base::BindOnce(
      [](bool off_the_record, bool create_otr,
         base::OnceCallback<void(Profile*)> callback, Profile* profile) {
        if (DesktopProfileDeleting(profile)) profile = nullptr;
        if (profile && off_the_record) {
          profile = profile->GetPrimaryOTRProfile(create_otr);
        }
        std::move(callback).Run(profile);
      },
      parsed->off_the_record, create_otr_if_needed, std::move(done));
  if (Profile* loaded = manager->GetProfileByPath(path)) {
    std::move(finish).Run(loaded);
    return;
  }
  manager->CreateProfileAsync(path, std::move(finish));
}

class LinuxAppHost;
LinuxAppHost& TheHost();

AppLifecycle& TheLifecycle() {
  static AppLifecycle lifecycle;
  return lifecycle;
}

struct TaskRunnerHolder {
  std::mutex mutex;
  scoped_refptr<base::SingleThreadTaskRunner> ui_runner;
};

TaskRunnerHolder& UiTaskRunnerHolder() {
  static base::NoDestructor<TaskRunnerHolder> holder;
  return *holder;
}

class AppReply {
 public:
  AppReply(ArdiaEngineReply callback,
           void* context,
           std::shared_ptr<bool> inline_flag)
      : callback_(callback),
        context_(context),
        inline_flag_(std::move(inline_flag)) {}

  AppReply(AppReply&& other) noexcept
      : callback_(std::exchange(other.callback_, nullptr)),
        context_(std::exchange(other.context_, nullptr)),
        inline_flag_(std::move(other.inline_flag_)) {}

  AppReply& operator=(AppReply&& other) noexcept {
    if (this != &other) {
      DeliverErrorIfPending();
      callback_ = std::exchange(other.callback_, nullptr);
      context_ = std::exchange(other.context_, nullptr);
      inline_flag_ = std::move(other.inline_flag_);
    }
    return *this;
  }

  ~AppReply() { DeliverErrorIfPending(); }

  void SendJson(std::string json) {
    if (!callback_) {
      return;
    }
    ArdiaEngineReply callback = std::exchange(callback_, nullptr);
    void* context = std::exchange(context_, nullptr);
    if (!TheLifecycle().OnUiThread()) {
      inline_flag_.reset();
      scoped_refptr<base::SingleThreadTaskRunner> runner;
      {
        std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
        runner = UiTaskRunnerHolder().ui_runner;
      }
      if (runner) {
        runner->PostTask(
            FROM_HERE,
            base::BindOnce(
                [](ArdiaEngineReply cb, uintptr_t ctx, std::string payload) {
                  if (TheLifecycle().CanDeliverReply(false)) {
                    CallIntoApp(cb, reinterpret_cast<void*>(ctx), payload.c_str());
                  }
                },
                callback, reinterpret_cast<uintptr_t>(context),
                std::move(json)));
      }
      return;
    }
    const bool is_inline = inline_flag_ && *inline_flag_;
    inline_flag_.reset();
    if (!TheLifecycle().CanDeliverReply(is_inline)) {
      return;
    }
    CallIntoApp(callback, context, json.c_str());
  }

  void SendSecretJson(ardia::Secret payload) {
    if (!callback_) {
      return;
    }
    ArdiaEngineReply callback = std::exchange(callback_, nullptr);
    void* context = std::exchange(context_, nullptr);
    if (!TheLifecycle().OnUiThread()) {
      inline_flag_.reset();
      scoped_refptr<base::SingleThreadTaskRunner> runner;
      {
        std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
        runner = UiTaskRunnerHolder().ui_runner;
      }
      if (runner) {
        runner->PostTask(
            FROM_HERE,
            base::BindOnce(
                [](ArdiaEngineReply cb, uintptr_t ctx, ardia::Secret secret) {
                  if (TheLifecycle().CanDeliverReply(false)) {
                    CallIntoApp(cb, reinterpret_cast<void*>(ctx), secret.value().c_str());
                  }
                },
                callback, reinterpret_cast<uintptr_t>(context),
                std::move(payload)));
      }
      return;
    }
    const bool is_inline = inline_flag_ && *inline_flag_;
    inline_flag_.reset();
    if (!TheLifecycle().CanDeliverReply(is_inline)) {
      return;
    }
    CallIntoApp(callback, context, payload.value().c_str());
  }

  void SendValue(const base::ValueView value) {
    SendJson(SerializeJson(value));
  }

  void SendDict(base::DictValue dict) {
    SendJson(SerializeJson(dict));
  }

  void SendError(std::string_view message) {
    SendDict(ErrorDict(message));
  }

 private:
  void DeliverErrorIfPending() {
    if (callback_) {
      SendError("no reply");
    }
  }

  ArdiaEngineReply callback_ = nullptr;
  void* context_ = nullptr;
  std::shared_ptr<bool> inline_flag_;
};

class AppExtensionSurface : public views::WidgetObserver {
 public:
  using Event = base::RepeatingCallback<void(base::DictValue)>;
  AppExtensionSurface(Browser* browser, uint64_t parent, uint64_t serial, Event event)
      : browser_(browser->GetWeakPtr()), owner_identity_(browser), parent_(parent), serial_(serial), event_(std::move(event)) {}
  ~AppExtensionSurface() override {
    weak_factory_.InvalidateWeakPtrs();
    observation_.Reset();
    surfaces_.reset();
    widget_.reset();
  }
  bool Init(const base::DictValue& args, Profile* profile, ShowPopupCallback shown) {
    if (!IsRunningOnX11() || !browser_ || browser_->GetProfile() != profile) {
      if (shown) std::move(shown).Run(nullptr);
      return false;
    }
    widget_ = std::make_unique<views::Widget>();
    views::Widget::InitParams params(views::Widget::InitParams::CLIENT_OWNS_WIDGET,
                                     views::Widget::InitParams::TYPE_WINDOW_FRAMELESS);
    params.name = "ArdiaExtensionSurface";
    params.bounds = gfx::Rect(-32000, -32000, 1, 1);
    widget_->Init(std::move(params));
    observation_.Observe(widget_.get());
    widget_->ShowInactive();
    ParkX11PageWindow(window());
    popup_ = StringArg(args, "kind") == "popup";
    auto view = std::make_unique<views::View>();
    root_ = view.get();
    widget_->SetContentsView(std::move(view));
    surfaces_ = std::make_unique<ardia::LinuxExtensionSurfaces>(browser_.get(), root_,
        base::BindRepeating([](base::WeakPtr<AppExtensionSurface> self, int, base::DictValue data) {
          if (self) self->event_.Run(std::move(data));
        }, weak_factory_.GetWeakPtr()), base::BindRepeating([] { return 1.0; }),
        base::BindRepeating([](base::WeakPtr<AppExtensionSurface> self) -> gfx::NativeView {
          return self && self->widget_ ? self->widget_->GetNativeWindow() : nullptr;
        }, weak_factory_.GetWeakPtr()));
    if (shown) surfaces_->ExpectPopup(std::string(GURL(StringArg(args, "url")).GetHost()), std::move(shown));
    surfaces_->CreateNative(args, profile, base::BindOnce(
        [](base::WeakPtr<AppExtensionSurface> self, bool okay, base::Value value) {
          if (self && okay && value.is_dict()) self->id_ = value.GetDict().FindInt("id").value_or(0);
        }, weak_factory_.GetWeakPtr()));
    if (!id_ || !contents() || !window()) return false;
    sessions::SessionTabHelper::CreateForWebContents(
        contents(), sessions::SessionTabHelper::DelegateLookup{});
    visible_ = true;
    surfaces_->PlaceNative(id_, gfx::Rect(0, 0, 1, 1), visible_);
    return true;
  }
  content::WebContents* contents() const { return surfaces_ ? surfaces_->NativeContents(id_) : nullptr; }
  uint64_t parent() const { return parent_; }
  uint64_t serial() const { return serial_; }
  Browser* browser() const { return browser_ ? static_cast<Browser*>(browser_.get()) : nullptr; }
  bool ForBrowser(BrowserWindowInterface* browser) const { return browser == owner_identity_; }
  bool popup() const { return popup_; }
  uint32_t window() const {
    auto* native = widget_ ? widget_->GetNativeWindow() : nullptr;
    return native && native->GetHost() ? static_cast<uint32_t>(native->GetHost()->GetAcceleratedWidget()) : 0;
  }
  void Show(bool visible) {
    visible_ = visible;
    if (!widget_ || !root_) return;
    surfaces_->PlaceNative(id_, root_->GetLocalBounds(), visible);
    if (visible) {
      auto geometry = X11WindowGeometry(window());
      if (geometry && X11WindowIsChildOf(window(), static_cast<uint32_t>(parent_))) {
        ShowX11PageInParent(window(), static_cast<uint32_t>(parent_), geometry->x, geometry->y,
                            geometry->width, geometry->height, nullptr);
      }
    } else {
      HideX11PageWindow(window(), false);
    }
  }
  bool visible() const { return visible_; }
  void Focus() {
    if (auto* page = contents()) page->Focus();
  }
  void OnWidgetBoundsChanged(views::Widget*, const gfx::Rect& bounds) override {
    if (root_) root_->SetBoundsRect(gfx::Rect(bounds.size()));
    if (surfaces_) surfaces_->PlaceNative(id_, gfx::Rect(bounds.size()), visible_);
  }
  void OnWidgetDestroying(views::Widget*) override {
    observation_.Reset();
    surfaces_.reset();
    root_ = nullptr;
    event_.Run(base::DictValue().Set("type", "windowClose"));
  }
 private:
  base::WeakPtr<BrowserWindowInterface> browser_;
  const raw_ptr<BrowserWindowInterface> owner_identity_;
  uint64_t parent_;
  const uint64_t serial_;
  Event event_;
  std::unique_ptr<views::Widget> widget_;
  raw_ptr<views::View> root_ = nullptr;
  std::unique_ptr<ardia::LinuxExtensionSurfaces> surfaces_;
  int id_ = 0;
  bool visible_ = false;
  bool popup_ = false;
  base::ScopedObservation<views::Widget, views::WidgetObserver> observation_{this};
  base::WeakPtrFactory<AppExtensionSurface> weak_factory_{this};
};

class ProfileDeletion : public ProfileManagerObserver,
                        public BrowserCollectionObserver {
 public:
  using Owned = base::RepeatingCallback<bool(Profile*)>;
  static void Start(Profile* profile, Owned owned, AppReply reply) {
    if (!DeletingDesktopProfiles().insert(profile->GetPath()).second) {
      reply.SendError("this profile already has a deletion in progress");
      return;
    }
    auto* request = new ProfileDeletion(profile, std::move(owned), std::move(reply));
    request->Begin();
  }
  void OnDeletionCancelled(const base::FilePath& path) {
    if (!marking_ || path != path_) return;
    marking_ = false;
    ScheduleFinish(false, "Chromium cancelled the profile deletion");
  }
  void OnProfileMarkedForPermanentDeletion(Profile* profile) override {
    if (profile == profile_.get()) ScheduleFinish(IsProfileDirectoryMarkedForDeletion(path_), {});
  }
  void OnProfileManagerDestroying() override { ScheduleFinish(false, "the engine is shutting down"); }
  void OnBrowserClosed(BrowserWindowInterface* browser) override {
    if (active_browser_.get() == browser) {
      active_browser_ = {};
      close_cancelled_ = {};
    }
    ScheduleCheck();
  }
  void OnBrowserCreated(BrowserWindowInterface*) override { ScheduleCheck(); }
 private:
  ProfileDeletion(Profile* profile, Owned owned, AppReply reply)
      : path_(profile->GetPath()), profile_(profile->GetWeakPtr()), owned_(std::move(owned)),
        reply_(std::move(reply)), keep_alive_(std::make_unique<ScopedProfileKeepAlive>(
            profile, ProfileKeepAliveOrigin::kProfileDeletionProcess)) {}
  void Begin() {
    if (!profile_ || !owned_.Run(profile_.get())) {
      ScheduleFinish(false, "this profile has a foreign or shared owner");
      return;
    }
    if (IsProfileDirectoryMarkedForDeletion(path_)) {
      ScheduleFinish(true, {});
      return;
    }
    observation_.Observe(g_browser_process->profile_manager());
    browsers_.Observe(GlobalBrowserCollection::GetInstance());
    timeout_.Start(FROM_HERE, base::Seconds(30),
                   base::BindOnce(&ProfileDeletion::RetirementTimedOut, weak_factory_.GetWeakPtr()));
    GlobalBrowserCollection::GetInstance()->ForEach([&](BrowserWindowInterface* browser) {
      if (browser->GetProfile()->GetOriginalProfile() == profile_.get()) targets_.push_back(browser->GetWeakPtr());
      return true;
    });
    ConfirmClose();
  }
  void RetirementTimedOut() {
    if (!close_approved_ && !marking_) ScheduleFinish(false, "the profile is still in use");
  }
  void RetirementOwnersTimedOut() {
    if (!finishing_ && !marking_ && close_approved_ && !active_browser_) {
      ScheduleFinish(false, "the retired profile owners did not finish shutting down");
    }
  }
  void BeforeUnloadAnswered(bool approved) {
    if (finishing_) return;
    waiting_beforeunload_ = false;
    if (!approved) {
      ScheduleFinish(false, "a page refused to close");
      return;
    }
    ScheduleCheck();
  }
  void ConfirmClose() {
    if (finishing_ || waiting_beforeunload_) return;
    if (!profile_ || !owned_.Run(profile_.get())) {
      ScheduleFinish(false, "this profile has a foreign or shared owner");
      return;
    }
    for (const auto& target : targets_) {
      if (!target) continue;
      if (target->GetProfile()->GetOriginalProfile() != profile_.get()) {
        ScheduleFinish(false, "the profile owner changed");
        return;
      }
      waiting_beforeunload_ = true;
      if (UnloadController::From(target.get())->RunBeforeUnloadForShutdown(
              false, base::BindRepeating(&ProfileDeletion::BeforeUnloadAnswered,
                                         weak_factory_.GetWeakPtr()))) return;
      waiting_beforeunload_ = false;
      if (finishing_) return;
    }
    close_approved_ = true;
    timeout_.Stop();
    drain_.Start(FROM_HERE, base::Milliseconds(100),
                 base::BindRepeating(&ProfileDeletion::Check, weak_factory_.GetWeakPtr()));
    CloseNext();
  }
  void CloseCancelled(BrowserWindowInterface*, BrowserWindowInterface::ClosingStatus status) {
    if (status == BrowserWindowInterface::ClosingStatus::kDeniedByUser ||
        status == BrowserWindowInterface::ClosingStatus::kDeniedByPolicy) {
      ScheduleFinish(false, "a page refused to close");
    }
  }
  void CloseNext() {
    if (finishing_ || active_browser_) return;
    if (!profile_ || !owned_.Run(profile_.get())) {
      ScheduleFinish(false, "this profile has a foreign or shared owner");
      return;
    }
    while (next_target_ < targets_.size()) {
      auto target = targets_[next_target_++];
      if (!target) continue;
      if (target->GetProfile()->GetOriginalProfile() != profile_.get() ||
          !owned_.Run(profile_.get())) {
        ScheduleFinish(false, "the profile owner changed");
        return;
      }
      active_browser_ = target;
      close_cancelled_ = UnloadController::From(target.get())->RegisterBrowserCloseCancelled(
          base::BindRepeating(&ProfileDeletion::CloseCancelled, weak_factory_.GetWeakPtr()));
      target->GetWindow()->Close();
      return;
    }
    ScheduleCheck();
  }
  void ScheduleCheck() {
    if (finishing_ || check_pending_) return;
    check_pending_ = true;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&ProfileDeletion::Check, weak_factory_.GetWeakPtr()));
  }
  void Check() {
    check_pending_ = false;
    if (finishing_ || marking_ || (close_approved_ && active_browser_)) return;
    if (!profile_ || !owned_.Run(profile_.get())) {
      ScheduleFinish(false, "this profile has a foreign or shared owner");
      return;
    }
    if (!close_approved_) {
      ConfirmClose();
      return;
    }
    if (active_browser_) return;
    if (next_target_ < targets_.size()) {
      CloseNext();
      return;
    }
    bool live_browser = false;
    GlobalBrowserCollection::GetInstance()->ForEach([&](BrowserWindowInterface* browser) {
      if (browser->GetProfile()->GetOriginalProfile() == profile_.get()) live_browser = true;
      return true;
    });
    if (live_browser) return;
    for (Profile* otr : profile_->GetAllOffTheRecordProfiles()) {
      if (!ardia::UsesBrowserOwnedPrivateProfileLifetime(otr) && retiring_otr_.insert(otr).second) {
        ProfileDestroyer::DestroyOTRProfileWhenAppropriate(otr);
      }
    }
    if (profile_->HasAnyOffTheRecordProfile()) return;
    bool retiring_owner = false;
    for (const auto& [origin, count] :
         g_browser_process->profile_manager()->GetKeepAlivesByPath(path_)) {
      if (count > 0 && origin != ProfileKeepAliveOrigin::kWaitingForFirstBrowserWindow &&
          !(origin == ProfileKeepAliveOrigin::kProfileDeletionProcess && count == 1)) {
        if (origin == ProfileKeepAliveOrigin::kBrowserWindow ||
            origin == ProfileKeepAliveOrigin::kOffTheRecordProfile) {
          retiring_owner = true;
          continue;
        }
        ScheduleFinish(false, "this profile has an active background or shared owner");
        return;
      }
    }
    if (retiring_owner) {
      if (!retirement_timeout_.IsRunning()) {
        retirement_timeout_.Start(
            FROM_HERE, base::Seconds(30),
            base::BindOnce(&ProfileDeletion::RetirementOwnersTimedOut, weak_factory_.GetWeakPtr()));
      }
      return;
    }
    marking_ = true;
    timeout_.Stop();
    retirement_timeout_.Stop();
    drain_.Stop();
    browsers_.Reset();
    deletion_cancelled_ = AddProfileDeletionCancelledCallback(
        base::BindRepeating(&ProfileDeletion::OnDeletionCancelled, weak_factory_.GetWeakPtr()));
    const base::FilePath path = path_;
    ProfileManager* manager = g_browser_process->profile_manager();
    manager->GetDeleteProfileHelper().MaybeScheduleProfileForDeletion(
        path, base::DoNothing(), ProfileMetrics::DELETE_PROFILE_SETTINGS);
    if (profile_) manager->ClearFirstBrowserWindowKeepAlive(profile_.get());
  }
  void ScheduleFinish(bool deleted, std::string error) {
    if (finishing_) return;
    finishing_ = true;
    deletion_cancelled_ = {};
    for (const auto& target : targets_) {
      if (target) UnloadController::From(target.get())->ResetBeforeUnloadForShutdown();
    }
    close_cancelled_ = {};
    timeout_.Stop();
    retirement_timeout_.Stop();
    drain_.Stop();
    browsers_.Reset();
    observation_.Reset();
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&ProfileDeletion::Finish, weak_factory_.GetWeakPtr(),
                                  deleted, std::move(error)));
  }
  void Finish(bool deleted, std::string error) {
    if (!deleted && !marking_) DeletingDesktopProfiles().erase(path_);
    if (!error.empty()) {
      reply_.SendError(error);
    } else {
      base::DictValue result;
      result.Set("deleted", deleted);
      reply_.SendDict(std::move(result));
    }
    delete this;
  }
  const base::FilePath path_;
  const base::WeakPtr<Profile> profile_;
  const Owned owned_;
  AppReply reply_;
  std::unique_ptr<ScopedProfileKeepAlive> keep_alive_;
  base::OneShotTimer timeout_;
  base::OneShotTimer retirement_timeout_;
  base::RepeatingTimer drain_;
  std::vector<base::WeakPtr<BrowserWindowInterface>> targets_;
  base::WeakPtr<BrowserWindowInterface> active_browser_;
  base::CallbackListSubscription close_cancelled_;
  base::CallbackListSubscription deletion_cancelled_;
  size_t next_target_ = 0;
  bool waiting_beforeunload_ = false;
  bool close_approved_ = false;
  bool check_pending_ = false;
  bool marking_ = false;
  bool finishing_ = false;
  std::set<Profile*> retiring_otr_;
  base::ScopedObservation<ProfileManager, ProfileManagerObserver> observation_{this};
  base::ScopedObservation<GlobalBrowserCollection, BrowserCollectionObserver> browsers_{this};
  base::WeakPtrFactory<ProfileDeletion> weak_factory_{this};
};

class AppTabObserver
    : public content::WebContentsObserver,
      public content::WebContentsUserData<AppTabObserver>,
      public favicon::FaviconDriverObserver,
      public find_in_page::FindResultObserver,
      public zoom::ZoomObserver,
      public blocked_content::UrlListManager::Observer {
 public:
  explicit AppTabObserver(content::WebContents* contents);
  ~AppTabObserver() override;

  static AppTabObserver* Bind(content::WebContents* contents, std::string key);
  static int TabIdOf(content::WebContents* contents);

  const std::string& key() const { return key_; }
  void ReleaseKey() { key_.clear(); }
  bool closed_by_host() const { return closed_by_host_; }
  void set_closed_by_host() { closed_by_host_ = true; }
  void WatchOpeningBlank(int64_t navigation_id);
  bool OnlyShowedOpeningBlank() const;
  void NoteNavigation();
  LinuxPageMedia* media() const { return media_.get(); }
  void NotifyDiscardedIfNeeded();
  void Send(std::string_view name, base::DictValue data);
  void SendZoom(bool user);

 private:
  friend class content::WebContentsUserData<AppTabObserver>;

  void ObserveHelpers();
  blocked_content::PopupBlockerTabHelper* LivePopups();
  void SendNavigation();
  void CheckSecurity();
  void OnRecentlyAudibleChanged(bool was_recently_audible);
  void SendBlockedPopup(int32_t popup_id, base::DictValue popup);

  void DidStartNavigation(content::NavigationHandle* handle) override;
  void DidFinishNavigation(content::NavigationHandle* handle) override;
  void DidStartLoading() override;
  void DidStopLoading() override;
  void LoadProgressChanged(double progress) override;
  void TitleWasSet(content::NavigationEntry* entry) override;
  void DidChangeThemeColor() override;
  void DidChangeVisibleSecurityState() override;
  void NavigationListPruned(const content::PrunedDetails& details) override;
  void NavigationEntriesDeleted() override;
  void DidUpdateAudioMutingState(bool muted) override;
  void OnWebContentsFocused(content::RenderWidgetHost* host) override;
  void PrimaryMainFrameRenderProcessGone(base::TerminationStatus status) override;
  void WasDiscarded() override;
  void OnPageScaleFactorChanged(float page_scale_factor) override;
  void DidToggleFullscreenModeForTab(bool entered_fullscreen,
                                     bool will_cause_resize) override;
  void WebContentsDestroyed() override;

  void OnFaviconUpdated(favicon::FaviconDriver* favicon_driver,
                        NotificationIconType notification_icon_type,
                        const GURL& icon_url,
                        bool icon_url_changed,
                        const gfx::Image& image) override;
  void OnFindResultAvailable(content::WebContents* contents) override;
  void OnFindTabHelperDestroyed(find_in_page::FindTabHelper* helper) override;
  void OnZoomChanged(const zoom::ZoomController::ZoomChangedEventData& data) override;
  void OnZoomControllerDestroyed(zoom::ZoomController* controller) override;
  void BlockedUrlAdded(int32_t popup_id, const GURL& url) override;

  std::string key_;
  std::unique_ptr<LinuxPageMedia> media_;
  bool closed_by_host_ = false;
  bool navigation_pending_ = false;
  bool left_by_download_ = false;
  bool discarded_ = false;
  bool fullscreen_ = false;
  bool page_channel_attached_ = false;
  int http_status_ = 0;
  int document_count_ = 0;
  int64_t opening_navigation_id_ = 0;
  int opening_entry_id_ = 0;
  double pinch_scale_ = 1.0;
  std::string last_security_json_;
  raw_ptr<find_in_page::FindTabHelper> find_helper_ = nullptr;
  raw_ptr<zoom::ZoomController> zoom_ = nullptr;
  raw_ptr<blocked_content::PopupBlockerTabHelper, DisableDanglingPtrDetection> popups_ =
      nullptr;
  base::CallbackListSubscription audible_subscription_;
  base::ScopedObservation<favicon::FaviconDriver, favicon::FaviconDriverObserver>
      favicon_observation_{this};
  base::WeakPtrFactory<AppTabObserver> weak_factory_{this};

  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(AppTabObserver);

class LinuxAppHost : public BrowserCollectionObserver,
                     public TabStripModelObserver,
                     public PictureInPictureWindowManager::Observer {
 public:
  LinuxAppHost() = default;
  LinuxAppHost(const LinuxAppHost&) = delete;
  LinuxAppHost& operator=(const LinuxAppHost&) = delete;
  ~LinuxAppHost() override = default;

  void Prepare() {
    if (!keep_alive_) {
      keep_alive_ = std::make_unique<ScopedKeepAlive>(
          KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
    }
    g_ardia_linux_hosts_normal_windows = true;
    g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;
    g_ardia_linux_before_shutdown = &StopLinuxAppHost;
    g_ardia_linux_defer_quit = []() { return TheHost().DeferQuitIfAsked(); };
    g_ardia_linux_page_host_binder = &RegisterLinuxPageHostBinder;
    g_ardia_open_action_popup = [](BrowserWindowInterface& browser, const extensions::Extension& extension,
                                   ShowPopupCallback& callback, std::string* error) {
      return TheHost().ExtensionPopup(browser, extension, callback, error);
    };
    g_ardia_extension_side_panel = [](BrowserWindowInterface* browser, content::WebContents* contents,
                                      const extensions::ExtensionId& extension, bool open) {
      return TheHost().ExtensionSidePanel(browser, contents, extension, open);
    };
    g_ardia_devtools_dock_changed = [](BrowserWindowInterface*, content::WebContents* inspected,
                                      content::WebContents*) {
      TheHost().DevToolsChanged(inspected);
    };
  }

  bool StartLibrary(const base::FilePath& library_path) {
    ui_task_runner_ = base::SingleThreadTaskRunner::GetCurrentDefault();
    {
      std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
      UiTaskRunnerHolder().ui_runner = ui_task_runner_;
    }

    g_ardia_linux_hosts_normal_windows = true;
    g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;
    g_ardia_linux_before_shutdown = &StopLinuxAppHost;
    g_ardia_linux_defer_quit = []() { return TheHost().DeferQuitIfAsked(); };
    g_ardia_keeps_window_without_tabs = [](const BrowserWindowInterface* browser) {
      return TheHost().KeepsBrowser(browser);
    };

    if (!browser_observation_.IsObserving()) {
      browser_observation_.Observe(GlobalBrowserCollection::GetInstance());
      GlobalBrowserCollection::GetInstance()->ForEach(
          [this](BrowserWindowInterface* browser) {
            OnBrowserCreated(browser);
            return true;
          });
    }
    closing_all_browsers_subscription_ = chrome::AddClosingAllBrowsersCallback(
        base::BindRepeating(&LinuxAppHost::OnClosingAllBrowsers,
                            weak_factory_.GetWeakPtr()));

    dlerror();
    library_handle_ = dlopen(library_path.value().c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!library_handle_) {
      const char* err = dlerror();
      FailStart(std::string("Ardia's app library could not be loaded: ") +
                (err ? err : "unknown dlopen error"));
      return true;
    }

    auto start_fn = reinterpret_cast<ArdiaAppStartFunction>(
        dlsym(library_handle_, ARDIA_APP_START_SYMBOL));
    auto abi_version_fn = reinterpret_cast<ArdiaAppAbiVersionFunction>(
        dlsym(library_handle_, ARDIA_APP_ABI_VERSION_SYMBOL));
    stop_fn_ = reinterpret_cast<ArdiaAppStopFunction>(
        dlsym(library_handle_, ARDIA_APP_STOP_SYMBOL));
    failure_text_fn_ = reinterpret_cast<ArdiaAppStartFailureTextFunction>(
        dlsym(library_handle_, ARDIA_APP_START_FAILURE_TEXT_SYMBOL));

    if (!start_fn) {
      FailStart("Ardia's app library does not export " ARDIA_APP_START_SYMBOL);
      return true;
    }

    const uint32_t app_abi = abi_version_fn ? CallIntoApp(abi_version_fn) : 1u;
    const TableSelection selection =
        SelectEngineApiTable(app_abi, &V1Table(), &V2Table());
    if (!selection.table) {
      FailStart(selection.refusal);
      return true;
    }

    negotiated_v2_ = selection.table == &V2Table();
    TheLifecycle().BeginStart(std::this_thread::get_id());
    ac_engine_set_event_sink(&LinuxAppHost::OnEngineServiceEvent, nullptr);
    InstallCredentialPrompts();
    if (!pip_observation_.IsObserving()) pip_observation_.Observe(PictureInPictureWindowManager::GetInstance());

    const int32_t status = CallIntoApp(start_fn, selection.table);
    if (status != ARDIA_APP_START_OK) {
      TheLifecycle().FinishStart(false);
      fd_watches_.StopAll();
      ac_engine_set_event_sink(nullptr, nullptr);
      event_sink_ = nullptr;
      event_sink_context_ = nullptr;
      question_handler_ = nullptr;
      question_handler_context_ = nullptr;
      ui::OzonePlatform::GetInstance()->SetSharedWaylandDispatch(base::RepeatingClosure());
      display_dispatch_ = nullptr;
      display_dispatch_context_ = nullptr;
      const char* failure_text = failure_text_fn_ ? CallIntoApp(failure_text_fn_) : nullptr;
      std::string reason =
          failure_text && *failure_text
              ? std::string(failure_text)
              : std::string("The app refused to start");
      reason += " (code " + std::to_string(status) + ").";
      FailStart(reason);
      return true;
    }

    TheLifecycle().FinishStart(true);
    if (event_sink_ && ardia::LinuxOpenUrlsPending() && ui_task_runner_) {
      ui_task_runner_->PostTask(
          FROM_HERE, base::BindOnce(&LinuxAppHost::DeliverOpenUrls,
                                    weak_factory_.GetWeakPtr()));
    }
    return true;
  }

  void StopLibrary() {
    const AppPhase phase = TheLifecycle().phase();
    if (phase != AppPhase::kRunning && phase != AppPhase::kStarting) return;
    if (std::exchange(library_stopped_, true)) {
      return;
    }
    const bool call_stop = TheLifecycle().BeginStop();
    SetScrollObserver(false);
    g_ardia_devtools_dock_changed = nullptr;
    g_ardia_open_action_popup = nullptr;
    g_ardia_extension_side_panel = nullptr;
    while (!pending_extension_popups_.empty()) FailExtensionPopup(pending_extension_popups_.begin()->first);
    extension_surfaces_.clear();
    pip_observation_.Reset();
    for (const auto& [key, contents] : tabs_) {
      if (auto* observer = AppTabObserver::FromWebContents(contents); observer && observer->media()) {
        observer->media()->CancelPendingPictureInPicture();
      }
    }
    closing_all_browsers_subscription_ = {};
    terminate_check_timer_.Stop();
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    fd_watches_.StopAll();
    if (capture_) capture_->Stop();
    if (call_stop && stop_fn_) {
      CallIntoApp(stop_fn_);
    }
    TheLifecycle().FinishStop();
    ac_engine_set_event_sink(nullptr, nullptr);
    event_sink_ = nullptr;
    event_sink_context_ = nullptr;
    question_handler_ = nullptr;
    question_handler_context_ = nullptr;
    ui::OzonePlatform::GetInstance()->SetSharedWaylandDispatch(base::RepeatingClosure());
    display_dispatch_ = nullptr;
    display_dispatch_context_ = nullptr;
    DetachAllWindows();
    StopWatchingBrowsers();
    weak_factory_.InvalidateWeakPtrs();
    tabs_.clear();
    offers_.clear();
    keyboard_wanted_.clear();
    keep_alive_.reset();
    g_ardia_linux_defer_quit = nullptr;
    g_ardia_linux_before_shutdown = nullptr;
  }

  void StopWatchingBrowsers() {
    TabStripModelObserver::StopObservingAll(this);
    hosted_.clear();
    foreign_.clear();
    popup_browsers_.clear();
    browser_observation_.Reset();
  }

  void SetEventSink(ArdiaEngineEventSink sink, void* context) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    event_sink_ = sink;
    event_sink_context_ = context;
    if (event_sink_ && ardia::LinuxOpenUrlsPending() && ui_task_runner_) {
      ui_task_runner_->PostTask(
          FROM_HERE, base::BindOnce(&LinuxAppHost::DeliverOpenUrls,
                                    weak_factory_.GetWeakPtr()));
    }
  }

  uint64_t NativePageToken(Browser* browser) const {
    return IsRunningOnX11() ? X11WindowOf(browser) : linux_app::WaylandPageOf(browser);
  }

  content::WebContents* PageOfWidget(content::RenderWidgetHost* widget) const {
    if (!widget) return nullptr;
    for (const auto& [key, contents] : tabs_) {
      if (!contents || !contents->GetRenderWidgetHostView() ||
          contents->GetRenderWidgetHostView()->GetRenderWidgetHost() != widget) continue;
      auto hosted = hosted_.find(BrowserOf(contents));
      if (hosted != hosted_.end() && hosted->second.shown == key &&
          attached_windows_.Contains(hosted->second.parent) &&
          !DesktopProfileDeleting(Profile::FromBrowserContext(contents->GetBrowserContext()))) return contents.get();
    }
    return nullptr;
  }

  content::WebContents* PageOfView(uint64_t view) const {
    if (!view) return nullptr;
    for (const auto& [key, contents] : tabs_) {
      if (contents && contents->GetRenderWidgetHostView() &&
          NativePageToken(BrowserOf(contents)) == view &&
          PageOfWidget(contents->GetRenderWidgetHostView()->GetRenderWidgetHost()) == contents) return contents.get();
    }
    return nullptr;
  }

  void ResetPageInput(content::WebContents* contents) {
    if (contents && contents->GetRenderWidgetHostView()) {
      content::ArdiaSetDesktopHistoryReserved(contents->GetRenderWidgetHostView()->GetRenderWidgetHost(), false);
    }
  }

  bool PageWheelInput(content::RenderWidgetHost* widget, const PageWheel& wheel) {
    content::WebContents* contents = PageOfWidget(widget);
    if (!scroll_observer_ || !contents || !question_handler_) {
      content::ArdiaSetDesktopHistoryReserved(widget, false);
      return false;
    }
    base::DictValue data = PageWheelData(wheel);
    if (!ParsePageWheel(data)) return false;
    if (wheel.phase == PageWheel::kPhaseBegan || wheel.phase == PageWheel::kPhaseMayBegin) {
      content::ArdiaSetDesktopHistoryReserved(widget, true);
    }
    base::DictValue question;
    question.Set("question", "pageScrollInput");
    question.Set("view", FormatDecimalUint64(NativePageToken(BrowserOf(contents))));
    question.Set("takesSwipes", content::ArdiaDesktopHistoryReserved(widget));
    question.Set("wheel", std::move(data));
    auto answer = AskQuestion(question);
    if (!answer) return false;
    auto parsed = base::JSONReader::Read(*answer, base::JSON_PARSE_CHROMIUM_EXTENSIONS);
    return parsed && parsed->is_dict() && parsed->GetDict().FindBool("handled").value_or(false);
  }

  void PageScrollAck(content::RenderWidgetHost* widget, const blink::WebInputEvent& input, bool consumed) {
    content::WebContents* contents = scroll_observer_ ? PageOfWidget(widget) : nullptr;
    if (!contents) return;
    int ack;
    if (input.GetType() == blink::WebInputEvent::Type::kMouseWheel) {
      const auto& wheel = static_cast<const PageWheel&>(input);
      if (wheel.phase != PageWheel::kPhaseBegan && wheel.phase != PageWheel::kPhaseChanged &&
          wheel.phase != PageWheel::kPhaseNone) return;
      ack = wheel.phase == PageWheel::kPhaseBegan ? 0 : 1;
    } else if (input.GetType() == blink::WebInputEvent::Type::kGestureScrollBegin) {
      ack = 0;
    } else if (input.GetType() == blink::WebInputEvent::Type::kGestureScrollUpdate) {
      ack = 1;
    } else {
      return;
    }
    base::DictValue event;
    event.Set("event", "scrollAck");
    event.Set("view", FormatDecimalUint64(NativePageToken(BrowserOf(contents))));
    event.Set("ack", ack);
    event.Set("consumed", consumed);
    Emit("bridge", std::move(event));
  }

  void PageOverscroll(content::RenderWidgetHost* widget, bool allowed) {
    content::WebContents* contents = scroll_observer_ ? PageOfWidget(widget) : nullptr;
    if (!contents) return;
    base::DictValue event;
    event.Set("event", "overscroll");
    event.Set("view", FormatDecimalUint64(NativePageToken(BrowserOf(contents))));
    event.Set("allowed", allowed);
    Emit("bridge", std::move(event));
  }

  void SetScrollObserver(bool enabled) {
    scroll_observer_ = enabled;
    for (const auto& [key, contents] : tabs_) ResetPageInput(contents);
    content::g_ardia_desktop_page_wheel = enabled ? +[](content::RenderWidgetHost* widget, const PageWheel& wheel) {
      return TheHost().PageWheelInput(widget, wheel);
    } : nullptr;
    content::g_ardia_desktop_page_scroll_ack = enabled ? +[](content::RenderWidgetHost* widget,
                                                           const blink::WebInputEvent& event, bool consumed) {
      TheHost().PageScrollAck(widget, event, consumed);
    } : nullptr;
    content::g_ardia_desktop_page_overscroll = enabled ? +[](content::RenderWidgetHost* widget, bool allowed) {
      TheHost().PageOverscroll(widget, allowed);
    } : nullptr;
  }

  void SetQuestionHandler(ArdiaEngineAsk ask, void* context) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    question_handler_ = ask;
    question_handler_context_ = context;
  }

  void SetDisplayDispatch(ArdiaEngineTask dispatch, void* context) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    display_dispatch_ = dispatch;
    display_dispatch_context_ = context;
    ui::OzonePlatform::GetInstance()->SetSharedWaylandDispatch(
        dispatch ? base::BindRepeating([] {
          auto& host = TheHost();
          if (TheLifecycle().CanDeliverCallback() && host.display_dispatch_) {
            CallIntoApp(host.display_dispatch_, host.display_dispatch_context_);
          }
        }) : base::RepeatingClosure());
  }

  const ArdiaEngineDisplay* Display() {
    if (!TheLifecycle().OnUiThread()) {
      return nullptr;
    }
    return display_info_.Get();
  }

  int32_t PostTask(uint64_t delay_microseconds,
                   ArdiaEngineTask task,
                   void* context) {
    if (!task) {
      return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    }
    constexpr uint64_t kMaxDelayMicros =
        static_cast<uint64_t>(std::numeric_limits<int64_t>::max() / 2);
    const base::TimeDelta delay = base::Microseconds(
        static_cast<int64_t>(std::min(delay_microseconds, kMaxDelayMicros)));
    const uintptr_t raw_ctx = reinterpret_cast<uintptr_t>(context);
    return TheLifecycle().TryAdmitTask([delay, task, raw_ctx]() {
      scoped_refptr<base::SingleThreadTaskRunner> runner;
      {
        std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
        runner = UiTaskRunnerHolder().ui_runner;
      }
      if (!runner) {
        return false;
      }
      base::OnceClosure closure = base::BindOnce(
          [](ArdiaEngineTask fn, uintptr_t ctx) {
            if (TheLifecycle().CanDeliverCallback()) {
              CallIntoApp(fn, reinterpret_cast<void*>(ctx));
            }
          },
          task, raw_ctx);
      if (delay.is_zero()) {
        return runner->PostTask(FROM_HERE, std::move(closure));
      }
      return runner->PostDelayedTask(FROM_HERE, std::move(closure), delay);
    });
  }

  uint64_t WatchFd(int32_t fd,
                   uint32_t interest,
                   ArdiaEngineFdReady ready,
                   void* context) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback()) {
      return 0;
    }
    return fd_watches_.Watch(fd, interest, ready, context);
  }

  void UnwatchFd(uint64_t watch) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    fd_watches_.Unwatch(watch);
  }

  int32_t AttachWindow(const ArdiaEngineWindowSurface* surface) {
    if (!TheLifecycle().OnUiThread()) {
      return ARDIA_ENGINE_ERROR_WRONG_THREAD;
    }
    if (!TheLifecycle().CanDeliverCallback()) {
      return ARDIA_ENGINE_ERROR_STOPPING;
    }
    const ArdiaEngineDisplay* active_display = display_info_.Get();
    const int32_t status = ValidateWindowSurface(
        surface, active_display ? active_display->kind : ARDIA_ENGINE_SURFACE_NONE,
        active_display ? active_display->nativeDisplay : nullptr);
    if (status != ARDIA_ENGINE_OK) {
      return status;
    }
    if (surface->kind == ARDIA_ENGINE_SURFACE_X11 &&
        !X11WindowExists(surface->windowHandle)) {
      return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    }
    attached_windows_.Attach(surface->windowHandle);
    return ARDIA_ENGINE_OK;
  }

  void DetachWindow(uint64_t window_handle) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    std::vector<std::string> closing_extensions;
    for (const auto& [key, surface] : extension_surfaces_) if (surface->parent() == window_handle) closing_extensions.push_back(key);
    for (const auto& key : closing_extensions) CloseExtensionSurface(key);
    std::vector<Browser*> pending_popups;
    for (const auto& [browser, pending] : pending_extension_popups_) if (pending.parent == window_handle) pending_popups.push_back(browser);
    for (auto* browser : pending_popups) FailExtensionPopup(browser);
    keyboard_wanted_.erase(window_handle);
    for (auto& [browser, hosted] : hosted_) {
      const uint32_t page_xid = X11WindowOf(browser);
      const bool owned_by_window = hosted.parent == window_handle;
      const bool inside_window =
          page_xid != 0 && window_handle > 0 && window_handle <= 0xFFFFFFFFu &&
          X11WindowIsDescendantOf(page_xid, static_cast<uint32_t>(window_handle));
      if (!owned_by_window && !inside_window) {
        continue;
      }
      if (!hosted.shown.empty()) {
        HidePage(browser, hosted, true);
      } else if (page_xid != 0) {
        ReparentX11WindowToRoot(page_xid);
      }
      linux_app::HideWaylandPage(browser);
      hosted.wayland_lease = 0;
      hosted.wayland_visible = false;
      hosted.parent = 0;
      hosted.app_owned_placement = false;
    }
    attached_windows_.Detach(window_handle);
  }

  void Emit(std::string_view topic, base::DictValue payload) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !event_sink_) {
      return;
    }
    std::string topic_str(topic);
    std::string json = SerializeJson(payload);
    CallIntoApp(event_sink_, event_sink_context_, topic_str.c_str(), json.c_str());
  }

  void InstallCredentialPrompts() {
    LinuxPagePromptsDelegate delegate;
    delegate.tab_for = base::BindRepeating(
        [](LinuxAppHost* host, content::WebContents* contents) {
          LinuxPromptTab result;
          AppTabObserver* observer =
              contents ? AppTabObserver::FromWebContents(contents) : nullptr;
          if (!observer || observer->key().empty() ||
              host->FindTab(observer->key()) != contents) {
            return result;
          }
          Browser* browser = host->BrowserOf(contents);
          auto found = host->hosted_.find(browser);
          if (found == host->hosted_.end() ||
              !host->attached_windows_.Contains(found->second.parent)) {
            return result;
          }
          result.window = AppTabObserver::TabIdOf(contents);
          result.key = observer->key();
          result.shown = found->second.shown == observer->key() ? 1 : 0;
          return result;
        },
        base::Unretained(this));
    delegate.page_event = base::BindRepeating(
        [](LinuxAppHost* host, content::WebContents* contents,
           std::string_view name, base::Value data) {
          if ((name != "passwordPrompt" && name != "autofillPrompt") ||
              !data.is_dict()) {
            return false;
          }
          AppTabObserver* observer =
              contents ? AppTabObserver::FromWebContents(contents) : nullptr;
          if (!observer || observer->key().empty() ||
              host->FindTab(observer->key()) != contents) {
            return false;
          }
          auto found = host->hosted_.find(host->BrowserOf(contents));
          if (found == host->hosted_.end() ||
              !host->attached_windows_.Contains(found->second.parent)) {
            return false;
          }
          base::DictValue event;
          event.Set("event", name);
          event.Set("key", observer->key());
          event.Set("windowHandle", FormatDecimalUint64(found->second.parent));
          event.Set("prompt", std::move(data));
          host->Emit("bridge", std::move(event));
          return true;
        },
        base::Unretained(this));
    StartLinuxCredentialPrompts(std::move(delegate));
  }

  std::optional<std::string> AskQuestion(const base::DictValue& question) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !question_handler_) {
      return std::nullopt;
    }
    QuestionExchange exchange;
    return exchange.Ask(question_handler_, question_handler_context_,
                        SerializeJson(question));
  }

  const char* TestGateRefusal() {
    if (!TheLifecycle().OnUiThread()) {
      return nullptr;
    }
    static constexpr char kNoRefusal[] = "";
    static constexpr char kLinuxTestRefusal[] =
        "secure test mode is unavailable on Linux";
    const auto* cmd = base::CommandLine::ForCurrentProcess();
    if (cmd && (cmd->HasSwitch(kTestSwitch) || cmd->HasSwitch(kTraceSwitch))) {
      return kLinuxTestRefusal;
    }
    return kNoRefusal;
  }

  void HostCall(const char* verb_raw,
                const char* args_raw,
                uint64_t window_handle,
                ArdiaEngineReply reply_cb,
                void* context) {
    if (!TheLifecycle().OnUiThread()) {
      if (reply_cb) {
        scoped_refptr<base::SingleThreadTaskRunner> runner;
        {
          std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
          runner = UiTaskRunnerHolder().ui_runner;
        }
        if (runner) {
          runner->PostTask(
              FROM_HERE,
              base::BindOnce(
                  [](ArdiaEngineReply cb, uintptr_t ctx) {
                    if (TheLifecycle().CanDeliverReply(false)) {
                      CallIntoApp(cb, reinterpret_cast<void*>(ctx),
                         "{\"error\":\"wrong thread\"}");
                    }
                  },
                  reply_cb, reinterpret_cast<uintptr_t>(context)));
        }
      }
      return;
    }

    auto inline_flag = std::make_shared<bool>(true);
    AppLifecycle::ScopedInlineCall inline_scope(TheLifecycle());
    AppReply reply(reply_cb, context, inline_flag);

    std::optional<base::DictValue> args = base::JSONReader::ReadDict(
        args_raw && *args_raw ? args_raw : "{}", base::JSON_PARSE_RFC);
    if (!args) {
      reply.SendError("bad arguments");
      *inline_flag = false;
      return;
    }
    DispatchHostCall(verb_raw ? verb_raw : "", std::move(*args), window_handle,
                     std::move(reply));
    *inline_flag = false;
  }

  void EngineCall(const char* name_raw,
                  const char* profile_raw,
                  const char* args_raw,
                  ArdiaEngineReply reply_cb,
                  void* context) {
    if (!TheLifecycle().OnUiThread()) {
      if (reply_cb) {
        scoped_refptr<base::SingleThreadTaskRunner> runner;
        {
          std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
          runner = UiTaskRunnerHolder().ui_runner;
        }
        if (runner) {
          runner->PostTask(
              FROM_HERE,
              base::BindOnce(
                  [](ArdiaEngineReply cb, uintptr_t ctx) {
                    if (TheLifecycle().CanDeliverReply(false)) {
                      CallIntoApp(cb, reinterpret_cast<void*>(ctx),
                         "{\"error\":\"wrong thread\"}");
                    }
                  },
                  reply_cb, reinterpret_cast<uintptr_t>(context)));
        }
      }
      return;
    }

    auto inline_flag = std::make_shared<bool>(true);
    AppLifecycle::ScopedInlineCall inline_scope(TheLifecycle());
    auto reply = std::make_unique<AppReply>(reply_cb, context, inline_flag);
    std::string name = name_raw ? name_raw : "";
    if (name.empty()) {
      reply->SendError("unknown call");
      *inline_flag = false;
      return;
    }
    std::string profile_name = profile_raw ? profile_raw : "";
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile_name);
    if (!parsed) {
      reply->SendError("bad arguments");
      *inline_flag = false;
      return;
    }
    ardia::Secret secret_args(
        std::string(args_raw && *args_raw ? args_raw : "{}"));
    ResolveDesktopProfile(
        profile_name, false,
        base::BindOnce(&LinuxAppHost::RunEngineServiceCall,
                       weak_factory_.GetWeakPtr(), std::move(name),
                       parsed->off_the_record, std::move(secret_args),
                       std::move(reply)));
    *inline_flag = false;
  }

  bool KeepsBrowser(const BrowserWindowInterface* browser) const {
    return false;
  }

  bool DeferQuitIfAsked() {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        quit_committed_ || !ask_before_terminating_) {
      return false;
    }
    browser_shutdown::SetTryingToQuit(false);
    const uint64_t attempt = ++terminate_attempt_;
    pending_terminate_attempt_ = attempt;
    base::DictValue request;
    request.Set("event", "menuCommand");
    request.Set("command", "terminateRequested");
    request.Set("arg", FormatDecimalUint64(attempt));
    Emit("bridge", std::move(request));
    terminate_check_timer_.Start(
        FROM_HERE, kTerminateCheckInterval,
        base::BindRepeating(&LinuxAppHost::CheckTerminateHeld,
                            weak_factory_.GetWeakPtr(), attempt));
    return true;
  }

  bool HandleUnhandledKey(content::WebContents* contents,
                          const input::NativeWebKeyboardEvent& event) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !contents) {
      return false;
    }
    const char* kind = nullptr;
    switch (event.GetType()) {
      case blink::WebInputEvent::Type::kRawKeyDown:
      case blink::WebInputEvent::Type::kKeyDown:
        kind = "down";
        break;
      case blink::WebInputEvent::Type::kKeyUp:
        kind = "up";
        break;
      default:
        return false;
    }
    Browser* browser = BrowserOf(contents);
    auto hosted = browser ? hosted_.find(browser) : hosted_.end();
    if (hosted == hosted_.end()) {
      return false;
    }
    std::string characters = KeyboardText(event.text);
    std::string unmodified = KeyboardText(event.unmodified_text);
    if (unmodified.empty()) {
      if (event.windows_key_code == ui::VKEY_ESCAPE) {
        unmodified = "\x1b";
      } else {
        unmodified = characters;
      }
    }
    if (characters.empty() && event.windows_key_code == ui::VKEY_ESCAPE) {
      characters = "\x1b";
    }
    base::DictValue key_event;
    key_event.Set("kind", kind);
    key_event.Set("keyCode", event.windows_key_code);
    key_event.Set("characters", std::move(characters));
    key_event.Set("charactersIgnoringModifiers", std::move(unmodified));
    key_event.Set("modifiers", static_cast<int>(KeyModifiersOf(event.GetModifiers())));
    key_event.Set(
        "isRepeat",
        (event.GetModifiers() & blink::WebInputEvent::kIsAutoRepeat) != 0);

    base::DictValue question;
    question.Set("question", "handleKey");
    if (hosted->second.parent != 0) {
      question.Set("window", FormatDecimalUint64(hosted->second.parent));
    }
    if (AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
        observer && !observer->key().empty()) {
      question.Set("tab", observer->key());
    }
    question.Set("event", std::move(key_event));
    const std::optional<std::string> answer_json = AskQuestion(question);
    if (!answer_json) {
      return false;
    }
    const std::optional<base::Value> answer =
        base::JSONReader::Read(*answer_json, base::JSON_PARSE_RFC);
    return answer && answer->is_bool() && answer->GetBool();
  }

  bool TakesOpenUrls() const {
    return TheLifecycle().OnUiThread() && TheLifecycle().CanDeliverCallback() &&
           (event_sink_ != nullptr || attached_windows_.Count() > 0 ||
            TheLifecycle().phase() == AppPhase::kStarting);
  }

  void DeliverOpenUrls() {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !event_sink_ || !ardia::LinuxOpenUrlsPending()) {
      return;
    }
    base::ListValue urls;
    for (std::string& url : ardia::TakeLinuxOpenUrls()) {
      urls.Append(std::move(url));
    }
    if (urls.empty()) {
      return;
    }
    base::DictValue payload;
    payload.Set("event", "openUrls");
    payload.Set("urls", std::move(urls));
    Emit("bridge", std::move(payload));
  }

  uint64_t ParentOf(content::WebContents* contents) const {
    if (auto* surface = ExtensionSurface(contents)) return attached_windows_.Contains(surface->parent()) ? surface->parent() : 0;
    auto found = hosted_.find(BrowserOf(contents));
    return found != hosted_.end() && attached_windows_.Contains(found->second.parent)
               ? found->second.parent : 0;
  }

  void CloseSourcePopups(content::WebContents* contents) {
    if (!contents || ExtensionSurface(contents)) return;
    Browser* browser = BrowserOf(contents);
    if (!browser) return;
    FailExtensionPopup(browser);
    for (const auto& [key, surface] : extension_surfaces_) {
      if (surface->ForBrowser(browser) && surface->popup()) {
        base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
            base::BindOnce(&LinuxAppHost::CloseExtensionSurfaceIfCurrent, weak_factory_.GetWeakPtr(), key, surface->serial()));
      }
    }
  }

  void TabDestroyed(AppTabObserver* observer) {
    if (!observer || observer->key().empty()) {
      return;
    }
    auto found = tabs_.find(observer->key());
    if (found != tabs_.end() && found->second == observer->web_contents()) {
      tabs_.erase(found);
      if (!observer->closed_by_host()) {
        base::DictValue data;
        if (DesktopProfileDeleting(Profile::FromBrowserContext(observer->web_contents()->GetBrowserContext()))) {
          data.Set("profileDeletion", true);
        }
        observer->Send("windowClose", std::move(data));
      }
      observer->set_closed_by_host();
      observer->ReleaseKey();
    }
  }

 private:
  struct HostedBrowser {
    uint64_t parent = 0;
    raw_ptr<Profile> profile = nullptr;
    std::string owner_key;
    std::string shown;
    FrameRect place;
    bool app_owned_placement = false;
    uint64_t wayland_lease = 0;
    bool wayland_visible = false;
  };

  struct PendingExtensionPopup {
    std::string extension;
    uint64_t parent;
    content::WeakDocumentPtr document;
    ShowPopupCallback callback;
    uint64_t serial;
  };

  struct Offer {
    base::WeakPtr<content::WebContents> contents;
    uint64_t parent = 0;
    bool heard = false;
  };

  static void ServiceReplyTrampoline(void* context, const char* json) {
    std::unique_ptr<AppReply> reply(static_cast<AppReply*>(context));
    if (reply) {
      std::string payload(json ? json : "{}");
      reply->SendSecretJson(ardia::Secret(std::move(payload)));
    }
  }

  static void OnEngineServiceEvent(void*, const char* topic, const char* json) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback()) {
      return;
    }
    std::optional<base::DictValue> payload =
        base::JSONReader::ReadDict(json ? json : "{}", base::JSON_PARSE_RFC);
    if (!payload) {
      return;
    }
    if (const std::string* directory = payload->FindString("profile")) {
      payload->Set("profile",
                   DesktopNameOfProfilePath(base::FilePath(*directory)));
    }
    base::DictValue event;
    event.Set("topic", topic ? topic : "");
    event.Set("payload", std::move(*payload));
    TheHost().Emit("engine", std::move(event));
  }

  ardia::desktop_capture::Service& CaptureService() {
    if (!capture_) {
      capture_ = std::make_unique<ardia::desktop_capture::Service>(
          base::BindRepeating(
              [](LinuxAppHost* host, std::string_view key) {
                return host->FindTab(std::string(key));
              }, base::Unretained(this)),
          base::BindRepeating([](const SkBitmap& bitmap, const gfx::SizeF&) {
            ui::Clipboard* clipboard = ui::Clipboard::GetForCurrentThread();
            if (!clipboard) return false;
            const auto before = clipboard->GetSequenceNumber(ui::ClipboardBuffer::kCopyPaste);
            {
              ui::ScopedClipboardWriter writer(ui::ClipboardBuffer::kCopyPaste);
              writer.WriteImage(bitmap);
            }
            return before != clipboard->GetSequenceNumber(ui::ClipboardBuffer::kCopyPaste);
          }));
    }
    return *capture_;
  }

  static int32_t CaptureAdmission(ArdiaCaptureReply reply) {
    if (!TheLifecycle().OnUiThread()) return ARDIA_ENGINE_ERROR_WRONG_THREAD;
    if (!TheLifecycle().CanDeliverCallback()) return ARDIA_ENGINE_ERROR_STOPPING;
    return reply ? ARDIA_ENGINE_OK : ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }

  static void CaptureReply(ArdiaCaptureReply reply, void* context,
                           ardia::desktop_capture::Status status,
                           ardia::desktop_capture::Image image) {
    using ardia::desktop_capture::Status;
    if (status != Status::kOk) {
      const auto error = status == Status::kCancelled ? ARDIA_CAPTURE_CANCELLED : ARDIA_CAPTURE_FAILED;
      CallIntoApp(reply, context, error, nullptr);
      return;
    }
    const bool png = !image.png.empty();
    ArdiaCaptureImage result = {};
    result.size = sizeof(result);
    result.format = png ? ARDIA_CAPTURE_PNG : ARDIA_CAPTURE_BGRA;
    result.frame = png ? 0 : image.frame;
    result.width = image.bitmap.width();
    result.height = image.bitmap.height();
    result.stride = png ? 0 : image.bitmap.rowBytes();
    result.pointsWidth = image.points.width();
    result.pointsHeight = image.points.height();
    result.bytes = png ? image.png.data()
                       : static_cast<const uint8_t*>(image.bitmap.getPixels());
    result.byteLength = png ? image.png.size() : image.bitmap.computeByteSize();
    CallIntoApp(reply, context, ARDIA_ENGINE_OK, &result);
  }

  static int32_t ARDIA_CALL ApiTakeFrame(const char* key, ArdiaCaptureReply reply, void* context) {
    const int32_t admission = CaptureAdmission(reply);
    if (admission != ARDIA_ENGINE_OK) return admission;
    if (!key || !*key) return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    return TheHost().CaptureService().TakeFrame(
               key, base::BindOnce(&CaptureReply, reply, context))
               ? ARDIA_ENGINE_OK : ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }

  static int32_t ARDIA_CALL ApiCopyArea(uint64_t frame, const ArdiaCaptureRect* area,
                                       ArdiaCaptureReply reply, void* context) {
    const int32_t admission = CaptureAdmission(reply);
    if (admission != ARDIA_ENGINE_OK) return admission;
    if (!area) return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    return TheHost().CaptureService().CopyArea(
               frame, gfx::RectF(area->x, area->y, area->width, area->height),
               gfx::SizeF(area->pointsWidth, area->pointsHeight),
               base::BindOnce(&CaptureReply, reply, context))
               ? ARDIA_ENGINE_OK : ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }

  static void ARDIA_CALL ApiReleaseFrame(uint64_t frame) {
    if (TheLifecycle().OnUiThread() && TheHost().capture_) {
      TheHost().capture_->ReleaseFrame(frame);
    }
  }

  static int32_t ARDIA_CALL ApiCopyFullPage(const char* key, uint64_t attempt,
                                           ArdiaCaptureReply reply, void* context) {
    const int32_t admission = CaptureAdmission(reply);
    if (admission != ARDIA_ENGINE_OK) return admission;
    if (!key || !*key) return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    return TheHost().CaptureService().CopyFullPage(
               key, attempt, base::BindOnce(&CaptureReply, reply, context))
               ? ARDIA_ENGINE_OK : ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }

  static void ARDIA_CALL ApiCancelFullPage(uint64_t attempt) {
    if (TheLifecycle().OnUiThread() && TheHost().capture_) {
      TheHost().capture_->CancelFullPage(attempt);
    }
  }

  static const ArdiaCaptureApi& CaptureTable() {
    static const ArdiaCaptureApi table = {
        sizeof(ArdiaCaptureApi), 0, &ApiTakeFrame, &ApiCopyArea,
        &ApiReleaseFrame, &ApiCopyFullPage, &ApiCancelFullPage,
    };
    return table;
  }

  static const ArdiaEngineApi& V1Table() {
    static const ArdiaEngineApi kV1 = {
        1u,
        ARDIA_ENGINE_API_V1_SIZE,
        &ApiSetEventSink,
        &ApiHostCall,
        &ApiEngineCall,
        &ApiTestGateRefusal,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
    };
    return kV1;
  }

  static const ArdiaEngineApi& V2Table() {
    static const ArdiaEngineApi kV2 = {
        ARDIA_ENGINE_API_VERSION,
        static_cast<uint32_t>(sizeof(ArdiaEngineApi)),
        &ApiSetEventSink,
        &ApiHostCall,
        &ApiEngineCall,
        &ApiTestGateRefusal,
        &ApiPostTask,
        &ApiWatchFd,
        &ApiUnwatchFd,
        &ApiDisplay,
        &ApiAttachWindow,
        &ApiDetachWindow,
        &ApiSetQuestionHandler,
        &ApiSetDisplayDispatch,
        &CaptureTable(),
    };
    return kV2;
  }

  static void ARDIA_CALL ApiSetEventSink(ArdiaEngineEventSink sink, void* ctx) {
    TheHost().SetEventSink(sink, ctx);
  }
  static void ARDIA_CALL ApiHostCall(const char* verb,
                                     const char* args,
                                     uint64_t window,
                                     ArdiaEngineReply reply,
                                     void* ctx) {
    TheHost().HostCall(verb, args, window, reply, ctx);
  }
  static void ARDIA_CALL ApiEngineCall(const char* name,
                                       const char* profile,
                                       const char* args,
                                       ArdiaEngineReply reply,
                                       void* ctx) {
    TheHost().EngineCall(name, profile, args, reply, ctx);
  }
  static const char* ARDIA_CALL ApiTestGateRefusal() {
    return TheHost().TestGateRefusal();
  }
  static int32_t ARDIA_CALL ApiPostTask(uint64_t delay_micros,
                                        ArdiaEngineTask task,
                                        void* ctx) {
    return TheHost().PostTask(delay_micros, task, ctx);
  }
  static uint64_t ARDIA_CALL ApiWatchFd(int32_t fd,
                                        uint32_t interest,
                                        ArdiaEngineFdReady ready,
                                        void* ctx) {
    return TheHost().WatchFd(fd, interest, ready, ctx);
  }
  static void ARDIA_CALL ApiUnwatchFd(uint64_t watch) {
    TheHost().UnwatchFd(watch);
  }
  static const ArdiaEngineDisplay* ARDIA_CALL ApiDisplay() {
    return TheHost().Display();
  }
  static int32_t ARDIA_CALL ApiAttachWindow(
      const ArdiaEngineWindowSurface* surface) {
    return TheHost().AttachWindow(surface);
  }
  static void ARDIA_CALL ApiDetachWindow(uint64_t window) {
    TheHost().DetachWindow(window);
  }
  static void ARDIA_CALL ApiSetQuestionHandler(ArdiaEngineAsk ask, void* ctx) {
    TheHost().SetQuestionHandler(ask, ctx);
  }
  static void ARDIA_CALL ApiSetDisplayDispatch(ArdiaEngineTask dispatch,
                                               void* ctx) {
    TheHost().SetDisplayDispatch(dispatch, ctx);
  }

  void FailStart(const std::string& reason) {
    LOG(ERROR) << "Ardia Linux app host: " << reason;
    terminate_check_timer_.Stop();
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    TheLifecycle().FinishStop();
    DetachAllWindows();
    StopWatchingBrowsers();
    weak_factory_.InvalidateWeakPtrs();
    keep_alive_.reset();
    g_ardia_linux_defer_quit = nullptr;
    g_ardia_linux_before_shutdown = nullptr;
    ChromeDevToolsManagerDelegate::AllowBrowserToClose();
    if (ui_task_runner_) {
      ui_task_runner_->PostTask(
          FROM_HERE, base::BindOnce(&chrome::CloseAllBrowsersAndQuit));
    }
  }

  void OnClosingAllBrowsers(bool closing) {
    if (closing) {
      return;
    }
    const bool cancelled_committed_quit = std::exchange(quit_committed_, false);
    if (!keep_alive_ &&
        (TheLifecycle().phase() == AppPhase::kRunning ||
         TheLifecycle().phase() == AppPhase::kStarting)) {
      keep_alive_ = std::make_unique<ScopedKeepAlive>(
          KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
    }
    if (cancelled_committed_quit) {
      EmitQuitCancelled();
    }
  }

  void EmitQuitCancelled() {
    base::DictValue cancelled;
    cancelled.Set("event", "quitCancelled");
    Emit("bridge", std::move(cancelled));
  }

  void CheckTerminateHeld(uint64_t attempt) {
    if (!pending_terminate_attempt_ || *pending_terminate_attempt_ != attempt) {
      terminate_check_timer_.Stop();
      return;
    }
    base::DictValue question;
    question.Set("question", "holdsTerminate");
    const std::optional<std::string> answer_json = AskQuestion(question);
    if (!pending_terminate_attempt_ || *pending_terminate_attempt_ != attempt) {
      terminate_check_timer_.Stop();
      return;
    }
    bool held = false;
    if (answer_json) {
      std::optional<base::Value> parsed =
          base::JSONReader::Read(*answer_json, base::JSON_PARSE_RFC);
      held = parsed && parsed->is_bool() && parsed->GetBool();
    }
    if (held) {
      return;
    }
    terminate_check_timer_.Stop();
    pending_terminate_attempt_.reset();
    base::DictValue unanswered;
    unanswered.Set("event", "menuCommand");
    unanswered.Set("command", "terminateUnanswered");
    unanswered.Set("arg", FormatDecimalUint64(attempt));
    Emit("bridge", std::move(unanswered));
    chrome::OnClosingAllBrowsers(false);
  }

  void CommitQuit() {
    terminate_check_timer_.Stop();
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    base::DictValue will_shut_down;
    will_shut_down.Set("event", "willShutDown");
    Emit("bridge", std::move(will_shut_down));
    if (ui_task_runner_) {
      ui_task_runner_->PostTask(
          FROM_HERE, base::BindOnce(&LinuxAppHost::FinishCommittedQuit,
                                    weak_factory_.GetWeakPtr()));
    }
  }

  void FinishCommittedQuit() {
    if (!quit_committed_) {
      return;
    }
    keep_alive_.reset();
    ChromeDevToolsManagerDelegate::AllowBrowserToClose();
    chrome::CloseAllBrowsersAndQuit();
  }

  void RunEngineServiceCall(std::string name,
                            bool off_the_record,
                            ardia::Secret args,
                            std::unique_ptr<AppReply> reply,
                            Profile* profile) {
    if (!profile) {
      reply->SendError("profile not loaded");
      return;
    }
    const std::string directory =
        profile->GetOriginalProfile()->GetPath().value();
    if (!off_the_record) {
      ac_engine_call(name.c_str(), directory.c_str(), args.value().c_str(),
                     &LinuxAppHost::ServiceReplyTrampoline, reply.release());
      return;
    }
    std::optional<base::Value> parsed =
        base::JSONReader::Read(args.value(), base::JSON_PARSE_RFC);
    if (!parsed || !parsed->is_dict()) {
      if (parsed) {
        ardia::Cleanse(*parsed);
      }
      reply->SendError("bad arguments");
      return;
    }
    parsed->GetDict().Set("offTheRecord", true);
    std::string marked = SerializeJson(parsed->GetDict());
    ardia::Cleanse(*parsed);
    ac_engine_call(name.c_str(), directory.c_str(), marked.c_str(),
                   &LinuxAppHost::ServiceReplyTrampoline, reply.release());
    ardia::Cleanse(marked);
  }

  void DetachAllWindows() {
    const std::set<uint64_t> windows = attached_windows_.Snapshot();
    for (uint64_t handle : windows) {
      DetachWindow(handle);
    }
    for (auto& [browser, hosted] : hosted_) {
      const uint32_t page_xid = X11WindowOf(browser);
      if (page_xid != 0) {
        ReparentX11WindowToRoot(page_xid);
      }
    }
    attached_windows_.Clear();
  }

  content::WebContents* FindTab(const std::string& key) const {
    auto found = tabs_.find(key);
    return found == tabs_.end() ? nullptr : found->second.get();
  }

  Browser* BrowserOf(content::WebContents* contents) const {
    if (auto* surface = ExtensionSurface(contents)) return surface->browser();
    return contents ? static_cast<Browser*>(
                          GlobalBrowserCollection::GetInstance()
                              ->FindBrowserWithTab(contents))
                    : nullptr;
  }

  Browser* OwnerOf(const TabStripModel* model) const {
    for (const auto& [browser, hosted] : hosted_) {
      if (browser->GetTabStripModel() == model) {
        return browser;
      }
    }
    for (Browser* browser : foreign_) {
      if (browser->GetTabStripModel() == model) {
        return browser;
      }
    }
    return nullptr;
  }

  std::optional<int> ParseOfferId(const std::string& adopt) const {
    const std::string_view prefix = kOfferedPrefix;
    if (!adopt.starts_with(prefix)) {
      return std::nullopt;
    }
    int id = 0;
    if (!base::StringToInt(adopt.substr(prefix.size()), &id)) {
      return std::nullopt;
    }
    return id;
  }

  content::WebContents* FindOffered(const std::string& adopt) const {
    const std::optional<int> id = ParseOfferId(adopt);
    if (!id) {
      return nullptr;
    }
    auto found = offers_.find(*id);
    if (found == offers_.end()) {
      return nullptr;
    }
    content::WebContents* contents = found->second.contents.get();
    if (!contents) {
      return nullptr;
    }
    const AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (observer && (observer->closed_by_host() || !observer->key().empty())) {
      return nullptr;
    }
    return contents;
  }

  Browser* NewPage(uint64_t parent, Profile* profile) {
    if (PrefService* prefs = profile->GetPrefs()) {
      if (prefs->FindPreference("helium.browser.rounded_frame")) {
        prefs->SetBoolean("helium.browser.rounded_frame", false);
      }
    }
    Browser* browser = nullptr;
    {
      base::AutoReset<bool> creating(&creating_browser_, true);
      BrowserWindowCreateParams params(BrowserWindowInterface::TYPE_NORMAL,
                                       *profile, true);
      params.omit_from_session_restore = true;
      params.should_trigger_session_restore = false;
      params.initial_bounds = gfx::Rect(0, 0, 1280, 800);
      params.initial_show_state = ui::mojom::WindowShowState::kNormal;
      browser = static_cast<Browser*>(CreateBrowserWindow(std::move(params)));
    }
    if (!browser) {
      return nullptr;
    }
    HostedBrowser hosted;
    hosted.parent = parent;
    hosted.profile = profile;
    hosted_[browser] = hosted;
    if (!IsRunningOnX11() && !linux_app::ClaimWaylandPage(browser)) {
      hosted_.erase(browser);
      browser->GetWindow()->Close();
      return nullptr;
    }
    browser->GetTabStripModel()->AddObserver(this);
    if (IsRunningOnX11() && !PrepareX11PageWindow(browser)) {
      browser->GetTabStripModel()->RemoveObserver(this);
      hosted_.erase(browser);
      browser->GetWindow()->Close();
      return nullptr;
    }
    if (!IsRunningOnX11()) {
      ParkBrowser(browser);
    }
    return browser;
  }

  void ParkBrowser(Browser* browser) {
    const uint32_t xid = X11WindowOf(browser);
    if (xid != 0) {
      ParkX11PageWindow(xid);
    }
  }

  bool MoveTab(content::WebContents* contents, Browser* from, Browser* target) {
    TabStripModel* source = from->GetTabStripModel();
    const int index = source->GetIndexOfWebContents(contents);
    if (index == TabStripModel::kNoTab) {
      return false;
    }
    auto found = hosted_.find(from);
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (found != hosted_.end() && observer &&
        found->second.shown == observer->key()) {
      HidePage(from, found->second, false);
    }
    base::AutoReset<bool> moving(&moving_tab_, true);
    std::unique_ptr<tabs::TabModel> moved = source->DetachTabAtForInsertion(index);
    if (!moved) {
      return false;
    }
    TabStripModel* dest = target->GetTabStripModel();
    dest->InsertDetachedTabAt(dest->count(), std::move(moved),
                              AddTabTypes::ADD_NONE);
    return true;
  }

  bool PlaceTabInParent(content::WebContents* contents,
                        uint64_t parent,
                        const std::string& key) {
    Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
    if (DesktopProfileDeleting(profile)) return false;
    Browser* from = BrowserOf(contents);
    if (!from) {
      return false;
    }
    auto current = hosted_.find(from);
    if (current != hosted_.end() && current->second.profile == profile &&
        current->second.owner_key == key) {
      if (current->second.parent != parent) {
        if (!current->second.shown.empty() &&
            !current->second.app_owned_placement) {
          HidePage(from, current->second, true);
        } else if (current->second.parent != 0) {
          auto wanted = keyboard_wanted_.find(current->second.parent);
          if (wanted != keyboard_wanted_.end() && wanted->second == key) {
            keyboard_wanted_.erase(wanted);
          }
        }
        current->second.parent = parent;
      }
      return true;
    }
    Browser* target = NewPage(parent, profile);
    if (!target) {
      return false;
    }
    if (!MoveTab(contents, from, target)) {
      hosted_.erase(target);
      target->GetWindow()->Close();
      return false;
    }
    hosted_[target].owner_key = key;
    return true;
  }

  void HidePage(Browser* browser, HostedBrowser& hosted, bool reparent_to_root) {
    if (hosted.parent != 0) {
      auto wanted = keyboard_wanted_.find(hosted.parent);
      if (wanted != keyboard_wanted_.end() && wanted->second == hosted.shown) {
        keyboard_wanted_.erase(wanted);
      }
    }
    if (content::WebContents* shown = FindTab(hosted.shown)) {
      CloseSourcePopups(shown);
      ResetPageInput(shown);
      content::RenderFrameHost* frame = shown->GetPrimaryMainFrame();
      if (frame && TheLifecycle().CanDeliverCallback() &&
          !DesktopProfileDeleting(Profile::FromBrowserContext(shown->GetBrowserContext()))) {
        DepartWhenLinuxPageHidden(shown, base::BindOnce([](content::WeakDocumentPtr document) {
          content::RenderFrameHost* frame = document.AsRenderFrameHostIfValid();
          content::WebContents* contents = frame ? content::WebContents::FromRenderFrameHost(frame) : nullptr;
          if (!contents || !frame->GetPage().IsPrimary() || !TheLifecycle().CanDeliverCallback() ||
              DesktopProfileDeleting(Profile::FromBrowserContext(contents->GetBrowserContext()))) return;
          if (auto* helper = AutoPictureInPictureTabHelper::FromWebContents(contents)) helper->OnTabActivatedChanged(false);
        }, frame->GetWeakDocumentPtr()));
      }
      NoteTabShownByHost(shown, false);
      performance_manager::PageLiveStateDecorator::SetIsActiveTab(shown, false);
      if (ExclusiveAccessManager* manager = ExclusiveAccessManager::From(browser)) {
        manager->OnTabDeactivated(shown);
      }
    }
    hosted.shown.clear();
    if (!IsRunningOnX11()) {
      linux_app::HideWaylandPage(browser);
      hosted.wayland_visible = false;
    }
    const uint32_t xid = X11WindowOf(browser);
    if (xid != 0 && (!hosted.app_owned_placement || reparent_to_root)) {
      HideX11PageWindow(xid, reparent_to_root);
    }
  }

  void CreateTab(base::DictValue args, uint64_t parent, AppReply reply) {
    const std::string key = StringArg(args, "key");
    if (key.empty()) {
      reply.SendError("missing key");
      return;
    }
    if (parent != 0 && !attached_windows_.Contains(parent)) {
      reply.SendError("the window closed");
      return;
    }
    const std::string adopt = StringArg(args, "adopt");
    if (!adopt.empty()) {
      const std::optional<int> adopt_id = ParseOfferId(adopt);
      if (!adopt_id) {
        reply.SendError("no such offered tab");
        return;
      }
      if (content::WebContents* existing = FindTab(key)) {
        if (AppTabObserver::TabIdOf(existing) != *adopt_id) {
          reply.SendError("tab key already in use");
          return;
        }
        if (!PlaceTabInParent(existing, parent, key)) {
          reply.SendError("the tab could not move");
          return;
        }
        base::DictValue result;
        result.Set("tab", AppTabObserver::TabIdOf(existing));
        reply.SendDict(std::move(result));
        return;
      }
      content::WebContents* offered = FindOffered(adopt);
      if (!offered) {
        reply.SendError("no such offered tab");
        return;
      }
      if (!PlaceTabInParent(offered, parent, key)) {
        reply.SendError("the offered tab could not move");
        return;
      }
      offers_.erase(*adopt_id);
      tabs_[key] = offered;
      AppTabObserver* observer = AppTabObserver::Bind(offered, key);
      observer->NoteNavigation();
      base::DictValue result;
      result.Set("tab", AppTabObserver::TabIdOf(offered));
      reply.SendDict(std::move(result));
      return;
    }
    if (content::WebContents* existing = FindTab(key)) {
      if (!PlaceTabInParent(existing, parent, key)) {
        reply.SendError("the tab could not move");
        return;
      }
      base::DictValue result;
      result.Set("tab", AppTabObserver::TabIdOf(existing));
      reply.SendDict(std::move(result));
      return;
    }
    const std::string url = StringArg(args, "url");
    const std::string profile_name = StringArg(args, "profile");
    ResolveDesktopProfile(
        profile_name, true,
        base::BindOnce(&LinuxAppHost::FinishCreateTab, weak_factory_.GetWeakPtr(),
                       key, url, parent, std::move(reply)));
  }

  void FinishCreateTab(std::string key,
                       std::string url,
                       uint64_t parent,
                       AppReply reply,
                       Profile* profile) {
    if (library_stopped_ || quit_committed_) {
      reply.SendError("Ardia is quitting");
      return;
    }
    if (!profile) {
      reply.SendError("profile not loaded");
      return;
    }
    if (DesktopProfileDeleting(profile)) {
      reply.SendError("profile is being deleted");
      return;
    }
    if (parent != 0 && !attached_windows_.Contains(parent)) {
      reply.SendError("the window closed");
      return;
    }
    if (content::WebContents* existing = FindTab(key)) {
      if (!PlaceTabInParent(existing, parent, key)) {
        reply.SendError("the tab could not move");
        return;
      }
      base::DictValue result;
      result.Set("tab", AppTabObserver::TabIdOf(existing));
      reply.SendDict(std::move(result));
      return;
    }
    Browser* browser = NewPage(parent, profile);
    if (!browser) {
      reply.SendError("no browser for this profile");
      return;
    }
    content::WebContents* contents = nullptr;
    int64_t opening_navigation_id = 0;
    {
      base::AutoReset<bool> creating(&creating_tab_, true);
      NavigateParams params(browser, GURL(url.empty() ? "about:blank" : url),
                            ui::PAGE_TRANSITION_TYPED);
      params.disposition = WindowOpenDisposition::kNewBackgroundTab;
      params.window_action = NavigateParams::WindowAction::kNoAction;
      base::WeakPtr<content::NavigationHandle> opening = Navigate(&params);
      if (opening) {
        opening_navigation_id = opening->GetNavigationId();
      }
      contents = params.navigated_or_inserted_contents;
    }
    if (!contents) {
      hosted_.erase(browser);
      browser->GetWindow()->Close();
      reply.SendError("the tab did not open");
      return;
    }
    hosted_[browser].owner_key = key;
    tabs_[key] = contents;
    AppTabObserver* observer = AppTabObserver::Bind(contents, key);
    if (url.empty()) {
      observer->WatchOpeningBlank(opening_navigation_id);
    }
    observer->NoteNavigation();
    base::DictValue result;
    result.Set("tab", AppTabObserver::TabIdOf(contents));
    reply.SendDict(std::move(result));
  }

  base::DictValue ShowTab(const base::DictValue& args, uint64_t parent) {
    const std::string key = StringArg(args, "key");
    if (auto found = extension_surfaces_.find(key); found != extension_surfaces_.end()) {
      if (found->second->parent() != parent || !attached_windows_.Contains(parent)) return ErrorDict("the extension belongs to another window");
      found->second->Show(args.FindBool("visible").value_or(true));
      return OkDict();
    }
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      return ErrorDict("no such tab");
    }
    Browser* browser = BrowserOf(contents);
    auto found = browser ? hosted_.find(browser) : hosted_.end();
    if (found == hosted_.end()) {
      return ErrorDict("the tab is not in a hosted window");
    }
    if (!args.FindBool("visible").value_or(true)) {
      if (found->second.shown == key) {
        HidePage(browser, found->second, false);
      }
      return OkDict();
    }
    if (parent == 0 || (IsRunningOnX11() && parent > 0xFFFFFFFFu) ||
        (!IsRunningOnX11() && !attached_windows_.Contains(parent))) {
      return ErrorDict("no window");
    }
    HostedBrowser& hosted = found->second;
    TabStripModel* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    if (index != TabStripModel::kNoTab && index != model->active_index()) {
      model->ActivateTabAt(index);
    }
    if (!IsRunningOnX11()) {
      if (hosted.parent != parent) {
        return ErrorDict("the Wayland page is not attached");
      }
      hosted.shown = key;
      performance_manager::PageLiveStateDecorator::SetIsActiveTab(contents, true);
      NoteTabInShownSlot(contents);
      NoteTabShownByHost(contents, true);
      return OkDict();
    }
    const uint32_t page_xid = X11WindowOf(browser);
    if (page_xid == 0) {
      return ErrorDict("the browser has no window");
    }
    const bool has_frame = args.FindDouble("width").has_value() &&
                           args.FindDouble("height").has_value();
    std::optional<FrameRect> placed_rect;
    if (has_frame && !hosted.app_owned_placement) {
      const bool unit_is_px = StringArg(args, "unit") == "px";
      const double scale = DeviceScaleForBrowser(browser);
      const std::optional<FrameRect> rect = ScaleFrameRect(
          args.FindDouble("x").value_or(0.0),
          args.FindDouble("y").value_or(0.0),
          args.FindDouble("width").value_or(0.0),
          args.FindDouble("height").value_or(0.0), unit_is_px, scale);
      if (!rect) {
        return ErrorDict("bad arguments");
      }
      if (!ShowX11PageInParent(page_xid, static_cast<uint32_t>(parent), rect->x,
                               rect->y, rect->width, rect->height, browser)) {
        if (!hosted.shown.empty()) {
          const bool restored =
              hosted.parent != 0 && hosted.parent <= 0xFFFFFFFFu &&
              hosted.place.width > 0 && hosted.place.height > 0 &&
              ShowX11PageInParent(page_xid, static_cast<uint32_t>(hosted.parent),
                                  hosted.place.x, hosted.place.y,
                                  hosted.place.width, hosted.place.height,
                                  browser);
          if (!restored) {
            HidePage(browser, hosted, false);
          }
        }
        return ErrorDict("could not place X11 page window");
      }
      placed_rect = *rect;
    }
    hosted.parent = parent;
    if (placed_rect) {
      hosted.place = *placed_rect;
    }
    hosted.shown = key;
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(contents, true);
    NoteTabInShownSlot(contents);
    ReturnBeforeLinuxPageHidden(contents);
    ardia::linux_pip::ClearIntent(contents);
    if (auto* helper = AutoPictureInPictureTabHelper::FromWebContents(contents)) helper->OnTabActivatedChanged(true);
    NoteTabShownByHost(contents, true);
    return OkDict();
  }

  base::DictValue CloseTab(const base::DictValue& args) {
    const std::string key = StringArg(args, "key");
    if (extension_surfaces_.contains(key)) {
      CloseExtensionSurface(key);
      return OkDict();
    }
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      return OkDict();
    }
    Browser* browser = BrowserOf(contents);
    TabStripModel* model = browser ? browser->GetTabStripModel() : nullptr;
    const int index =
        model ? model->GetIndexOfWebContents(contents) : TabStripModel::kNoTab;
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (!browser || index == TabStripModel::kNoTab) {
      auto found = browser ? hosted_.find(browser) : hosted_.end();
      if (found != hosted_.end() && found->second.shown == key) {
        HidePage(browser, found->second, false);
      }
      tabs_.erase(key);
      if (observer) {
        observer->set_closed_by_host();
        observer->ReleaseKey();
      }
      return OkDict();
    }
    const bool kept_for_reopen =
        !(observer && observer->OnlyShowedOpeningBlank());
    base::AutoReset<raw_ptr<content::WebContents>> closing(
        &closing_tab_by_host_, contents);
    model->CloseWebContentsAt(
        index, TabCloseTypes::CLOSE_USER_GESTURE |
                   (kept_for_reopen ? TabCloseTypes::CLOSE_CREATE_HISTORICAL_TAB
                                    : TabCloseTypes::CLOSE_NONE));
    return OkDict();
  }

  base::DictValue DiscardOffer(const base::DictValue& args) {
    content::WebContents* contents = FindOffered(StringArg(args, "adopt"));
    if (!contents) {
      return OkDict();
    }
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (observer && !observer->key().empty()) {
      return ErrorDict("the tab is in use");
    }
    CloseOffered(contents);
    return OkDict();
  }

  void CloseOffered(content::WebContents* contents) {
    offers_.erase(AppTabObserver::TabIdOf(contents));
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (observer && !observer->key().empty()) {
      return;
    }
    Browser* browser = BrowserOf(contents);
    if (!browser) {
      return;
    }
    TabStripModel* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    if (index != TabStripModel::kNoTab) {
      model->CloseWebContentsAt(index, TabCloseTypes::CLOSE_NONE);
    }
  }

  std::string KeyboardPage() const {
    const uint32_t focused = FocusedX11Window();
    if (focused == 0) {
      return std::string();
    }
    for (const auto& [key, surface] : extension_surfaces_) {
      const uint32_t xid = surface->window();
      if (surface->visible() && xid && (focused == xid || X11WindowIsDescendantOf(focused, xid))) return key;
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (hosted.shown.empty()) {
        continue;
      }
      const uint32_t page_xid = X11WindowOf(browser);
      if (page_xid != 0 &&
          (focused == page_xid || X11WindowIsChildOf(focused, page_xid))) {
        return hosted.shown;
      }
    }
    return std::string();
  }

  base::DictValue HostInfo() const {
    base::DictValue result;
    const std::string version(version_info::GetVersionNumber());
    result.Set("chromium", version);
    result.Set("chromiumVersion", version);
    if (g_browser_process && g_browser_process->profile_manager()) {
      result.Set("userDataDir",
                 g_browser_process->profile_manager()->user_data_dir().value());
    } else {
      result.Set("userDataDir", "");
    }
    int private_sessions = 0;
    if (g_browser_process && g_browser_process->profile_manager()) {
      for (Profile* profile :
           g_browser_process->profile_manager()->GetLoadedProfiles()) {
        if (profile && profile->HasPrimaryOTRProfile()) {
          ++private_sessions;
        }
      }
    }
    result.Set("privateSessions", private_sessions);
    result.Set("pageWindows", static_cast<int>(hosted_.size()));
    result.Set("popupBrowsers", static_cast<int>(popup_browsers_.size()));
    result.Set("offers", static_cast<int>(offers_.size()));
    result.Set("testInstance", TestInstance());
    result.Set("keyboardPage", KeyboardPage());
    result.Set("keyboardMayMove", !BackgroundInstance());
    base::ListValue wanted;
    for (const auto& [parent, key] : keyboard_wanted_) {
      wanted.Append(key);
    }
    result.Set("keyboardWanted", std::move(wanted));
    result.Set("keepAlive", keep_alive_ != nullptr);
    result.Set("askBeforeTerminating", ask_before_terminating_);
    return result;
  }

  base::DictValue ListTabs() const {
    base::ListValue tabs;
    for (const auto& [key, contents] : tabs_) {
      if (!contents) {
        continue;
      }
      base::DictValue tab;
      tab.Set("key", key);
      tab.Set("tab", AppTabObserver::TabIdOf(contents));
      tab.Set("url", contents->GetVisibleURL().spec());
      tab.Set("title", base::UTF16ToUTF8(contents->GetTitle()));
      tab.Set("loading", contents->IsLoading());
      tab.Set("discarded", contents->WasDiscarded());
      tab.Set("visible", contents->GetVisibility() == content::Visibility::VISIBLE);
      tab.Set("session", 0);
      Browser* browser = BrowserOf(contents);
      auto found = browser ? hosted_.find(browser) : hosted_.end();
      tab.Set("shown", found != hosted_.end() && found->second.shown == key);
      const uint32_t xid = X11WindowOf(browser);
      const std::optional<WindowGeometry> geom =
          xid ? X11WindowGeometry(xid) : std::nullopt;
      tab.Set("windowVisible", geom && geom->mapped);
      tab.Set("left", geom ? geom->x : 0);
      tab.Set("top", geom ? geom->y : 0);
      tab.Set("width", geom ? geom->width : 0);
      tab.Set("height", geom ? geom->height : 0);
      tabs.Append(std::move(tab));
    }
    base::DictValue result;
    result.Set("tabs", std::move(tabs));
    return result;
  }

  void DispatchTabCall(const base::DictValue& args, AppReply reply) {
    const std::string key = StringArg(args, "key");
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      reply.SendError("no such tab");
      return;
    }
    const std::string method = StringArg(args, "method");
    if (ExtensionSurface(contents) && method != "focus" && method != "getSecurityInfo" && method != "stopLoading") {
      reply.SendError("extension views do not support page commands");
      return;
    }
    content::NavigationController& controller = contents->GetController();
    if (method == "loadUrl") {
      const bool user_initiated = args.FindBool("userInitiated").value_or(false);
      content::NavigationController::LoadURLParams params(
          GURL(StringArg(args, "url")));
      params.transition_type =
          user_initiated
              ? ui::PageTransitionFromInt(ui::PAGE_TRANSITION_TYPED |
                                          ui::PAGE_TRANSITION_FROM_ADDRESS_BAR)
              : ui::PAGE_TRANSITION_AUTO_TOPLEVEL;
      params.has_user_gesture = user_initiated;
      AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
      if (observer && observer->OnlyShowedOpeningBlank()) {
        params.should_replace_current_entry = true;
      }
      controller.LoadURLWithParams(params);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "goBack") {
      if (controller.CanGoBack()) {
        controller.GoBack();
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "goForward") {
      if (controller.CanGoForward()) {
        controller.GoForward();
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "goToOffset") {
      if (const std::optional<int> offset = OptionalIntArg(args, "offset")) {
        if (controller.CanGoToOffset(*offset)) {
          controller.GoToOffset(*offset);
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "reload") {
      controller.Reload(content::ReloadType::NORMAL, true);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "forceReload") {
      controller.Reload(content::ReloadType::BYPASSING_CACHE, true);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "stopLoading") {
      contents->Stop();
      reply.SendDict(OkDict());
      return;
    }
    if (method == "setMuted") {
      contents->SetAudioMuted(args.FindBool("muted").value_or(false));
      reply.SendDict(OkDict());
      return;
    }
    if (method == "focus") {
      const uint32_t page_xid = NativePageWindow(contents);
      if (page_xid != 0 && !BackgroundInstance()) {
        FocusX11PageWindow(page_xid);
      }
      contents->Focus();
      reply.SendDict(OkDict());
      return;
    }
    if (method == "find") {
      if (auto* helper = find_in_page::FindTabHelper::FromWebContents(contents)) {
        helper->StartFinding(base::UTF8ToUTF16(StringArg(args, "text")),
                             args.FindBool("forward").value_or(true), false,
                             true);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "stopFinding") {
      if (auto* helper = find_in_page::FindTabHelper::FromWebContents(contents)) {
        helper->StopFinding(find_in_page::SelectionAction::kClear);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "zoomStep") {
      const std::string direction = StringArg(args, "direction");
      content::PageZoom action = content::PAGE_ZOOM_RESET;
      if (direction == "in") {
        action = content::PAGE_ZOOM_IN;
      } else if (direction == "out") {
        action = content::PAGE_ZOOM_OUT;
      }
      zoom::PageZoom::Zoom(contents, action);
      if (AppTabObserver* observer = AppTabObserver::FromWebContents(contents)) {
        observer->SendZoom(true);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "navigationEntries") {
      base::ListValue entries;
      const int current = controller.GetCurrentEntryIndex();
      for (int i = 0; i < controller.GetEntryCount(); ++i) {
        content::NavigationEntry* entry = controller.GetEntryAtIndex(i);
        base::DictValue item;
        item.Set("index", i);
        item.Set("url", entry->GetVirtualURL().spec());
        item.Set("title", base::UTF16ToUTF8(entry->GetTitleForDisplay()));
        item.Set("current", i == current);
        entries.Append(std::move(item));
      }
      base::DictValue result;
      result.Set("entries", std::move(entries));
      reply.SendDict(std::move(result));
      return;
    }
    if (method == "getSecurityInfo") {
      reply.SendDict(SecurityInfoFor(contents));
      return;
    }
    if (method == "showDevTools") {
      const std::string panel = StringArg(args, "panel");
      if (!panel.empty() && panel != "console" && panel != "elements") {
        reply.SendError("unsupported DevTools panel");
        return;
      }
      const auto action = panel == "console" ? DevToolsToggleAction::ShowConsolePanel() :
                          panel == "elements" ? DevToolsToggleAction::ShowElementsPanel() : DevToolsToggleAction::Show();
      DevToolsWindow::OpenDevToolsWindow(contents, action, DevToolsOpenedByAction::kMainMenuOrMainShortcut);
      if (!DevToolsWindow::GetInstanceForInspectedWebContents(contents)) {
        reply.SendError("DevTools is unavailable for this page");
        return;
      }
      DevToolsChanged(contents);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "openBlockedPopup") {
      int32_t popup_id = 0;
      if (base::StringToInt(StringArg(args, "id"), &popup_id)) {
        if (auto* helper =
                blocked_content::PopupBlockerTabHelper::FromWebContents(contents)) {
          helper->ShowBlockedPopup(popup_id,
                                   WindowOpenDisposition::kNewForegroundTab);
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "discard") {
      auto* unit = resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
          contents);
      const bool discarded =
          unit && unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL);
      base::DictValue result;
      result.Set("outcome", discarded ? "discarded" : "kept");
      reply.SendDict(std::move(result));
      return;
    }
    if (method == "sleepIfHidden") {
      const double seconds = args.FindDouble("seconds").value_or(0.0);
      base::ListValue kept = SleepLinuxTabIfHidden(contents, seconds);
      base::DictValue result;
      result.Set("keptBy", std::move(kept));
      reply.SendDict(std::move(result));
      return;
    }
    if (method == "setFrozen") {
      contents->SetPageFrozen(args.FindBool("frozen").value_or(false));
      reply.SendDict(OkDict());
      return;
    }
    if (method == "executeJavaScript") {
      if (content::RenderFrameHost* frame = contents->GetPrimaryMainFrame()) {
        frame->ExecuteJavaScriptInIsolatedWorld(
            base::UTF8ToUTF16(StringArg(args, "code")), base::NullCallback(),
            1);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "evaluate") {
      EvaluateTabScript(contents, StringArg(args, "code"), false,
                        std::move(reply));
      return;
    }
    reply.SendError("unsupported");
  }

  void EvaluateTabScript(content::WebContents* contents,
                         const std::string& code,
                         bool v2_shape,
                         AppReply reply) {
    content::RenderFrameHost* frame =
        contents ? contents->GetPrimaryMainFrame() : nullptr;
    if (!frame || !frame->IsRenderFrameLive()) {
      base::DictValue result;
      result.Set(v2_shape ? "json" : "result", base::Value());
      reply.SendDict(std::move(result));
      return;
    }
    frame->ExecuteJavaScriptInIsolatedWorld(
        base::UTF8ToUTF16(code),
        base::BindOnce(
            [](bool use_v2, AppReply done, base::Value value) {
              base::DictValue out;
              if (value.is_none()) {
                out.Set(use_v2 ? "json" : "result", base::Value());
              } else {
                out.Set(use_v2 ? "json" : "result", SerializeJson(value));
              }
              done.SendDict(std::move(out));
            },
            v2_shape, std::move(reply)),
        1);
  }

  void DispatchTabOp(const base::DictValue& args, AppReply reply) {
    const std::string key = StringArg(args, "key");
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      reply.SendError("no such tab");
      return;
    }
    const std::string op = StringArg(args, "op");
    if (ExtensionSurface(contents) && op != "nativeView") {
      reply.SendError("extension views do not support page operations");
      return;
    }
    if (op == "captureBlocks") {
      const auto query = ParseCaptureBlockQuery(args);
      if (!query) {
        reply.SendError("invalid capture block lookup");
        return;
      }
      auto done = std::make_shared<AppReply>(std::move(reply));
      const bool accepted = CaptureService().CaptureBlocks(
          key, query->frame, query->x, query->y, query->backing, base::Milliseconds(query->timeout),
          base::BindOnce([](std::shared_ptr<AppReply> done,
                            ardia::desktop_capture::Status status, base::DictValue result) {
            if (status != ardia::desktop_capture::Status::kOk) {
              const std::string* error = result.FindString("error");
              done->SendError(error ? *error : "the capture block lookup was cancelled");
            } else {
              done->SendDict(std::move(result));
            }
          }, done));
      if (!accepted) done->SendError("the capture frame or document is no longer available");
      return;
    }
    if (op == "devToolsLayout") {
      auto width = args.FindDouble("width");
      auto height = args.FindDouble("height");
      if (!width || !height || !std::isfinite(*width) || !std::isfinite(*height) ||
          *width < 0 || *height < 0 || *width > 100000 || *height > 100000) {
        reply.SendError("invalid DevTools container size");
        return;
      }
      const gfx::Rect available(0, 0, static_cast<int>(std::round(*width)), static_cast<int>(std::round(*height)));
      gfx::Rect tools;
      gfx::Rect page = available;
      DevToolsContentsResizingStrategy strategy;
      if (DevToolsWindow::GetInTabWebContents(contents, &strategy)) {
        ApplyDevToolsContentsResizingStrategy(strategy, available, &tools, &page);
      }
      const auto rect = [](const gfx::Rect& value) {
        base::DictValue result;
        result.Set("x", value.x());
        result.Set("y", value.y());
        result.Set("width", value.width());
        result.Set("height", value.height());
        return result;
      };
      base::DictValue result;
      result.Set("devTools", rect(tools));
      result.Set("page", rect(page));
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "enterPip" || op == "exitPictureInPicture") {
      auto* observer = AppTabObserver::FromWebContents(contents);
      LinuxPageMedia* media = observer ? observer->media() : nullptr;
      if (!media || !contents->GetPrimaryMainFrame() || !ParentOf(contents) ||
          DesktopProfileDeleting(Profile::FromBrowserContext(contents->GetBrowserContext()))) {
        reply.SendError("the page media is unavailable");
        return;
      }
      auto completed = base::BindOnce(
          [](base::WeakPtr<LinuxAppHost> host, std::string key,
             content::WeakDocumentPtr document, std::string route, AppReply done,
             bool okay, base::Value value) {
            content::RenderFrameHost* frame = document.AsRenderFrameHostIfValid();
            if (!host || !frame || !frame->GetPage().IsPrimary() ||
                host->FindTab(key) != content::WebContents::FromRenderFrameHost(frame)) {
              done.SendError("the page document changed");
              return;
            }
            if (!okay) {
              done.SendError(value.is_string() ? value.GetString() : "the media request failed");
              return;
            }
            base::DictValue result;
            if (!route.empty()) {
              result.Set("route", route);
              result.Set("opened", value.is_bool() && value.GetBool());
            }
            done.SendDict(std::move(result));
          }, weak_factory_.GetWeakPtr(), key,
          contents->GetPrimaryMainFrame()->GetWeakDocumentPtr(),
          op == "enterPip" ? (media->InPictureInPicture() ? std::string("alreadyOpen") :
                             media->SessionHasVideo() ? std::string("session") : std::string("element")) : std::string(),
          std::move(reply));
      if (op == "exitPictureInPicture") {
        media->Dispatch("exitPictureInPicture", base::ListValue(), false, std::move(completed));
        return;
      }
      const auto click = args.FindDouble("clickTime");
      if (!click || !std::isfinite(*click) || *click < 0) {
        std::move(completed).Run(false, base::Value("click time must be finite and nonnegative"));
        return;
      }
      ardia::linux_pip::NoteIntent(contents, ardia::linux_pip::Intent::kExplicit);
      media->EnterPictureInPictureFromBrowserUi(std::move(completed));
      return;
    }
    if (op == "forwardWheel") {
      const base::DictValue* data = args.FindDict("wheel");
      auto wheel = data ? ParsePageWheel(*data) : std::nullopt;
      auto* view = contents->GetRenderWidgetHostView();
      if (!wheel || !view || PageOfWidget(view->GetRenderWidgetHost()) != contents) {
        reply.SendError("invalid wheel or inactive page view");
        return;
      }
      const gfx::Rect bounds = contents->GetContainerBounds();
      wheel->SetPositionInScreen(bounds.x() + wheel->PositionInWidget().x(),
                                 bounds.y() + wheel->PositionInWidget().y());
      content::ArdiaForwardDesktopPageWheel(view->GetRenderWidgetHost(), *wheel);
      base::DictValue result;
      result.Set("forwarded", true);
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "callPage" || op == "callFrame") {
      const std::string frame = op == "callFrame" ? StringArg(args, "frame") : std::string();
      if (op == "callFrame" && frame.empty()) {
        reply.SendError("frame is required");
        return;
      }
      if (!LinuxPageChannel::GetOrCreate(contents)->CallPage(
              StringArg(args, "kind"), StringArg(args, "json"), frame)) {
        reply.SendError("the page frame is unavailable");
      } else {
        reply.SendDict(OkDict());
      }
      return;
    }
    if (op == "hasFrame") {
      reply.SendValue(base::Value(LinuxPageChannel::GetOrCreate(contents)->HasFrame(StringArg(args, "frame"))));
      return;
    }
    if (op == "executeExtensionAction") {
      base::ListValue values;
      values.Append(StringArg(args, "extensionId"));
      reply.SendValue(base::Value(ardia::LinuxExecuteExtensionAction(contents, values)));
      return;
    }
    if (op == "actionStates") {
      const base::ListValue* ids = args.FindList("ids");
      if (!ids || ids->size() > 256) {
        reply.SendError("invalid extension ids");
      } else {
        reply.SendDict(ardia::LinuxExtensionActionStates(contents, *ids));
      }
      return;
    }
    if (op == "sidePanelUrl") {
      const auto url = ardia::LinuxExtensionSidePanelUrl(contents, StringArg(args, "extensionId"));
      reply.SendValue(url ? base::Value(*url) : base::Value());
      return;
    }
    if (op == "passwordPrompt" || op == "autofillPrompt") {
      for (auto& [name, value] : LinuxPagePromptSnapshot(contents)) {
        if (name == op) {
          reply.SendValue(value);
          return;
        }
      }
      reply.SendValue(base::Value());
      return;
    }
    if (op == "resolvePasswordPrompt" || op == "resolveAutofillPrompt") {
      base::ListValue values;
      if (op == "resolvePasswordPrompt") {
        values.Append(StringArg(args, "action"));
        base::DictValue edits;
        if (const std::string* username = args.FindString("username")) {
          edits.Set("username", *username);
        }
        for (auto& [name, value] : LinuxPagePromptSnapshot(contents)) {
          if (name == "passwordPrompt" && value.is_dict()) {
            if (const std::string* offer = value.GetDict().FindString("offer")) {
              edits.Set("offer", *offer);
            }
          }
        }
        values.Append(std::move(edits));
      } else {
        int prompt_id = 0;
        if (!base::StringToInt(StringArg(args, "promptId"), &prompt_id) ||
            prompt_id <= 0) {
          reply.SendError("invalid autofill prompt id");
          return;
        }
        values.Append(prompt_id);
        values.Append(StringArg(args, "action"));
      }
      const std::string error = LinuxPagePromptCommand(contents, op, values);
      if (!error.empty()) {
        reply.SendError(error);
      } else {
        reply.SendDict(OkDict());
      }
      return;
    }
    if (op == "nativeView") {
      const std::optional<int> which =
          args.contains("which") ? OptionalIntArg(args, "which") : std::optional<int>(0);
      base::DictValue result;
      if (which && *which == 0) {
        Browser* browser = BrowserOf(contents);
        const uint64_t xid = IsRunningOnX11() ? NativePageWindow(contents) : NativePageToken(browser);
        if (xid != 0) {
          if (auto found = hosted_.find(browser); found != hosted_.end() && !ExtensionSurface(contents)) {
            found->second.app_owned_placement = true;
          }
          result.Set("handle", FormatDecimalUint64(xid));
        } else {
          result.Set("handle", base::Value());
        }
      } else {
        result.Set("handle", base::Value());
      }
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "setZoom") {
      if (std::optional<double> factor = args.FindDouble("zoom")) {
        if (*factor > 0.0) {
          zoom::ZoomController::FromWebContents(contents)->SetZoomLevel(
              blink::ZoomFactorToZoomLevel(*factor));
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "loadIfNeeded") {
      contents->GetController().LoadIfNecessary();
      reply.SendDict(OkDict());
      return;
    }
    if (op == "closeDevTools") {
      if (Browser* browser = BrowserOf(contents);
          browser && DevToolsWindow::GetInstanceForInspectedWebContents(contents)) {
        DevToolsWindow::ToggleDevToolsWindow(browser,
                                             DevToolsToggleAction::Toggle());
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "exitFullscreen") {
      if (contents->IsFullscreen()) {
        contents->ExitFullscreen(false);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "hasLiveFrame") {
      content::RenderFrameHost* frame = contents->GetPrimaryMainFrame();
      reply.SendValue(base::Value(frame && frame->IsRenderFrameLive()));
      return;
    }
    if (op == "discard" || op == "unloadKeepingHistory") {
      auto* unit = resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
          contents);
      const bool discarded =
          unit && unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL);
      reply.SendValue(base::Value(discarded));
      return;
    }
    if (op == "evaluate") {
      EvaluateTabScript(contents, StringArg(args, "code"), true,
                        std::move(reply));
      return;
    }
    if (op == "sleepIfUnused") {
      const double seconds = args.FindDouble("seconds").value_or(0.0);
      base::ListValue kept = SleepLinuxTabIfUnused(contents, seconds, {});
      base::DictValue result;
      result.Set("keptBy", std::move(kept));
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "wakeIfSleeping") {
      const bool was_discarded = contents->WasDiscarded();
      if (was_discarded) {
        contents->GetController().LoadIfNecessary();
      }
      reply.SendValue(base::Value(was_discarded));
      return;
    }
    reply.SendError("unsupported");
  }

  void DispatchEngineOp(const base::DictValue& args, AppReply reply) {
    const std::string op = StringArg(args, "op");
    if (op == "captureCapabilities") {
      base::DictValue result;
      result.Set("version", 1);
      result.Set("blockLookup", negotiated_v2_);
      result.Set("forwardWheel", negotiated_v2_);
      result.Set("pageAgent", negotiated_v2_);
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "setAutoPictureInPicture") {
      SetLinuxAutoPictureInPicture(args.FindBool("enabled").value_or(false));
      reply.SendDict(OkDict());
      return;
    }
    if (op == "setScrollObserver") {
      SetScrollObserver(args.FindBool("enabled").value_or(false));
      base::DictValue result;
      result.Set("enabled", scroll_observer_);
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "pageViewQuery") {
      auto token = ParseDecimalUint64(StringArg(args, "view"));
      content::WebContents* contents = token ? PageOfView(*token) : nullptr;
      auto* view = contents ? contents->GetRenderWidgetHostView() : nullptr;
      auto* widget = view ? view->GetRenderWidgetHost() : nullptr;
      const std::string query = StringArg(args, "query");
      bool value = false;
      if (query == "isPageView") value = contents != nullptr;
      else if (query == "isEditingText") {
        auto* client = view ? view->GetTextInputClient() : nullptr;
        value = client && client->GetTextInputType() != ui::TEXT_INPUT_TYPE_NONE;
      } else if (query == "takeSwipes") {
        value = scroll_observer_ && widget && question_handler_ &&
                content::ArdiaSetDesktopHistoryReserved(widget, true);
      } else if (query == "takesSwipes") {
        value = widget && content::ArdiaDesktopHistoryReserved(widget);
      } else {
        reply.SendError("unknown page view query");
        return;
      }
      base::DictValue result;
      result.Set("value", value);
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "setPageScript") {
      const base::Value* script = args.Find("script");
      if (script && !script->is_string() && !script->is_none()) {
        reply.SendError("page script must be a string or null");
        return;
      }
      ardia::desktop_page::SetPageScript(StringArg(args, "script"));
      reply.SendDict(OkDict());
      return;
    }
    if (op == "chromiumVersion") {
      reply.SendValue(base::Value(std::string(version_info::GetVersionNumber())));
      return;
    }
    if (op == "keepAliveState") {
      base::DictValue state;
      state.Set("active", keep_alive_ != nullptr);
      reply.SendDict(std::move(state));
      return;
    }
    if (op == "askBeforeTerminating") {
      ask_before_terminating_ = args.FindBool("enabled").value_or(false);
      reply.SendDict(OkDict());
      return;
    }
    if (op == "answerTerminate") {
      const std::optional<uint64_t> attempt =
          ParseDecimalUint64(StringArg(args, "attempt"));
      const bool current = pending_terminate_attempt_.has_value() &&
                           attempt.has_value() &&
                           *pending_terminate_attempt_ == *attempt;
      base::DictValue result = OkDict();
      result.Set("current", current);
      if (!current) {
        reply.SendDict(std::move(result));
        return;
      }
      terminate_check_timer_.Stop();
      pending_terminate_attempt_.reset();
      reply.SendDict(std::move(result));
      if (args.FindBool("quit").value_or(false)) {
        CommitQuit();
      } else {
        EmitQuitCancelled();
        chrome::OnClosingAllBrowsers(false);
      }
      return;
    }
    reply.SendError("unsupported");
  }

  void CloseBrowsersOfProfile(Profile* profile) {
    if (!profile) {
      return;
    }
    std::vector<base::WeakPtr<BrowserWindowInterface>> matching;
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          if (browser && browser->GetProfile() == profile) {
            matching.push_back(browser->GetWeakPtr());
          }
          return true;
        });
    for (const base::WeakPtr<BrowserWindowInterface>& weak : matching) {
      if (!weak) {
        continue;
      }
      Browser* browser = static_cast<Browser*>(weak.get());
      if (auto hosted = hosted_.find(browser); hosted != hosted_.end()) {
        if (!hosted->second.shown.empty()) {
          HidePage(browser, hosted->second, true);
        } else if (const uint32_t xid = X11WindowOf(browser); xid != 0) {
          ReparentX11WindowToRoot(xid);
        }
        hosted_.erase(hosted);
      }
      foreign_.erase(browser);
      popup_browsers_.erase(browser);
      TabStripModel* model = browser->GetTabStripModel();
      for (int index = 0; model && index < model->count(); ++index) {
        content::WebContents* contents = model->GetWebContentsAt(index);
        offers_.erase(AppTabObserver::TabIdOf(contents));
        AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
        if (!observer) {
          continue;
        }
        observer->set_closed_by_host();
        if (!observer->key().empty()) {
          auto tab = tabs_.find(observer->key());
          if (tab != tabs_.end() && tab->second == contents) {
            tabs_.erase(tab);
          }
          observer->ReleaseKey();
        }
      }
      UnloadController::From(browser)->set_force_skip_warning_user_on_close(
          true);
      browser->GetWindow()->Close();
    }
  }

  void ReleaseProfile(std::string_view profile_name) {
    ProfileManager* manager =
        g_browser_process ? g_browser_process->profile_manager() : nullptr;
    if (!manager) {
      return;
    }
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile_name);
    if (!parsed || !parsed->off_the_record) {
      return;
    }
    Profile* original =
        manager->GetProfileByPath(DesktopProfilePath(manager, *parsed));
    if (!original) {
      return;
    }
    Profile* otr = original->GetPrimaryOTRProfile(false);
    if (!otr || otr->ShutdownStarted()) {
      return;
    }
    base::WeakPtr<Profile> weak_otr = otr->GetWeakPtr();
    const bool browser_owned = ardia::UsesBrowserOwnedPrivateProfileLifetime(otr);
    CloseBrowsersOfProfile(otr);
    if (weak_otr && !weak_otr->ShutdownStarted() && !browser_owned) {
      ProfileDestroyer::DestroyOTRProfileWhenAppropriate(weak_otr.get());
    }
  }

  static void BrowsingDataCleared(void* context, const char* json) {
    std::unique_ptr<AppReply> reply(static_cast<AppReply*>(context));
    const auto result = json ? base::JSONReader::Read(json, base::JSON_PARSE_RFC)
                             : std::nullopt;
    if (!result || !result->is_dict() ||
        !result->GetDict().FindBool("ok").value_or(false)) {
      reply->SendError("browsing data could not be cleared completely");
      return;
    }
    reply->SendDict(OkDict());
  }

  bool ExclusivelyOwnsProfile(Profile* profile) const {
    if (!profile || profile->ShutdownStarted()) return false;
    for (const auto& [origin, count] :
         g_browser_process->profile_manager()->GetKeepAlivesByPath(profile->GetPath())) {
      if (count > 0 && origin != ProfileKeepAliveOrigin::kBrowserWindow &&
          origin != ProfileKeepAliveOrigin::kOffTheRecordProfile &&
          origin != ProfileKeepAliveOrigin::kWaitingForFirstBrowserWindow &&
          !(origin == ProfileKeepAliveOrigin::kProfileDeletionProcess && count == 1)) return false;
    }
    bool owned = true;
    GlobalBrowserCollection::GetInstance()->ForEach([&](BrowserWindowInterface* member) {
      if (member->GetProfile()->GetOriginalProfile() != profile) return true;
      Browser* browser = static_cast<Browser*>(member);
      if (!hosted_.contains(browser)) {
        owned = false;
        return false;
      }
      TabStripModel* model = browser->GetTabStripModel();
      for (int i = 0; i < model->count(); ++i) {
        content::WebContents* contents = model->GetWebContentsAt(i);
        AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
        if (!observer || observer->key().empty() || FindTab(observer->key()) != contents) {
          owned = false;
          return false;
        }
      }
      return true;
    });
    return owned;
  }

  void RunProfileOperation(base::DictValue args, AppReply reply, Profile* profile) {
    if (!profile || profile->ShutdownStarted()) {
      reply.SendError("profile not loaded");
      return;
    }
    const std::string op = StringArg(args, "op");
    if (op == "clearBrowsingData") {
      const base::ListValue* types = args.FindList("types");
      if (!types || types->empty()) {
        reply.SendDict(OkDict());
        return;
      }
      if (profile->IsOffTheRecord()) {
        reply.SendError("private browsing data is cleared with its session");
        return;
      }
      base::DictValue input;
      input.Set("types", types->Clone());
      if (const base::Value* since = args.Find("sinceMs");
          since && !since->is_none()) {
        if (!since->is_double() && !since->is_int()) {
          reply.SendError("invalid browsing data time");
          return;
        }
        const double milliseconds = since->GetDouble();
        if (!std::isfinite(milliseconds)) {
          reply.SendError("invalid browsing data time");
          return;
        }
        input.Set("since", milliseconds);
      }
      const std::string json = SerializeJson(input);
      ac_engine_call("ac_browsing_data_clear", profile->GetPath().value().c_str(),
                     json.c_str(), &BrowsingDataCleared,
                     new AppReply(std::move(reply)));
      return;
    }
    if (op == "fetchIcon") {
      const auto limit = OptionalIntArg(args, "maxBytes");
      if (!limit || *limit <= 0) {
        reply.SendError("invalid icon size limit");
        return;
      }
      FetchLinuxFavicon(
          profile, GURL(StringArg(args, "url")),
          base::BindOnce(
              [](int limit, AppReply reply, base::Value image) {
                base::DictValue result;
                result.Set("bytes", false);
                const std::string* uri =
                    image.is_dict() ? image.GetDict().FindString("uri") : nullptr;
                constexpr std::string_view prefix = "data:image/png;base64,";
                if (uri && uri->starts_with(prefix)) {
                  const std::string data = uri->substr(prefix.size());
                  const auto bytes = base::Base64Decode(data);
                  if (bytes && bytes->size() <= static_cast<size_t>(limit)) {
                    result.Set("bytes", true);
                    result.Set("data", data);
                  }
                }
                reply.SendDict(std::move(result));
              },
              *limit, std::move(reply)));
      return;
    }
    if (op == "delete") {
      ProfileManager* manager = g_browser_process->profile_manager();
      const bool allowed = profile->IsRegularProfile() &&
          profile->GetPath() != manager->user_data_dir().Append(ProfileManager::GetInitialProfileDir());
      if (!allowed) {
        base::DictValue result;
        result.Set("deleted", false);
        reply.SendDict(std::move(result));
      } else {
        ProfileDeletion::Start(
            profile, base::BindRepeating([](base::WeakPtr<LinuxAppHost> host, Profile* target) {
              return host && host->ExclusivelyOwnsProfile(target);
            }, weak_factory_.GetWeakPtr()), std::move(reply));
      }
      return;
    }
    reply.SendError("unsupported");
  }

  void DispatchProfileOp(const base::DictValue& args, AppReply reply) {
    const std::string op = StringArg(args, "op");
    const std::string profile = StringArg(args, "profile");
    if (op == "load") {
      if (profile.find('@') != std::string::npos) {
        reply.SendError("regular profile names cannot contain the private marker");
        return;
      }
      ResolveDesktopProfile(
          profile, false,
          base::BindOnce(
              [](std::string name, AppReply reply, Profile* loaded) {
                if (!loaded || loaded->ShutdownStarted()) {
                  reply.SendError("profile not loaded");
                  return;
                }
                base::DictValue result;
                result.Set("profile", name);
                reply.SendDict(std::move(result));
              },
              profile, std::move(reply)));
      return;
    }
    if (op == "clearBrowsingData" || op == "fetchIcon" || op == "delete") {
      ResolveDesktopProfile(
          profile, false,
          base::BindOnce(&LinuxAppHost::RunProfileOperation,
                         weak_factory_.GetWeakPtr(), args.Clone(),
                         std::move(reply)));
      return;
    }
    if (op == "release") {
      ReleaseProfile(profile);
      reply.SendDict(OkDict());
      return;
    }
    if (op == "offTheRecord") {
      if (profile.find('@') != std::string::npos) {
        reply.SendError("a private profile cannot own another private profile");
        return;
      }
      const std::string name = "@" + profile;
      ResolveDesktopProfile(
          name, true,
          base::BindOnce(
              [](std::string name, AppReply reply, Profile* loaded) {
                if (!loaded || loaded->ShutdownStarted() || !loaded->IsOffTheRecord()) {
                  reply.SendError("private profile not loaded");
                  return;
                }
                base::DictValue result;
                result.Set("profile", name);
                reply.SendDict(std::move(result));
              },
              name, std::move(reply)));
      return;
    }
    reply.SendError("unsupported");
  }

  void OpenCopiedTab(const base::DictValue& args,
                     uint64_t parent,
                     AppReply reply) {
    const std::string key = StringArg(args, "key");
    Profile* profile = LoadedDesktopProfile(StringArg(args, "profile"));
    if (!profile || key.empty() || FindTab(key) ||
        !attached_windows_.Contains(parent)) {
      reply.SendError("the tab or window is unavailable");
      return;
    }
    const bool duplicate = StringArg(args, "op") == "duplicateTab";
    content::WebContents* source =
        duplicate ? FindTab(StringArg(args, "source")) : nullptr;
    auto saved = duplicate ? std::nullopt
                           : ardia::tab_restore_internal::UnpackNavigations(
                                 StringArg(args, "state"));
    if (duplicate && (!source || source->GetBrowserContext() != profile)) {
      reply.SendError("the source belongs to another profile");
      return;
    }
    if (!duplicate && !saved) {
      reply.SendValue(base::Value());
      return;
    }
    Browser* browser = NewPage(parent, profile);
    if (!browser) {
      reply.SendError("no browser for this profile");
      return;
    }
    content::WebContents* contents = nullptr;
    {
      base::AutoReset<bool> creating(&creating_tab_, true);
      TabStripModel* model = browser->GetTabStripModel();
      if (duplicate) {
        std::unique_ptr<content::WebContents> copy = source->Clone();
        contents = copy.get();
        if (contents) {
          model->InsertWebContentsAt(model->count(), std::move(copy),
                                    AddTabTypes::ADD_NONE);
        }
      } else {
        contents = chrome::AddRestoredTab(
            browser, saved->entries, model->count(), saved->selected,
            std::string(), std::nullopt, false, false, base::TimeTicks::Now(),
            base::Time::Now(), nullptr, sessions::SerializedUserAgentOverride(),
            {}, false, std::nullopt);
      }
    }
    if (!contents) {
      hosted_.erase(browser);
      browser->GetWindow()->Close();
      reply.SendValue(base::Value());
      return;
    }
    hosted_[browser].owner_key = key;
    tabs_[key] = contents;
    AppTabObserver::Bind(contents, key)->NoteNavigation();
    base::DictValue result;
    result.Set("tab", AppTabObserver::TabIdOf(contents));
    reply.SendDict(std::move(result));
  }

  base::DictValue WaylandView(const base::DictValue& args, uint64_t parent) {
    const auto view = ParseDecimalUint64(StringArg(args, "view"));
    const auto lease = ParseDecimalUint64(StringArg(args, "lease"));
    if (IsRunningOnX11() || !view || !*view || !lease || !*lease) {
      return ErrorDict("bad Wayland attachment");
    }
    const std::string op = StringArg(args, "op");
    Browser* browser = nullptr;
    for (const auto& [candidate, hosted] : hosted_) {
      if (linux_app::WaylandPageOf(candidate) == *view) {
        browser = candidate;
        break;
      }
    }
    if (!browser) {
      return op == "detach" ? OkDict() : ErrorDict("the page closed");
    }
    auto& hosted = hosted_.at(browser);
    if (op == "detach") {
      if (hosted.parent == parent && hosted.wayland_lease == *lease) {
        linux_app::HideWaylandPage(browser);
        hosted.wayland_lease = 0;
        hosted.wayland_visible = false;
        hosted.app_owned_placement = false;
      }
      return OkDict();
    }
    if (!attached_windows_.Contains(parent) || hosted.parent != parent ||
        DesktopProfileDeleting(hosted.profile)) {
      return ErrorDict("the page owner is unavailable");
    }
    if (op == "attach") {
      if ((hosted.wayland_lease && hosted.wayland_lease != *lease) ||
          !linux_app::ClaimWaylandPage(browser)) {
        return ErrorDict("the page is already attached");
      }
      hosted.wayland_lease = *lease;
      hosted.app_owned_placement = true;
      return OkDict();
    }
    if (hosted.wayland_lease != *lease) {
      return ErrorDict("stale Wayland attachment");
    }
    if (op == "hide") {
      linux_app::HideWaylandPage(browser);
      hosted.wayland_visible = false;
      return OkDict();
    }
    if (op == "place") {
      if (hosted.shown.empty()) {
        return ErrorDict("the Wayland page is hidden");
      }
      const auto x = OptionalIntArg(args, "x");
      const auto y = OptionalIntArg(args, "y");
      const auto width = OptionalIntArg(args, "width");
      const auto height = OptionalIntArg(args, "height");
      const double scale = args.FindDouble("scale").value_or(0.0);
      const auto above = ParseDecimalUint64(StringArg(args, "above"));
      Browser* sibling = nullptr;
      if (!above) {
        return ErrorDict("invalid Wayland stacking target");
      }
      if (*above) {
        for (const auto& [candidate, placed] : hosted_) {
          if (linux_app::WaylandPageOf(candidate) == *above &&
              placed.parent == parent && placed.wayland_lease && placed.wayland_visible) {
            sibling = candidate;
            break;
          }
        }
        if (!sibling || sibling == browser) {
          return ErrorDict("invalid Wayland stacking target");
        }
      }
      if (!x || !y || !width || !height || *width <= 0 || *height <= 0 ||
          *width > 32767 || *height > 32767 || !std::isfinite(scale) || scale <= 0.0 || scale > 16.0 ||
          *width * scale > 32767.0 || *height * scale > 32767.0) {
        return ErrorDict("invalid Wayland placement");
      }
      const bool placed = linux_app::PlaceWaylandPage(
          browser, parent, gfx::Rect(*x, *y, *width, *height),
          static_cast<float>(scale), sibling);
      auto current = hosted_.find(browser);
      if (current == hosted_.end() || current->second.wayland_lease != *lease ||
          current->second.parent != parent) {
        return ErrorDict("the page closed while placing it");
      }
      if (!placed) {
        linux_app::HideWaylandPage(browser);
        current->second.wayland_visible = false;
        return ErrorDict("could not place the Wayland page");
      }
      current->second.wayland_visible = true;
      return OkDict();
    }
    return ErrorDict("unsupported Wayland view operation");
  }

  AppExtensionSurface* ExtensionSurface(content::WebContents* contents) const {
    if (!contents) return nullptr;
    for (const auto& [key, surface] : extension_surfaces_) {
      if (surface->contents() == contents) return surface.get();
    }
    return nullptr;
  }

  uint32_t NativePageWindow(content::WebContents* contents) const {
    if (auto* surface = ExtensionSurface(contents)) return surface->window();
    return X11WindowOf(BrowserOf(contents));
  }

  void FailExtensionPopup(Browser* browser) {
    auto found = pending_extension_popups_.find(browser);
    if (found == pending_extension_popups_.end()) return;
    ShowPopupCallback callback = std::move(found->second.callback);
    pending_extension_popups_.erase(found);
    if (callback) base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(std::move(callback), nullptr));
  }

  std::optional<bool> ExtensionPopup(BrowserWindowInterface& owner, const extensions::Extension& extension,
                                      ShowPopupCallback& callback, std::string* error) {
    auto* browser = static_cast<Browser*>(&owner);
    if (!hosted_.contains(browser)) return std::nullopt;
    content::WebContents* contents = browser->GetTabStripModel()->GetActiveWebContents();
    auto* observer = contents ? AppTabObserver::FromWebContents(contents) : nullptr;
    const uint64_t parent = contents ? ParentOf(contents) : 0;
    if (!observer || observer->key().empty() || !parent || !contents->GetPrimaryMainFrame() ||
        !PageOfWidget(contents->GetRenderWidgetHostView() ? contents->GetRenderWidgetHostView()->GetRenderWidgetHost() : nullptr) ||
        DesktopProfileDeleting(browser->GetProfile()) ||
        (browser->GetProfile()->IsOffTheRecord() && !extensions::util::IsIncognitoEnabled(extension.id(), browser->GetProfile()))) {
      *error = "the popup has no active Ardia page in this profile";
      return false;
    }
    FailExtensionPopup(browser);
    const uint64_t serial = ++extension_popup_serial_;
    pending_extension_popups_.emplace(browser, PendingExtensionPopup{extension.id(), parent,
        contents->GetPrimaryMainFrame()->GetWeakDocumentPtr(), std::move(callback), serial});
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(FROM_HERE,
        base::BindOnce([](base::WeakPtr<LinuxAppHost> host, Browser* browser, uint64_t serial) {
          if (!host) return;
          auto found = host->pending_extension_popups_.find(browser);
          if (found != host->pending_extension_popups_.end() && found->second.serial == serial) host->FailExtensionPopup(browser);
        }, weak_factory_.GetWeakPtr(), browser, serial), base::Seconds(10));
    base::DictValue event;
    event.Set("event", "extensionActionPopup");
    event.Set("key", observer->key());
    event.Set("windowHandle", FormatDecimalUint64(parent));
    event.Set("popup", base::DictValue().Set("extensionId", extension.id()));
    Emit("bridge", std::move(event));
    return true;
  }

  bool ExtensionSidePanel(BrowserWindowInterface* browser, content::WebContents* contents,
                           const extensions::ExtensionId& extension, bool open) {
    if (!contents && browser && browser->GetActiveTabInterface()) contents = browser->GetActiveTabInterface()->GetContents();
    auto* observer = contents ? AppTabObserver::FromWebContents(contents) : nullptr;
    const uint64_t parent = contents ? ParentOf(contents) : 0;
    if (!observer || observer->key().empty() || !parent || FindTab(observer->key()) != contents) return false;
    if (open && !ardia::LinuxExtensionSidePanelUrl(contents, extension)) return false;
    base::DictValue event;
    event.Set("event", "extensionSidePanel");
    event.Set("key", observer->key());
    event.Set("windowHandle", FormatDecimalUint64(parent));
    event.Set("panel", base::DictValue().Set("extensionId", extension).Set("open", open));
    Emit("bridge", std::move(event));
    return true;
  }

  void ExtensionSurfaceEvent(std::string key, uint64_t serial, base::DictValue data) {
    auto found = extension_surfaces_.find(key);
    if (found == extension_surfaces_.end() || found->second->serial() != serial) return;
    const std::string type = StringArg(data, "type");
    if (type == "windowClose") {
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
          base::BindOnce(&LinuxAppHost::CloseExtensionSurfaceIfCurrent, weak_factory_.GetWeakPtr(), std::move(key), serial));
      return;
    }
    content::WebContents* contents = FindTab(key);
    if (!contents) return;
    if (type == "preferredSize") {
      const base::DictValue* size = data.FindDict("value");
      if (!size) return;
      base::DictValue event;
      event.Set("event", "preferredSize");
      event.Set("key", key);
      event.Set("windowHandle", FormatDecimalUint64(ParentOf(contents)));
      event.Set("width", size->FindDouble("width").value_or(0));
      event.Set("height", size->FindDouble("height").value_or(0));
      Emit("bridge", std::move(event));
    }
  }

  void CloseExtensionSurfaceIfCurrent(const std::string& key, uint64_t serial) {
    auto found = extension_surfaces_.find(key);
    if (found != extension_surfaces_.end() && found->second->serial() == serial) CloseExtensionSurface(key);
  }

  void CloseExtensionSurface(const std::string& key) {
    auto found = extension_surfaces_.find(key);
    if (found == extension_surfaces_.end()) return;
    auto surface = std::move(found->second);
    extension_surfaces_.erase(found);
    Browser* browser = surface->browser();
    surface.reset();
    tabs_.erase(key);
    if (browser && hosted_.contains(browser) && browser->GetTabStripModel()->empty()) browser->GetWindow()->Close();
  }

  void OpenExtensionView(const base::DictValue& args, uint64_t parent, AppReply reply) {
    const std::string key = StringArg(args, "key");
    const std::string kind = StringArg(args, "kind");
    const std::string url = StringArg(args, "url");
    Profile* profile = LoadedDesktopProfile(StringArg(args, "profile"));
    if (key.empty() || FindTab(key) || extension_surfaces_.contains(key) || !profile ||
        DesktopProfileDeleting(profile) || !attached_windows_.Contains(parent) ||
        (kind != "popup" && kind != "sidePanel")) {
      reply.SendError("invalid extension view target");
      return;
    }
    size_t count = 0;
    for (const auto& [owned_key, surface] : extension_surfaces_) if (surface->parent() == parent) ++count;
    if (count >= ardia::linux_extensions::kMaxSurfacesPerWindow) {
      reply.SendError("too many extension views in this window");
      return;
    }
    Browser* browser = nullptr;
    const std::string source = StringArg(args, "source");
    if (!source.empty()) {
      auto* page = FindTab(source);
      browser = page ? BrowserOf(page) : nullptr;
      auto found = hosted_.find(browser);
      if (!browser || found == hosted_.end() || found->second.parent != parent ||
          found->second.profile != profile || found->second.shown != source) {
        reply.SendError("the extension source page is unavailable");
        return;
      }
    }
    ShowPopupCallback shown;
    const uint64_t serial = ++extension_surface_serial_;
    const GURL target(url);
    for (auto it = pending_extension_popups_.begin(); it != pending_extension_popups_.end(); ++it) {
      if (browser && it->first != browser) continue;
      auto* frame = it->second.document.AsRenderFrameHostIfValid();
      if (kind == "popup" && it->second.parent == parent && it->second.extension == target.GetHost() && !frame) {
        Browser* stale = it->first;
        FailExtensionPopup(stale);
        reply.SendError("the extension popup source document changed");
        return;
      }
      if (kind == "popup" && frame && it->second.parent == parent && it->second.extension == target.GetHost() &&
          Profile::FromBrowserContext(frame->GetBrowserContext()) == profile) {
        browser = it->first;
        auto pending = std::move(it->second);
        pending_extension_popups_.erase(it);
        shown = base::BindOnce([](base::WeakPtr<LinuxAppHost> host, uint64_t parent, std::string key, uint64_t serial,
                                  content::WeakDocumentPtr source, ShowPopupCallback done,
                                  extensions::ExtensionHost* popup) {
          auto* frame = source.AsRenderFrameHostIfValid();
          const bool current = host && frame && frame->GetPage().IsPrimary() &&
                               host->attached_windows_.Contains(parent);
          if (!current && host) {
            base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
                base::BindOnce(&LinuxAppHost::CloseExtensionSurfaceIfCurrent, host, key, serial));
          }
          if (done) std::move(done).Run(current ? popup : nullptr);
        }, weak_factory_.GetWeakPtr(), parent, key, serial, pending.document, std::move(pending.callback));
        break;
      }
    }
    if (!browser) {
      for (const auto& [candidate, hosted] : hosted_) {
        if (hosted.parent == parent && hosted.profile == profile && !hosted.shown.empty()) { browser = candidate; break; }
      }
    }
    if (!browser) browser = NewPage(parent, profile);
    if (!browser) {
      if (shown) std::move(shown).Run(nullptr);
      reply.SendError("the extension context window is unavailable");
      return;
    }
    base::DictValue request;
    request.Set("kind", kind);
    request.Set("url", url);
    request.Set("profile", StringArg(args, "profile"));
    auto surface = std::make_unique<AppExtensionSurface>(browser, parent, serial,
        base::BindRepeating(&LinuxAppHost::ExtensionSurfaceEvent, weak_factory_.GetWeakPtr(), key, serial));
    if (!surface->Init(request, profile, std::move(shown))) {
      reply.SendError("the extension could not be hosted in this profile");
      if (browser->GetTabStripModel()->empty()) browser->GetWindow()->Close();
      return;
    }
    auto* contents = surface->contents();
    extension_surfaces_[key] = std::move(surface);
    tabs_[key] = contents;
    AppTabObserver::Bind(contents, key)->NoteNavigation();
    base::DictValue result;
    result.Set("tab", AppTabObserver::TabIdOf(contents));
    reply.SendDict(std::move(result));
  }

  void DispatchWindowOp(const base::DictValue& args,
                        uint64_t window_handle,
                        AppReply reply) {
    const std::string op = StringArg(args, "op");
    if (op == "openExtensionView") {
      OpenExtensionView(args, window_handle, std::move(reply));
      return;
    }
    if (op == "duplicateTab" || op == "restoreTab") {
      OpenCopiedTab(args, window_handle, std::move(reply));
      return;
    }
    if (op == "close") {
      DetachWindow(window_handle);
      reply.SendDict(OkDict());
      return;
    }
    reply.SendError("unsupported");
  }

  void DispatchHostCall(std::string_view verb,
                        base::DictValue args,
                        uint64_t window_handle,
                        AppReply reply) {
    if (verb == "view.wayland") {
      reply.SendDict(WaylandView(args, window_handle));
      return;
    }
    if (verb == "tab.create") {
      CreateTab(std::move(args), window_handle, std::move(reply));
      return;
    }
    if (verb == "tab.show") {
      reply.SendDict(ShowTab(args, window_handle));
      return;
    }
    if (verb == "tab.close") {
      reply.SendDict(CloseTab(args));
      return;
    }
    if (verb == "tab.discard") {
      reply.SendDict(DiscardOffer(args));
      return;
    }
    if (verb == "tab.offerHeard") {
      if (content::WebContents* contents = FindOffered(StringArg(args, "adopt"))) {
        if (auto found = offers_.find(AppTabObserver::TabIdOf(contents));
            found != offers_.end()) {
          found->second.heard = true;
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "tab.call") {
      DispatchTabCall(args, std::move(reply));
      return;
    }
    if (verb == "tabs.list") {
      reply.SendDict(ListTabs());
      return;
    }
    if (verb == "keyboard.page") {
      base::DictValue result = OkDict();
      result.Set("key", KeyboardPage());
      reply.SendDict(std::move(result));
      return;
    }
    if (verb == "keyboard.forget") {
      keyboard_wanted_.erase(window_handle);
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "host.info") {
      reply.SendDict(HostInfo());
      return;
    }
    if (verb == "profile.release") {
      ReleaseProfile(StringArg(args, "profile"));
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "app.quit") {
      reply.SendDict(OkDict());
      CommitQuit();
      return;
    }
    if (verb == "tab.op") {
      DispatchTabOp(args, std::move(reply));
      return;
    }
    if (verb == "engine.op") {
      DispatchEngineOp(args, std::move(reply));
      return;
    }
    if (verb == "profile.op") {
      DispatchProfileOp(args, std::move(reply));
      return;
    }
    if (verb == "window.op") {
      DispatchWindowOp(args, window_handle, std::move(reply));
      return;
    }
    reply.SendError("unsupported");
  }

  void ExpireOffer(int tab_id) {
    auto found = offers_.find(tab_id);
    if (found == offers_.end() || found->second.heard) {
      return;
    }
    base::WeakPtr<content::WebContents> contents = found->second.contents;
    offers_.erase(found);
    if (contents) {
      CloseOffered(contents.get());
    }
  }

  void NoteOpenedTab(Browser* browser,
                     TabStripModel* model,
                     content::WebContents* contents,
                     int index,
                     bool foreground) {
    const int tab_id = AppTabObserver::TabIdOf(contents);
    uint64_t parent = 0;
    if (auto found = hosted_.find(browser); found != hosted_.end()) {
      parent = found->second.parent;
    }
    offers_[tab_id] = {contents->GetWeakPtr(), parent, false};
    if (ui_task_runner_) {
      ui_task_runner_->PostDelayedTask(
          FROM_HERE,
          base::BindOnce(&LinuxAppHost::ExpireOffer, weak_factory_.GetWeakPtr(),
                         tab_id),
          kOfferDeadline);
    }
    base::DictValue payload;
    payload.Set("adopt", kOfferedPrefix + base::NumberToString(tab_id));
    payload.Set("url", contents->GetVisibleURL().spec());
    payload.Set("foreground", foreground);
    payload.Set("window", foreign_.contains(browser));
    payload.Set("profile", DesktopNameOfProfile(browser->GetProfile()));
    std::string opener_key;
    content::WebContents* opener = nullptr;
    if (tabs::TabInterface* opener_tab = model->GetOpenerOfTabAt(index)) {
      opener = opener_tab->GetContents();
    }
    if (!opener) {
      opener = contents->GetFirstWebContentsInLiveOriginalOpenerChain();
    }
    if (opener) {
      if (AppTabObserver* observer = AppTabObserver::FromWebContents(opener)) {
        opener_key = observer->key();
      }
    }
    payload.Set("opener", opener_key);
    payload.Set("parent", FormatDecimalUint64(parent));
    payload.Set("fromClick", false);
    Emit("tab.opened", std::move(payload));
  }

  void ReplaceTabContents(Browser* browser,
                          content::WebContents* old_contents,
                          content::WebContents* new_contents) {
    if (!old_contents || !new_contents || old_contents == new_contents) {
      return;
    }
    const int old_id = AppTabObserver::TabIdOf(old_contents);
    const int new_id = AppTabObserver::TabIdOf(new_contents);
    if (auto offer = offers_.find(old_id); offer != offers_.end()) {
      Offer updated = offer->second;
      updated.contents = new_contents->GetWeakPtr();
      offers_.erase(offer);
      offers_[new_id] = std::move(updated);
    }
    AppTabObserver* old_observer = AppTabObserver::FromWebContents(old_contents);
    if (!old_observer || old_observer->key().empty()) {
      return;
    }
    const std::string key = old_observer->key();
    const bool was_closed_by_host = old_observer->closed_by_host();
    old_observer->ReleaseKey();
    tabs_[key] = new_contents;
    AppTabObserver* new_observer = AppTabObserver::Bind(new_contents, key);
    if (was_closed_by_host) {
      new_observer->set_closed_by_host();
    }
    if (auto found = hosted_.find(browser);
        found != hosted_.end() && found->second.shown == key) {
      performance_manager::PageLiveStateDecorator::SetIsActiveTab(new_contents,
                                                                  true);
      NoteTabInShownSlot(new_contents);
      NoteTabShownByHost(new_contents, true);
    }
    if (new_contents->WasDiscarded()) {
      new_observer->NotifyDiscardedIfNeeded();
    }
    new_observer->NoteNavigation();
  }

  void OnTabStripModelChanged(TabStripModel* tab_strip_model,
                              const TabStripModelChange& change,
                              const TabStripSelectionChange& selection) override {
    Browser* browser = OwnerOf(tab_strip_model);
    if (!browser) {
      return;
    }
    if (change.type() == TabStripModelChange::kReplaced) {
      const auto* replace = change.GetReplace();
      ReplaceTabContents(browser, replace->old_contents, replace->new_contents);
      return;
    }
    if (change.type() == TabStripModelChange::kInserted) {
      if (creating_tab_ || moving_tab_) {
        return;
      }
      for (const auto& inserted : change.GetInsert()->contents) {
        content::WebContents* contents = inserted.contents;
        AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
        if (observer && (!observer->key().empty() || observer->closed_by_host())) {
          continue;
        }
        NoteOpenedTab(browser, tab_strip_model, contents, inserted.index,
                      selection.new_contents == contents);
      }
      return;
    }
    if (change.type() == TabStripModelChange::kRemoved) {
      for (const auto& removed : change.GetRemove()->contents) {
        if (removed.remove_reason != TabRemovedReason::kDeleted) {
          continue;
        }
        offers_.erase(AppTabObserver::TabIdOf(removed.contents));
        AppTabObserver* observer =
            AppTabObserver::FromWebContents(removed.contents);
        if (!observer || observer->key().empty()) {
          continue;
        }
        const std::string key = observer->key();
        const bool closed_by_host =
            observer->closed_by_host() ||
            closing_tab_by_host_ == removed.contents;
        if (auto found = hosted_.find(browser);
            found != hosted_.end() && found->second.shown == key) {
          HidePage(browser, found->second, false);
        }
        if (!closed_by_host) {
          base::DictValue data;
          if (DesktopProfileDeleting(Profile::FromBrowserContext(removed.contents->GetBrowserContext()))) {
            data.Set("profileDeletion", true);
          }
          observer->Send("windowClose", std::move(data));
        }
        observer->set_closed_by_host();
        observer->ReleaseKey();
        auto tab = tabs_.find(key);
        if (tab != tabs_.end() && tab->second == removed.contents) {
          tabs_.erase(tab);
        }
      }
    }
  }

  void DevToolsChanged(content::WebContents* contents) {
    auto* observer = contents ? AppTabObserver::FromWebContents(contents) : nullptr;
    const uint64_t parent = contents ? ParentOf(contents) : 0;
    if (!observer || observer->key().empty() || FindTab(observer->key()) != contents || !parent) return;
    base::DictValue data;
    data.Set("event", "devToolsChanged");
    data.Set("key", observer->key());
    data.Set("windowHandle", FormatDecimalUint64(parent));
    data.Set("open", DevToolsWindow::GetInstanceForInspectedWebContents(contents) != nullptr);
    Emit("bridge", std::move(data));
  }

  void OnEnterPictureInPicture() override {
    auto* manager = PictureInPictureWindowManager::GetInstance();
    content::WebContents* contents = manager->GetWebContents();
    auto* observer = contents ? AppTabObserver::FromWebContents(contents) : nullptr;
    if (!observer || observer->key().empty() || FindTab(observer->key()) != contents || !observer->media() ||
        !contents->GetPrimaryMainFrame()) return;
    pip_source_ = contents->GetWeakPtr();
    pip_document_ = contents->GetPrimaryMainFrame()->GetWeakDocumentPtr();
    observer->media()->NotePictureInPicture(true, manager->GetChildWebContents() ? "document" : "video",
                                           contents->GetVisibility() != content::Visibility::VISIBLE);
  }

  void OnExitPictureInPicture() override {
    auto* frame = pip_document_.AsRenderFrameHostIfValid();
    auto* observer = pip_source_ ? AppTabObserver::FromWebContents(pip_source_.get()) : nullptr;
    if (frame && frame->GetPage().IsPrimary() && observer && observer->media() &&
        FindTab(observer->key()) == pip_source_.get()) {
      observer->media()->NotePictureInPicture(false, "video", false);
    }
    pip_source_ = nullptr;
    pip_document_ = {};
  }

  void OnBrowserCreated(BrowserWindowInterface* browser) override {
    if (browser->GetType() == BrowserWindowInterface::TYPE_POPUP) {
      popup_browsers_.insert(static_cast<Browser*>(browser));
      return;
    }
    if (creating_browser_ ||
        browser->GetType() != BrowserWindowInterface::TYPE_NORMAL) {
      return;
    }
    Browser* foreign = static_cast<Browser*>(browser);
    foreign_.insert(foreign);
    foreign->GetTabStripModel()->AddObserver(this);
    ParkBrowser(foreign);
  }

  void OnBrowserClosed(BrowserWindowInterface* browser) override {
    Browser* closed = static_cast<Browser*>(browser);
    hosted_.erase(closed);
    FailExtensionPopup(closed);
    std::vector<std::string> closing_extensions;
    for (const auto& [key, surface] : extension_surfaces_) if (surface->ForBrowser(closed)) closing_extensions.push_back(key);
    for (const auto& key : closing_extensions) CloseExtensionSurface(key);
    foreign_.erase(closed);
    popup_browsers_.erase(closed);
  }

  void* library_handle_ = nullptr;
  ArdiaAppStopFunction stop_fn_ = nullptr;
  ArdiaAppStartFailureTextFunction failure_text_fn_ = nullptr;
  ArdiaEngineEventSink event_sink_ = nullptr;
  void* event_sink_context_ = nullptr;
  ArdiaEngineAsk question_handler_ = nullptr;
  void* question_handler_context_ = nullptr;
  ArdiaEngineTask display_dispatch_ = nullptr;
  void* display_dispatch_context_ = nullptr;
  bool negotiated_v2_ = false;
  bool scroll_observer_ = false;
  bool ask_before_terminating_ = false;
  bool quit_committed_ = false;
  bool library_stopped_ = false;
  bool creating_browser_ = false;
  bool creating_tab_ = false;
  bool moving_tab_ = false;
  raw_ptr<content::WebContents> closing_tab_by_host_ = nullptr;
  uint64_t terminate_attempt_ = 0;
  std::optional<uint64_t> pending_terminate_attempt_;
  base::RepeatingTimer terminate_check_timer_;
  base::CallbackListSubscription closing_all_browsers_subscription_;

  std::unique_ptr<ScopedKeepAlive> keep_alive_;
  scoped_refptr<base::SingleThreadTaskRunner> ui_task_runner_;
  LinuxDisplayInfo display_info_;
  std::unique_ptr<ardia::desktop_capture::Service> capture_;
  base::WeakPtr<content::WebContents> pip_source_;
  content::WeakDocumentPtr pip_document_;
  base::ScopedObservation<PictureInPictureWindowManager, PictureInPictureWindowManager::Observer>
      pip_observation_{this};
  LinuxFdWatchRegistry fd_watches_;
  AttachedWindows attached_windows_;
  std::map<Browser*, HostedBrowser> hosted_;
  std::set<Browser*> foreign_;
  std::set<Browser*> popup_browsers_;
  std::map<std::string, raw_ptr<content::WebContents>> tabs_;
  std::map<int, Offer> offers_;
  std::map<std::string, std::unique_ptr<AppExtensionSurface>> extension_surfaces_;
  std::map<Browser*, PendingExtensionPopup> pending_extension_popups_;
  uint64_t extension_popup_serial_ = 0;
  uint64_t extension_surface_serial_ = 0;
  std::map<uint64_t, std::string> keyboard_wanted_;
  base::ScopedObservation<GlobalBrowserCollection, BrowserCollectionObserver>
      browser_observation_{this};
  base::WeakPtrFactory<LinuxAppHost> weak_factory_{this};
};

LinuxAppHost& TheHost() {
  static base::NoDestructor<LinuxAppHost> host;
  return *host;
}

int NextCommittedDocument() {
  static int count = 0;
  if (count < std::numeric_limits<int>::max()) ++count;
  return count;
}

AppTabObserver::AppTabObserver(content::WebContents* contents)
    : content::WebContentsObserver(contents),
      content::WebContentsUserData<AppTabObserver>(*contents),
      discarded_(contents->WasDiscarded()),
      document_count_(contents->GetLastCommittedURL().is_empty() ? 0 : NextCommittedDocument()) {}

AppTabObserver::~AppTabObserver() = default;

AppTabObserver* AppTabObserver::Bind(content::WebContents* contents,
                                     std::string key) {
  CreateForWebContents(contents);
  AppTabObserver* observer = FromWebContents(contents);
  observer->key_ = std::move(key);
  observer->ObserveHelpers();
  return observer;
}

int AppTabObserver::TabIdOf(content::WebContents* contents) {
  return sessions::SessionTabHelper::IdForTab(contents).id();
}

void AppTabObserver::WatchOpeningBlank(int64_t navigation_id) {
  opening_navigation_id_ = navigation_id;
  content::NavigationController& controller = web_contents()->GetController();
  content::NavigationEntry* committed = controller.GetLastCommittedEntry();
  if (!navigation_id && controller.GetEntryCount() == 1 && committed &&
      !committed->IsInitialEntry() && committed->GetURL().IsAboutBlank()) {
    opening_entry_id_ = committed->GetUniqueID();
  }
}

bool AppTabObserver::OnlyShowedOpeningBlank() const {
  content::NavigationController& controller = web_contents()->GetController();
  content::NavigationEntry* committed = controller.GetLastCommittedEntry();
  return controller.GetEntryCount() == 1 && committed && opening_entry_id_ &&
         committed->GetUniqueID() == opening_entry_id_;
}

void AppTabObserver::Send(std::string_view name, base::DictValue data) {
  if (key_.empty()) {
    return;
  }
  base::DictValue payload;
  payload.Set("key", key_);
  payload.Set("name", name);
  payload.Set("data", std::move(data));
  TheHost().Emit("tab", std::move(payload));
}

void AppTabObserver::NoteNavigation() {
  if (navigation_pending_) {
    return;
  }
  navigation_pending_ = true;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&AppTabObserver::SendNavigation,
                                weak_factory_.GetWeakPtr()));
}

void AppTabObserver::NotifyDiscardedIfNeeded() {
  if (!web_contents() || !web_contents()->WasDiscarded()) {
    return;
  }
  discarded_ = true;
  base::DictValue data;
  data.Set("url", web_contents()->GetVisibleURL().spec());
  Send("discarded", std::move(data));
}

void AppTabObserver::SendNavigation() {
  navigation_pending_ = false;
  content::WebContents* contents = web_contents();
  if (!contents) {
    return;
  }
  content::NavigationController& controller = contents->GetController();
  const bool no_page = left_by_download_ && !contents->IsLoading();
  base::DictValue data;
  data.Set("url", no_page ? std::string() : contents->GetVisibleURL().spec());
  data.Set("title",
           no_page ? std::string() : base::UTF16ToUTF8(contents->GetTitle()));
  data.Set("canGoBack", controller.CanGoBack());
  data.Set("canGoForward", controller.CanGoForward());
  data.Set("isLoading", contents->ShouldShowLoadingUI());
  data.Set("committedUrl", contents->GetLastCommittedURL().spec());
  data.Set("documentCount", document_count_);
  auto* frame = contents->GetPrimaryMainFrame();
  const auto origin = frame ? frame->GetLastCommittedOrigin() : url::Origin();
  data.Set("committedOrigin", origin.opaque() ? base::Value() : base::Value(origin.Serialize()));
  if (http_status_) {
    data.Set("httpStatus", http_status_);
  }
  if (std::optional<SkColor> color = contents->GetThemeColor()) {
    data.Set("themeColor",
             base::StringPrintf("#%02x%02x%02x", SkColorGetR(*color),
                                SkColorGetG(*color), SkColorGetB(*color)));
    data.Set("themeColorSource", "meta");
  } else {
    data.Set("themeColor", base::Value());
    data.Set("themeColorSource", base::Value());
  }
  Send("navigation", std::move(data));
  if (media_) media_->ReconcileDocumentMedia();
}

void AppTabObserver::SendZoom(bool user) {
  if (!web_contents()) {
    return;
  }
  const double zoom_factor = blink::ZoomLevelToZoomFactor(
      zoom::ZoomController::GetZoomLevelForWebContents(web_contents()));
  base::DictValue data;
  data.Set("zoom", std::round(zoom_factor * 100.0) / 100.0);
  data.Set("host", std::string(web_contents()->GetVisibleURL().host()));
  data.Set("isDefault", std::fabs(zoom_factor - 1.0) < 0.001);
  data.Set("pinchScale",
           pinch_scale_ > 0.0 ? std::min<double>(pinch_scale_, 100.0) : 1.0);
  data.Set("user", user);
  Send("zoom", std::move(data));
}

void AppTabObserver::ObserveHelpers() {
  content::WebContents* contents = web_contents();
  if (!contents) {
    return;
  }
  if (!page_channel_attached_) {
    LinuxPageChannelHooks hooks;
    hooks.raw = base::BindRepeating(
        [](base::WeakPtr<AppTabObserver> observer, content::RenderFrameHost& frame,
           const std::string& kind, const std::string& json) {
          if (!observer || observer->key().empty()) return false;
          const uint64_t parent = TheHost().ParentOf(observer->web_contents());
          if (!parent) return false;
          base::DictValue event;
          event.Set("event", "pageMessage");
          event.Set("key", observer->key());
          event.Set("windowHandle", FormatDecimalUint64(parent));
          event.Set("kind", kind);
          event.Set("json", json);
          event.Set("frame", LinuxPageChannel::FrameId(&frame));
          event.Set("main", frame.IsInPrimaryMainFrame());
          event.Set("origin", frame.GetLastCommittedOrigin().Serialize());
          TheHost().Emit("bridge", std::move(event));
          return true;
        }, weak_factory_.GetWeakPtr());
    LinuxPageChannel::GetOrCreate(contents)->Attach(std::move(hooks));
    page_channel_attached_ = true;
  }
  if (!media_) {
    media_ = std::make_unique<LinuxPageMedia>(contents, base::BindRepeating(
        [](base::WeakPtr<AppTabObserver> observer, std::string name, base::DictValue data) {
          if (!observer || observer->key().empty() || !observer->web_contents()) return;
          if (name == "media") {
            data.Set("audible", observer->web_contents()->IsCurrentlyAudible());
            data.Set("playing", observer->media() && observer->media()->SessionPlaying());
          }
          observer->Send(name, std::move(data));
        }, weak_factory_.GetWeakPtr()));
  }
  if (!favicon_observation_.IsObserving()) {
    if (auto* driver = favicon::ContentFaviconDriver::FromWebContents(contents)) {
      favicon_observation_.Observe(driver);
    }
  }
  if (!find_helper_) {
    find_helper_ = find_in_page::FindTabHelper::FromWebContents(contents);
    if (find_helper_) {
      find_helper_->AddObserver(this);
    }
  }
  if (!zoom_) {
    zoom_ = zoom::ZoomController::FromWebContents(contents);
    if (zoom_) {
      zoom_->AddObserver(this);
    }
  }
  if (!LivePopups()) {
    if (auto* popups =
            blocked_content::PopupBlockerTabHelper::FromWebContents(contents)) {
      popups->manager()->AddObserver(this);
      popups_ = popups;
    }
  }
  if (!audible_subscription_) {
    if (auto* helper = RecentlyAudibleHelper::FromWebContents(contents)) {
      audible_subscription_ = helper->RegisterRecentlyAudibleChangedCallback(
          base::BindRepeating(&AppTabObserver::OnRecentlyAudibleChanged,
                              base::Unretained(this)));
    }
  }
}

blocked_content::PopupBlockerTabHelper* AppTabObserver::LivePopups() {
  if (popups_ && (!web_contents() ||
                  popups_ != blocked_content::PopupBlockerTabHelper::FromWebContents(
                                 web_contents()))) {
    popups_ = nullptr;
  }
  return popups_;
}

void AppTabObserver::CheckSecurity() {
  if (key_.empty() || !web_contents()) {
    return;
  }
  base::DictValue info = SecurityInfoFor(web_contents());
  std::string json = SerializeJson(info);
  if (json == last_security_json_) {
    return;
  }
  last_security_json_ = std::move(json);
  Send("security", std::move(info));
}

void AppTabObserver::OnRecentlyAudibleChanged(bool) {
  Send("media", MediaStateFor(web_contents()));
}

void AppTabObserver::SendBlockedPopup(int32_t popup_id, base::DictValue popup) {
  auto* popups = LivePopups();
  if (!popups || !popups->GetBlockedPopupRequests().contains(popup_id)) {
    return;
  }
  Send("popupBlocked", std::move(popup));
}

void AppTabObserver::DidStartNavigation(content::NavigationHandle* handle) {
  if (!handle->IsInPrimaryMainFrame()) {
    return;
  }
  if (discarded_ && !web_contents()->WasDiscarded()) {
    discarded_ = false;
    Send("ready", base::DictValue());
  }
  left_by_download_ = false;
  NoteNavigation();
}

void AppTabObserver::DidFinishNavigation(content::NavigationHandle* handle) {
  ObserveHelpers();
  if (!handle->IsInPrimaryMainFrame()) {
    return;
  }
  if (handle->IsDownload()) {
    base::DictValue data;
    data.Set("url", handle->GetURL().spec());
    data.Set("committedUrl", web_contents()->GetLastCommittedURL().spec());
    data.Set("skipped", false);
    Send("downloadNavigation", std::move(data));
  }
  if (handle->HasCommitted() && !handle->IsSameDocument()) {
    TheHost().ResetPageInput(web_contents());
    TheHost().CloseSourcePopups(web_contents());
    document_count_ = NextCommittedDocument();
    const net::HttpResponseHeaders* headers = handle->GetResponseHeaders();
    http_status_ = headers ? headers->response_code() : 0;
  }
  if (opening_navigation_id_ &&
      handle->GetNavigationId() == opening_navigation_id_) {
    content::NavigationEntry* entry = handle->GetNavigationEntry();
    if (handle->HasCommitted() && entry && entry->GetURL().IsAboutBlank()) {
      opening_entry_id_ = entry->GetUniqueID();
    }
    opening_navigation_id_ = 0;
  }
  if (handle->HasCommitted() && handle->IsErrorPage()) {
    base::DictValue data;
    data.Set("url", handle->GetURL().spec());
    data.Set("code", static_cast<int>(handle->GetNetErrorCode()));
    data.Set("text", net::ErrorToShortString(handle->GetNetErrorCode()));
    Send("loadError", std::move(data));
  }
  left_by_download_ =
      handle->IsDownload() && web_contents()->GetLastCommittedURL().is_empty();
  if (handle->HasCommitted()) {
    CheckSecurity();
  }
  NoteNavigation();
}

void AppTabObserver::DidStartLoading() {
  ObserveHelpers();
  NoteNavigation();
}

void AppTabObserver::DidStopLoading() {
  CheckSecurity();
  NoteNavigation();
}

void AppTabObserver::LoadProgressChanged(double progress) {
  base::DictValue data;
  data.Set("progress", progress);
  Send("progress", std::move(data));
}

void AppTabObserver::TitleWasSet(content::NavigationEntry*) {
  NoteNavigation();
}

void AppTabObserver::DidChangeThemeColor() {
  NoteNavigation();
}

void AppTabObserver::DidChangeVisibleSecurityState() {
  CheckSecurity();
}

void AppTabObserver::NavigationListPruned(const content::PrunedDetails&) {
  NoteNavigation();
}

void AppTabObserver::NavigationEntriesDeleted() {
  NoteNavigation();
}

void AppTabObserver::DidUpdateAudioMutingState(bool) {
  Send("media", MediaStateFor(web_contents()));
}

void AppTabObserver::OnWebContentsFocused(content::RenderWidgetHost*) {
  Send("focus", base::DictValue());
}

void AppTabObserver::PrimaryMainFrameRenderProcessGone(
    base::TerminationStatus status) {
  if (status == base::TERMINATION_STATUS_NORMAL_TERMINATION ||
      status == base::TERMINATION_STATUS_STILL_RUNNING) {
    return;
  }
  base::DictValue data;
  data.Set("status", static_cast<int>(status));
  Send("crashed", std::move(data));
}

void AppTabObserver::WasDiscarded() {
  discarded_ = true;
  base::DictValue data;
  data.Set("url", web_contents()->GetVisibleURL().spec());
  Send("discarded", std::move(data));
}

void AppTabObserver::OnPageScaleFactorChanged(float page_scale_factor) {
  pinch_scale_ = page_scale_factor;
  SendZoom(false);
}

void AppTabObserver::DidToggleFullscreenModeForTab(bool entered_fullscreen,
                                                   bool) {
  if (entered_fullscreen == fullscreen_) {
    return;
  }
  fullscreen_ = entered_fullscreen;
  base::DictValue data;
  data.Set("fullscreen", entered_fullscreen);
  Send("fullscreen", std::move(data));
}

void AppTabObserver::WebContentsDestroyed() {
  if (media_) media_->CancelPendingPictureInPicture();
  audible_subscription_ = {};
  favicon_observation_.Reset();
  if (auto* popups = LivePopups()) {
    popups->manager()->RemoveObserver(this);
  }
  popups_ = nullptr;
  if (zoom_) {
    zoom_->RemoveObserver(this);
    zoom_ = nullptr;
  }
  if (find_helper_) {
    find_helper_->RemoveObserver(this);
    find_helper_ = nullptr;
  }
  TheHost().TabDestroyed(this);
}

void AppTabObserver::OnFaviconUpdated(favicon::FaviconDriver*,
                                      NotificationIconType,
                                      const GURL& icon_url,
                                      bool,
                                      const gfx::Image&) {
  if (!icon_url.is_valid()) {
    return;
  }
  base::DictValue data;
  data.Set("url", icon_url.spec());
  base::ListValue urls;
  urls.Append(icon_url.spec());
  data.Set("urls", std::move(urls));
  Send("favicon", std::move(data));
}

void AppTabObserver::OnFindResultAvailable(content::WebContents*) {
  if (!find_helper_) {
    return;
  }
  const find_in_page::FindNotificationDetails& result =
      find_helper_->find_result();
  base::DictValue data;
  data.Set("count", result.number_of_matches());
  data.Set("active", result.active_match_ordinal());
  data.Set("final", result.final_update());
  Send("find", std::move(data));
}

void AppTabObserver::OnFindTabHelperDestroyed(find_in_page::FindTabHelper* helper) {
  helper->RemoveObserver(this);
  find_helper_ = nullptr;
}

void AppTabObserver::OnZoomChanged(
    const zoom::ZoomController::ZoomChangedEventData& data) {
  if (data.web_contents == web_contents()) {
    SendZoom(false);
  }
}

void AppTabObserver::OnZoomControllerDestroyed(zoom::ZoomController* controller) {
  controller->RemoveObserver(this);
  zoom_ = nullptr;
}

void AppTabObserver::BlockedUrlAdded(int32_t popup_id, const GURL& url) {
  base::DictValue popup;
  popup.Set("id", base::NumberToString(popup_id));
  popup.Set("url", url.spec());
  popup.Set("origin", OriginOf(web_contents()->GetLastCommittedURL()));
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&AppTabObserver::SendBlockedPopup,
                                weak_factory_.GetWeakPtr(), popup_id,
                                std::move(popup)));
}

}

bool LinuxAppHostActive() {
  return LinuxAppLibraryMode();
}

void PrepareLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().Prepare();
}

bool StartLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return false;
  }
  const base::FilePath library = LinuxAppLibraryPath();
  if (library.empty()) {
    return false;
  }
  return TheHost().StartLibrary(library);
}

void StopLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().StopLibrary();
}

std::optional<std::string> AskLinuxAppQuestion(const base::DictValue& question) {
  if (!LinuxAppLibraryMode()) {
    return std::nullopt;
  }
  return TheHost().AskQuestion(question);
}

bool HandleLinuxAppUnhandledKey(content::WebContents* contents,
                                const input::NativeWebKeyboardEvent& event) {
  return LinuxAppLibraryMode() && TheHost().HandleUnhandledKey(contents, event);
}

bool LinuxAppHostTakesOpenUrls() {
  if (!LinuxAppLibraryMode()) {
    return false;
  }
  return TheHost().TakesOpenUrls();
}

void DeliverLinuxAppOpenUrls() {
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().DeliverOpenUrls();
}

}
