// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_act.h"

#include <cmath>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "base/json/json_writer.h"
#include "base/strings/string_util.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_screenshot_som.h"
#include "content/public/browser/web_contents.h"
#include "url/gurl.h"

namespace ardia {
namespace {

constexpr double kMaxSafeSeq = 9007199254740991.0;

std::optional<uint64_t> WholeU64(const base::Value* value) {
  if (!value || !(value->is_int() || value->is_double())) {
    return std::nullopt;
  }
  const double number = value->GetDouble();
  if (!std::isfinite(number) || number < 0 || number > kMaxSafeSeq ||
      number != std::floor(number)) {
    return std::nullopt;
  }
  return static_cast<uint64_t>(number);
}

bool ReadOptionalTarget(const base::DictValue& args,
                        ActArgs* out,
                        bool required,
                        std::string* error) {
  if (const std::string* ref = args.FindString("ref")) {
    if (!ValidScreenshotRef(*ref)) {
      *error = "ref must look like e12 or @e12";
      return false;
    }
    out->ref = NormalizeRef(*ref);
  } else if (args.Find("ref")) {
    *error = "ref must be a string";
    return false;
  }
  const std::optional<double> x = args.FindDouble("x");
  const std::optional<double> y = args.FindDouble("y");
  if (x.has_value() != y.has_value()) {
    *error = "give both x and y";
    return false;
  }
  if (x) {
    if (!std::isfinite(*x) || !std::isfinite(*y) || std::abs(*x) > 1e6 ||
        std::abs(*y) > 1e6) {
      *error = "that point is outside the page";
      return false;
    }
    out->point = gfx::PointF(*x, *y);
  }
  if (!out->ref.empty() && out->point.has_value()) {
    *error = "give a ref or a point (x, y), not both";
    return false;
  }
  if (required && out->ref.empty() && !out->point.has_value()) {
    *error = "click needs a ref or a point (x, y)";
    return false;
  }
  return true;
}

bool ValidKeyName(std::string_view key) {
  if (key.empty() || key.size() > kMaxActKeyBytes) {
    return false;
  }
  for (unsigned char c : key) {
    if (c < 0x20 || c == 0x7f) {
      return false;
    }
  }
  return true;
}

int WindowsVirtualKeyCode(std::string_view key) {
  if (key == "Enter") return 13;
  if (key == "Tab") return 9;
  if (key == "Backspace") return 8;
  if (key == "Escape") return 27;
  if (key == "Delete") return 46;
  if (key == "ArrowLeft") return 37;
  if (key == "ArrowUp") return 38;
  if (key == "ArrowRight") return 39;
  if (key == "ArrowDown") return 40;
  if (key == "Home") return 36;
  if (key == "End") return 35;
  if (key == "PageUp") return 33;
  if (key == "PageDown") return 34;
  if (key == " ") return 32;
  if (key.size() == 1) {
    const char c = key[0];
    if (c >= 'a' && c <= 'z') return c - 'a' + 65;
    if (c >= 'A' && c <= 'Z') return c;
    if (c >= '0' && c <= '9') return c;
  }
  return 0;
}

base::DictValue EmptyDelta(const char* kind) {
  base::DictValue out;
  out.Set("entries", base::ListValue());
  out.Set("generation", 0.0);
  out.Set("reset", false);
  out.Set("next", 0.0);
  out.Set("last", 0.0);
  out.Set("dropped", 0.0);
  out.Set("withheld", 0);
  out.Set("more", false);
  if (std::string_view(kind) == "network") {
    out.Set("failed", 0);
    out.Set("slow", 0);
  } else {
    out.Set("errors", 0);
  }
  return out;
}

}

const char* ActActionName(ActAction action) {
  switch (action) {
    case ActAction::kClick:
      return "click";
    case ActAction::kType:
      return "type";
    case ActAction::kPress:
      return "press";
    case ActAction::kNavigate:
      return "navigate";
  }
  return "click";
}

bool ValidActNavigateUrl(const GURL& url, bool allow_file_pages) {
  if (!url.is_valid()) {
    return false;
  }
  if (url.IsAboutBlank()) {
    return true;
  }
  if (url.SchemeIsHTTPOrHTTPS()) {
    return !url.host().empty() && !url.has_username() && !url.has_password();
  }
  if (url.SchemeIsFile()) {
    return allow_file_pages;
  }
  return false;
}

std::optional<ActArgs> ActArgsFromDict(const base::DictValue& args,
                                       std::string* error) {
  const std::string* action_name = args.FindString("action");
  if (!action_name) {
    *error = "action must be click, type, press or navigate";
    return std::nullopt;
  }
  ActArgs out;
  out.settle_args.timeout = base::Milliseconds(5000);
  out.settle_args.quiet = base::Milliseconds(250);
  out.allow_file_pages = args.FindBool("allowFilePages").value_or(true);
  out.settle_args.allow_file_pages = out.allow_file_pages;
  if (const std::string* owner = args.FindString("owner")) {
    if (!owner->empty() && !ValidCliOwner(*owner)) {
      *error = "bad owner";
      return std::nullopt;
    }
    out.owner = *owner;
    out.settle_args.owner = *owner;
  }

  if (*action_name == "click") {
    out.action = ActAction::kClick;
    if (!ReadOptionalTarget(args, &out, true, error)) {
      return std::nullopt;
    }
    out.force = args.FindBool("force").value_or(false);
    if (const std::string* button = args.FindString("button")) {
      if (*button != "left" && *button != "right" && *button != "middle") {
        *error = "button must be left, right or middle";
        return std::nullopt;
      }
      out.button = *button;
    }
    if (std::optional<int> count = args.FindInt("clickCount")) {
      if (*count < 1 || *count > 3) {
        *error = "clickCount must be 1 to 3";
        return std::nullopt;
      }
      out.click_count = *count;
    }
    if (std::optional<int> mods = args.FindInt("modifiers")) {
      if (*mods < 0 || *mods > 15) {
        *error = "modifiers must be 0 to 15";
        return std::nullopt;
      }
      out.modifiers = *mods;
    }
  } else if (*action_name == "type") {
    out.action = ActAction::kType;
    if (!ReadOptionalTarget(args, &out, false, error)) {
      return std::nullopt;
    }
    const std::string* text = args.FindString("text");
    if (!text || text->size() > kMaxActTextBytes ||
        text->find('\0') != std::string::npos) {
      *error = "text must be a string of at most 4096 bytes with no NUL";
      return std::nullopt;
    }
    out.text = *text;
    out.clear = args.FindBool("clear").value_or(false);
    out.submit = args.FindBool("submit").value_or(false);
    out.force = args.FindBool("force").value_or(false);
  } else if (*action_name == "press") {
    out.action = ActAction::kPress;
    if (!ReadOptionalTarget(args, &out, false, error)) {
      return std::nullopt;
    }
    const std::string* key = args.FindString("key");
    if (!key || !ValidKeyName(*key)) {
      *error = "key must be a valid key name or character";
      return std::nullopt;
    }
    out.key = *key;
    if (const std::string* code = args.FindString("code")) {
      if (!code->empty() && !ValidKeyName(*code)) {
        *error = "code must be a valid key code";
        return std::nullopt;
      }
      out.code = *code;
    }
    if (std::optional<int> mods = args.FindInt("modifiers")) {
      if (*mods < 0 || *mods > 15) {
        *error = "modifiers must be 0 to 15";
        return std::nullopt;
      }
      out.modifiers = *mods;
    }
    out.force = args.FindBool("force").value_or(false);
  } else if (*action_name == "navigate") {
    out.action = ActAction::kNavigate;
    const std::string* url = args.FindString("url");
    if (!url || url->empty() || url->size() > 8192) {
      *error = "url must be a valid http, https or about:blank URL";
      return std::nullopt;
    }
    const GURL parsed(*url);
    if (!ValidActNavigateUrl(parsed, out.allow_file_pages)) {
      *error = "url scheme or format isn't allowed for navigate";
      return std::nullopt;
    }
    out.url = parsed.spec();
  } else {
    *error = "action must be click, type, press or navigate";
    return std::nullopt;
  }

  out.settle = args.FindBool("settle").value_or(true);
  out.observe_page = args.FindBool("observePage").value_or(true);
  out.interactive_only = args.FindBool("interactiveOnly").value_or(false);
  out.whole_page = args.FindBool("wholePage").value_or(false);
  out.occlusion = args.FindBool("occlusion").value_or(false);

  const auto read_ms = [&](const char* key, int low, int high,
                           base::TimeDelta* into) {
    std::optional<int> ms = args.FindInt(key);
    if (!ms) {
      return true;
    }
    if (*ms < low || *ms > high) {
      return false;
    }
    *into = base::Milliseconds(*ms);
    return true;
  };
  if (!read_ms("timeoutMs", 100, 60000, &out.settle_args.timeout) ||
      !read_ms("quietMs", 0, 5000, &out.settle_args.quiet) ||
      !read_ms("longRequestMs", 500, 60000, &out.settle_args.long_request)) {
    *error =
        "timeoutMs must be 100 to 60000, quietMs 0 to 5000 and longRequestMs "
        "500 to 60000";
    return std::nullopt;
  }
  if (std::optional<int> inflight = args.FindInt("maxInflight")) {
    if (*inflight < 0 || *inflight > 16) {
      *error = "maxInflight must be 0 to 16";
      return std::nullopt;
    }
    out.settle_args.max_inflight = *inflight;
  }
  out.settle_args.idle = args.FindBool("idle").value_or(true);
  out.settle_args.frame = args.FindBool("frame").value_or(true);

  if (const base::Value* since = args.Find("sinceGen")) {
    std::optional<uint64_t> parsed = WholeU64(since);
    if (!parsed) {
      *error = "sinceGen must be a non-negative whole number";
      return std::nullopt;
    }
    out.since_gen = *parsed;
  }
  if (std::optional<int> limit = args.FindInt("maxRefs")) {
    if (*limit < 1 || *limit > 2000) {
      *error = "maxRefs must be 1 to 2000";
      return std::nullopt;
    }
    out.max_refs = static_cast<size_t>(*limit);
  }
  if (std::optional<int> limit = args.FindInt("maxTextBytes")) {
    if (*limit < 1024 || *limit > 512 * 1024) {
      *error = "maxTextBytes must be 1024 to 524288";
      return std::nullopt;
    }
    out.max_text = static_cast<size_t>(*limit);
  }
  if (std::optional<int> limit = args.FindInt("consoleLimit")) {
    if (*limit < 1 || *limit > static_cast<int>(kConsoleDeltaMax)) {
      *error = "consoleLimit must be 1 to 200";
      return std::nullopt;
    }
    out.console_limit = static_cast<size_t>(*limit);
  }
  if (std::optional<int> limit = args.FindInt("networkLimit")) {
    if (*limit < 1 || *limit > static_cast<int>(kNetworkDeltaMax)) {
      *error = "networkLimit must be 1 to 200";
      return std::nullopt;
    }
    out.network_limit = static_cast<size_t>(*limit);
  }
  return out;
}

base::DictValue KeyEventParams(std::string_view type,
                               std::string_view key,
                               std::string_view code,
                               int modifiers) {
  base::DictValue params;
  params.Set("type", std::string(type));
  params.Set("key", std::string(key));
  if (!code.empty()) {
    params.Set("code", std::string(code));
  }
  params.Set("modifiers", modifiers);
  const int vk = WindowsVirtualKeyCode(key);
  if (vk > 0) {
    params.Set("windowsVirtualKeyCode", vk);
    params.Set("nativeVirtualKeyCode", vk);
  }
  if (type == "char") {
    if (key == "Enter") {
      params.Set("text", "\r");
      params.Set("unmodifiedText", "\r");
    } else if (key.size() == 1) {
      params.Set("text", std::string(key));
      params.Set("unmodifiedText", std::string(key));
    }
  }
  return params;
}

base::DictValue AssembleActReply(ActAction action,
                                 bool input_delivered,
                                 bool presented,
                                 const ActCursors& cursors,
                                 const std::string& after_url,
                                 const std::string& after_title,
                                 uint64_t after_main_nav_seq,
                                 std::optional<base::DictValue> action_details,
                                 std::optional<base::DictValue> settle_summary,
                                 std::optional<ActDialog> js_dialog,
                                 base::DictValue console_delta,
                                 base::DictValue network_delta,
                                 std::optional<base::DictValue> page_delta,
                                 bool allow_file_pages) {
  const bool navigated = after_main_nav_seq != cursors.before_main_nav_seq ||
                         after_url != cursors.before_url;
  base::DictValue out;
  out.Set("ok", input_delivered);
  out.Set("action", ActActionName(action));
  out.Set("inputDelivered", input_delivered);
  out.Set("presented", presented);
  out.Set("url", after_url);
  out.Set("title", after_title);
  out.Set("navigated", navigated);
  if (navigated) {
    out.Set("navigatedUrl", after_url);
  } else {
    out.Set("navigatedUrl", base::Value());
  }
  if (js_dialog) {
    base::DictValue dialog;
    dialog.Set("type", js_dialog->type);
    dialog.Set("message", js_dialog->message);
    dialog.Set("url", js_dialog->url);
    if (!js_dialog->default_prompt.empty()) {
      dialog.Set("defaultPrompt", js_dialog->default_prompt);
    }
    out.Set("jsDialog", std::move(dialog));
  } else {
    out.Set("jsDialog", base::Value());
  }
  if (action_details) {
    out.Set("details", std::move(*action_details));
  }
  if (settle_summary) {
    out.Set("settle", std::move(*settle_summary));
  }
  out.Set("consoleDelta", console_delta.empty() ? EmptyDelta("console")
                                                : std::move(console_delta));
  out.Set("networkDelta", network_delta.empty() ? EmptyDelta("network")
                                                : std::move(network_delta));
  if (page_delta) {
    out.Set("pageDelta", std::move(*page_delta));
  } else {
    out.Set("pageDelta", base::Value());
  }
  if (!allow_file_pages) {
    out.Set("allowFilePages", false);
  }
  std::optional<std::string> serialized = base::WriteJson(out);
  if (serialized && serialized->size() > kMaxActReplyBytes) {
    if (base::DictValue* pd = out.FindDict("pageDelta")) {
      pd->Set("fullRequired", true);
      pd->Set("reason", "oversized");
      pd->Set("unchanged", false);
      pd->Set("added", base::ListValue());
      pd->Set("removed", base::ListValue());
      pd->Set("changed", base::ListValue());
    }
  }
  return out;
}

}

AC_ARGS_CALL(ac_cli_act) {
  ardia::Reply out = call.TakeReply();
  std::optional<int> tab = call.args().FindInt("tab");
  content::WebContents* contents = tab ? ardia::TabWithId(*tab) : nullptr;
  if (!contents || contents->IsBeingDestroyed()) {
    return out.Error("no such tab");
  }
  std::string error;
  std::optional<ardia::ActArgs> args =
      ardia::ActArgsFromDict(call.args(), &error);
  if (!args) {
    return out.Error(error);
  }
  ardia::StartActOp(contents, std::move(*args), std::move(out));
}
