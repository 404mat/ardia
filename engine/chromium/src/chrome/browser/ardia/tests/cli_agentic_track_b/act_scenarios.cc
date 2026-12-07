#include <cstdio>
#include <cstdlib>
#include <deque>
#include <functional>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#define CHECK(cond)                                                          \
  do {                                                                       \
    if (!(cond)) {                                                           \
      std::fprintf(stderr, "CHECK failed at %s:%d: %s\n", __FILE__, __LINE__, \
                   #cond);                                                   \
      std::abort();                                                          \
    }                                                                        \
  } while (0)

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_act.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_console_ring.h"
#include "chrome/browser/ardia/ac_cli_network_ring.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_settle_internal.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "net/base/net_errors.h"
#include "third_party/blink/public/mojom/devtools/console_message.mojom.h"
#include "third_party/blink/public/mojom/loader/resource_load_info.mojom.h"

namespace ardia {

struct FakeActEnv {
  FakeActCdp cdp;
  std::function<void(TabOpArgs, TabOpDone)> on_tab_op;
  std::function<void(SettleArgs, SettleDone)> on_settle_op;
  int settle_cancelled = 0;
};

static FakeActEnv* g_env = nullptr;
static bool g_refuse_tab_read = false;
static content::RenderFrameHost* g_refused_frame = nullptr;

EngineCliCounts& CliCounts() {
  static EngineCliCounts c;
  return c;
}
base::DictValue EngineCliTotals() { return base::DictValue(); }
int RegisterCliOp(std::string_view, base::OnceClosure) { return 1; }
void FinishCliOp(int) {}
int CancelCliOps(std::string_view) { return 0; }
int CancelAllCliOps() { return 0; }
std::optional<std::string> CliTabRefusal(content::WebContents*) {
  return g_refuse_tab_read ? std::optional<std::string>("refused by policy")
                           : std::nullopt;
}
bool CliFrameRefused(content::RenderFrameHost* f) {
  return f && f == g_refused_frame;
}
bool CliAnyFrameRefused(content::WebContents*) { return false; }
bool CliShowsLocalFile(content::WebContents*) { return false; }
bool CliRefusedUrl(const GURL& u) { return u.SchemeIs("chrome"); }
bool CliPluginRefusedUrl(const GURL& u) { return u.SchemeIs("chrome") || u.SchemeIs("ardia"); }
bool CliShowsPluginRefusedUrl(content::WebContents*) { return false; }
bool CliRemoteDebuggingAllowed() { return true; }
bool ValidCliOwner(std::string_view) { return true; }
bool ValidScreenshotRef(std::string_view ref) {
  std::string norm = NormalizeRef(ref);
  if (norm.size() < 2 || norm[0] != 'e' || norm[1] == '0') return false;
  for (size_t i = 1; i < norm.size(); ++i) {
    if (norm[i] < '0' || norm[i] > '9') return false;
  }
  return true;
}
CliPolicyWatch::CliPolicyWatch(content::WebContents*, base::RepeatingClosure changed)
    : changed_(std::move(changed)) {}
CliPolicyWatch::~CliPolicyWatch() = default;
void CliPolicyWatch::Changed() {}
void CliPolicyWatch::MatcherInstalled() {}
void CliPolicyWatch::Settled() {}

base::ScopedClosureRunner StartTabOpCallback(content::WebContents*,
                                             TabOpArgs args,
                                             TabOpDone done) {
  if (g_env && g_env->on_tab_op) {
    g_env->on_tab_op(std::move(args), std::move(done));
  }
  return base::ScopedClosureRunner();
}

base::ScopedClosureRunner StartSettleOpCallback(content::WebContents*,
                                                SettleArgs args,
                                                SettleDone done) {
  if (g_env && g_env->on_settle_op) {
    g_env->on_settle_op(std::move(args), std::move(done));
  }
  return base::ScopedClosureRunner(base::BindOnce([]() {
    if (g_env) ++g_env->settle_cancelled;
  }));
}

}

namespace {

void DrainCdpOk(ardia::FakeActEnv& env, std::vector<std::string>* methods = nullptr) {
  while (!env.cdp.sent.empty()) {
    auto call = std::move(env.cdp.sent.front());
    env.cdp.sent.erase(env.cdp.sent.begin());
    if (methods) methods->push_back(call.method);
    std::move(call.done).Run(base::DictValue());
  }
}

void TestActArgValidation() {
  std::string err;
  auto click = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "click").Set("ref", "@e7"), &err);
  CHECK(click.has_value());
  CHECK(click->action == ardia::ActAction::kClick);
  CHECK(click->ref == "e7");

  auto bad_conflict = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "click").Set("ref", "e1").Set("x", 10).Set("y", 20),
      &err);
  CHECK(!bad_conflict.has_value());

  auto type_ok = ardia::ActArgsFromDict(
      base::DictValue()
          .Set("action", "type")
          .Set("ref", "@e2")
          .Set("text", "hello")
          .Set("clear", true)
          .Set("submit", true),
      &err);
  CHECK(type_ok.has_value());
  CHECK(type_ok->clear && type_ok->submit);

  auto bad_nul = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "type").Set("text", std::string("a\0b", 3)),
      &err);
  CHECK(!bad_nul.has_value());

  auto nav_ok = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "navigate").Set("url", "https://example.com/a"),
      &err);
  CHECK(nav_ok.has_value());

  auto nav_js = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "navigate").Set("url", "javascript:alert(1)"),
      &err);
  CHECK(!nav_js.has_value());

  auto nav_file_disallowed = ardia::ActArgsFromDict(
      base::DictValue()
          .Set("action", "navigate")
          .Set("url", "file:///etc/passwd")
          .Set("allowFilePages", false),
      &err);
  CHECK(!nav_file_disallowed.has_value());

  auto bad_type_bool = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "press").Set("key", "Enter").Set("settle", "yes"),
      &err);
  CHECK(!bad_type_bool.has_value());

  auto float_int_ok = ardia::ActArgsFromDict(
      base::DictValue()
          .Set("action", "click")
          .Set("ref", "e1")
          .Set("clickCount", 2.0)
          .Set("modifiers", 8.0),
      &err);
  CHECK(float_int_ok.has_value());
  CHECK(float_int_ok->click_count == 2 && float_int_ok->modifiers == 8);

  CHECK(ardia::IsSingleUnicodeCodepoint("\xC3\xA9"));
  CHECK(ardia::KeyNeedsCharEvent("\xC3\xA9", 0));
  auto char_evt = ardia::KeyEventParams("char", "\xC3\xA9", "", 0);
  CHECK(*char_evt.FindString("text") == "\xC3\xA9");
}

void TestClickSettleObserveAndBeforeCursors() {
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-1";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.committed_url = GURL("https://user:pw@shop.example/cart?page=1");
  wc.title = base::UTF8ToUTF16("Cart");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  wc.NotifyConsoleMessage(&main_rfh, blink::mojom::ConsoleMessageLevel::kError,
                          base::UTF8ToUTF16("pre-existing error"), 1,
                          base::UTF8ToUTF16("https://shop.example/app.js"));
  blink::mojom::ResourceLoadInfo pre_net;
  pre_net.final_url = GURL("https://shop.example/old-500");
  pre_net.http_status_code = 500;
  pre_net.net_error = net::OK;
  pre_net.load_timing_info.request_start = base::TimeTicks::Now();
  wc.NotifyResourceLoadComplete(&main_rfh, {1, 1}, pre_net.final_url, pre_net);

  ardia::SettleDone pending_settle;
  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone done) {
    if (args.kind == ardia::TabOpKind::kClick) {
      CHECK(args.ref == "e1");
      wc.NotifyConsoleMessage(&main_rfh, blink::mojom::ConsoleMessageLevel::kError,
                              base::UTF8ToUTF16("post-click error"), 9,
                              base::UTF8ToUTF16("https://shop.example/app.js"));
      blink::mojom::ResourceLoadInfo post_net;
      post_net.final_url = GURL("https://shop.example/checkout?secret=1");
      post_net.http_status_code = 502;
      post_net.net_error = net::OK;
      post_net.load_timing_info.request_start = base::TimeTicks::Now();
      wc.NotifyResourceLoadComplete(&main_rfh, {1, 2}, post_net.final_url, post_net);
      std::move(done).Run(base::DictValue().Set("clicked", true).Set("ref", "e1"));
    } else if (args.kind == ardia::TabOpKind::kPageDelta) {
      std::move(done).Run(base::DictValue()
                              .Set("snapshotGen", 2.0)
                              .Set("frameId", "MAIN-1")
                              .Set("mainNavSeq", 1.0)
                              .Set("unchanged", false)
                              .Set("fullRequired", false));
    }
  };
  env.on_settle_op = [&](ardia::SettleArgs, ardia::SettleDone done) {
    pending_settle = std::move(done);
  };

  ardia::ActArgs args;
  args.action = ardia::ActAction::kClick;
  args.ref = "e1";
  std::optional<base::DictValue> result;
  auto cancel = ardia::StartActOpCallback(
      &wc, std::move(args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &result));

  DrainCdpOk(env);
  CHECK(static_cast<bool>(pending_settle));
  std::move(pending_settle).Run(base::DictValue().Set("settled", true));
  CHECK(main_rfh.widget.redraw_callbacks.size() == 1);
  auto redraw = std::move(main_rfh.widget.redraw_callbacks.back());
  main_rfh.widget.redraw_callbacks.pop_back();
  std::move(redraw).Run(true);

  CHECK(result.has_value());
  CHECK(result->FindBool("ok").value_or(false));
  CHECK(result->FindBool("inputDelivered").value_or(false));
  CHECK(result->FindBool("presented").value_or(false));
  CHECK(!result->FindBool("navigated").value_or(true));
  CHECK(*result->FindString("url") == "https://shop.example/cart?page=1");
  const auto* c_entries = result->FindDict("consoleDelta")->FindList("entries");
  CHECK(c_entries && c_entries->size() == 1);
  CHECK(*(*c_entries)[0].GetDict().FindString("text") == "post-click error");
  const auto* n_entries = result->FindDict("networkDelta")->FindList("entries");
  CHECK(n_entries && n_entries->size() == 1);
  CHECK(*(*n_entries)[0].GetDict().FindString("url") == "https://shop.example/checkout");
  CHECK(result->FindDict("pageDelta")->FindDouble("snapshotGen").value_or(0) == 2.0);
  cancel.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

void TestInputNotDeliveredAndJsDialogAbortAndOversize() {
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-2";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.committed_url = GURL("https://app.example/form");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone done) {
    if (args.kind == ardia::TabOpKind::kClick) {
      std::move(done).Run(base::unexpected("ref e9 is stale"));
    } else if (args.kind == ardia::TabOpKind::kPageDelta) {
      std::move(done).Run(base::DictValue()
                              .Set("snapshotGen", 3.0)
                              .Set("frameId", "MAIN-2")
                              .Set("mainNavSeq", 1.0)
                              .Set("unchanged", true)
                              .Set("fullRequired", false));
    }
  };
  env.on_settle_op = [&](ardia::SettleArgs, ardia::SettleDone done) {
    std::move(done).Run(base::DictValue().Set("settled", true));
  };

  ardia::ActArgs fail_click;
  fail_click.action = ardia::ActAction::kClick;
  fail_click.ref = "e9";
  fail_click.settle = false;
  std::optional<base::DictValue> failed_out;
  auto c1 = ardia::StartActOpCallback(
      &wc, std::move(fail_click),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &failed_out));
  DrainCdpOk(env);
  CHECK(failed_out.has_value());
  CHECK(!failed_out->FindBool("ok").value_or(true));
  CHECK(!failed_out->FindBool("inputDelivered").value_or(true));
  c1.Release();

  ardia::SettleDone held_settle;
  env.on_settle_op = [&](ardia::SettleArgs, ardia::SettleDone done) {
    held_settle = std::move(done);
  };
  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone done) {
    if (args.kind == ardia::TabOpKind::kClick) {
      std::move(done).Run(base::DictValue().Set("clicked", true));
    }
  };

  ardia::ActArgs dlg_args;
  dlg_args.action = ardia::ActAction::kPress;
  dlg_args.key = "Enter";
  std::optional<base::DictValue> dlg_out;
  auto c2 = ardia::StartActOpCallback(
      &wc, std::move(dlg_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &dlg_out));
  std::vector<std::string> methods;
  DrainCdpOk(env, &methods);
  CHECK(static_cast<bool>(held_settle));
  CHECK(env.cdp.event_sink);
  env.cdp.event_sink.Run("Page.javascriptDialogOpening",
                         base::DictValue()
                             .Set("type", "confirm")
                             .Set("message", "Delete item?")
                             .Set("defaultPrompt", ""),
                         "", 0, false);
  CHECK(dlg_out.has_value());
  CHECK(env.settle_cancelled >= 1);
  CHECK(dlg_out->FindBool("inputDelivered").value_or(false));
  const auto* dlg = dlg_out->FindDict("jsDialog");
  CHECK(dlg && *dlg->FindString("type") == "confirm");
  CHECK(*dlg->FindString("message") == "Delete item?");
  c2.Release();

  ardia::ActCursors cursors;
  cursors.before_url = "https://a.example/1";
  cursors.before_main_nav_seq = 1;
  base::DictValue huge_delta;
  huge_delta.Set("snapshotGen", 5.0);
  huge_delta.Set("frameId", "MAIN-2");
  huge_delta.Set("mainNavSeq", 2.0);
  huge_delta.Set("text", std::string(950 * 1024, 'x'));
  base::DictValue bounded = ardia::AssembleActReply(
      ardia::ActAction::kNavigate, true, true, cursors,
      "https://a.example/2", "Page 2", 2, std::nullopt, std::nullopt,
      std::nullopt, base::DictValue(), base::DictValue(), std::move(huge_delta),
      true);
  CHECK(bounded.FindBool("navigated").value_or(false));
  CHECK(*bounded.FindString("navigatedUrl") == "https://a.example/2");
  const auto* pd = bounded.FindDict("pageDelta");
  CHECK(pd && pd->FindBool("fullRequired").value_or(false));
  CHECK(*pd->FindString("reason") == "oversized");

  base::DictValue huge_console;
  base::ListValue huge_entries;
  for (int i = 1; i <= 500; ++i) {
    huge_entries.Append(base::DictValue()
                            .Set("seq", static_cast<double>(i))
                            .Set("level", "error")
                            .Set("text", std::string(3000, 'e')));
  }
  huge_console.Set("entries", std::move(huge_entries));
  huge_console.Set("next", 500.0);
  huge_console.Set("last", 500.0);
  huge_console.Set("more", false);
  base::DictValue trimmed = ardia::AssembleActReply(
      ardia::ActAction::kPress, true, true, cursors,
      "https://a.example/1", "P1", 1, std::nullopt, std::nullopt,
      std::nullopt, std::move(huge_console), base::DictValue(), std::nullopt,
      true);
  const auto* cd = trimmed.FindDict("consoleDelta");
  CHECK(cd && cd->FindBool("more").value_or(false));
  CHECK(cd->FindList("entries")->size() < 500);
  CHECK(cd->FindDouble("next").value_or(500.0) < 500.0);

  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

void TestReviewRegressionsFocusedPolicyOverlapDialogAndNoOpType() {
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-3";
  content::RenderFrameHost blocked_rfh;
  blocked_rfh.token = "BLOCKED-CHILD";
  blocked_rfh.primary_main = false;
  blocked_rfh.parent = &main_rfh;
  main_rfh.children.push_back(&blocked_rfh);

  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.focused_frame = &blocked_rfh;
  wc.committed_url = GURL("https://app.example/main");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  ardia::g_refused_frame = &blocked_rfh;
  std::string blocked_err;
  ardia::ActArgs press_blocked;
  press_blocked.action = ardia::ActAction::kPress;
  press_blocked.key = "a";
  auto c_blocked = ardia::StartActOpCallback(
      &wc, std::move(press_blocked),
      base::BindOnce([](std::string* err,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(!res.has_value());
        *err = res.error();
      }, &blocked_err));
  DrainCdpOk(env);
  CHECK(!blocked_err.empty());
  c_blocked.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  wc.focused_frame = &main_rfh;
  ardia::ActArgs nav_dlg;
  nav_dlg.action = ardia::ActAction::kNavigate;
  nav_dlg.url = "https://app.example/next";
  nav_dlg.observe_page = false;
  std::optional<base::DictValue> nav_dlg_out;
  auto c_nav = ardia::StartActOpCallback(
      &wc, std::move(nav_dlg),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &nav_dlg_out));
  std::string overlap_err;
  ardia::ActArgs second_act;
  second_act.action = ardia::ActAction::kPress;
  second_act.key = "Enter";
  auto c_overlap = ardia::StartActOpCallback(
      &wc, std::move(second_act),
      base::BindOnce([](std::string* err,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(!res.has_value());
        *err = res.error();
      }, &overlap_err));
  CHECK(overlap_err.find("already running") != std::string::npos);
  c_overlap.Release();

  while (!env.cdp.sent.empty() && env.cdp.sent.front().method != "Page.navigate") {
    auto call = std::move(env.cdp.sent.front());
    env.cdp.sent.erase(env.cdp.sent.begin());
    std::move(call.done).Run(base::DictValue());
  }
  CHECK(!env.cdp.sent.empty() && env.cdp.sent.front().method == "Page.navigate");
  env.cdp.event_sink.Run("Page.javascriptDialogOpening",
                         base::DictValue()
                             .Set("type", "beforeunload")
                             .Set("message", "Secret child text")
                             .Set("frameId", "BLOCKED-CHILD"),
                         "", 0, false);
  CHECK(nav_dlg_out.has_value());
  const auto* dlg = nav_dlg_out->FindDict("jsDialog");
  CHECK(dlg && *dlg->FindString("type") == "beforeunload");
  CHECK(dlg->FindString("message")->empty());
  c_nav.Release();
  env.cdp.sent.clear();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::g_refused_frame = nullptr;
  ardia::ActArgs empty_type;
  empty_type.action = ardia::ActAction::kType;
  empty_type.text = "";
  empty_type.clear = false;
  empty_type.submit = false;
  empty_type.settle = false;
  empty_type.observe_page = false;
  std::optional<base::DictValue> empty_out;
  auto c_empty = ardia::StartActOpCallback(
      &wc, std::move(empty_type),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &empty_out));
  DrainCdpOk(env);
  CHECK(empty_out.has_value());
  CHECK(!empty_out->FindBool("inputDelivered").value_or(true));
  c_empty.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone done) {
    if (args.kind == ardia::TabOpKind::kPageDelta) {
      CHECK(args.since_gen.has_value() && *args.since_gen == 0);
      ardia::g_refuse_tab_read = true;
      std::move(done).Run(base::unexpected("failed"));
    }
  };
  ardia::ActArgs policy_complete;
  policy_complete.action = ardia::ActAction::kPress;
  policy_complete.key = "Enter";
  policy_complete.settle = false;
  std::string complete_refused;
  auto c_pol = ardia::StartActOpCallback(
      &wc, std::move(policy_complete),
      base::BindOnce([](std::string* err,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(!res.has_value());
        *err = res.error();
      }, &complete_refused));
  DrainCdpOk(env);
  if (!main_rfh.widget.redraw_callbacks.empty()) {
    auto cb = std::move(main_rfh.widget.redraw_callbacks.back());
    main_rfh.widget.redraw_callbacks.pop_back();
    std::move(cb).Run(true);
  }
  CHECK(!complete_refused.empty());
  ardia::g_refuse_tab_read = false;
  c_pol.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

}

int main() {
  TestActArgValidation();
  TestClickSettleObserveAndBeforeCursors();
  TestInputNotDeliveredAndJsDialogAbortAndOversize();
  TestReviewRegressionsFocusedPolicyOverlapDialogAndNoOpType();
  std::puts("track b act scenarios passed");
  return 0;
}
