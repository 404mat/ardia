// Copyright 2026 Ardia. Apache-2.0.

#include <cassert>
#include <cmath>
#include <cstdint>
#include <iostream>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/task/sequenced_task_runner.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_hit_probe.h"
#include "chrome/browser/ardia/ac_cli_hit_probe_internal.h"
#include "chrome/browser/ardia/ac_cli_mojo_snapshot.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_page_reader.h"
#include "chrome/browser/ardia/ac_cli_page_signals.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/web_contents.h"
#include "third_party/blink/public/mojom/widget/platform_widget.mojom.h"

namespace {

bool g_refuse_child = false;
std::optional<int32_t> g_page_script_id = 77;
uint64_t g_nav_seq = 42;
int g_cdp_sends = 0;
std::function<void(const std::string&, base::DictValue, ardia::CdpDone, const std::string&)>
    g_cdp_handler;

void DrainTasks() {
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
}

}

namespace ardia {

EngineCliCounts& CliCounts() {
  static EngineCliCounts counts;
  return counts;
}

bool CliFrameRefused(content::RenderFrameHost* frame) {
  return g_refuse_child && frame && frame->token == "F_CHILD";
}

bool CliAnyFrameRefused(content::WebContents*) { return false; }

std::optional<int32_t> GetDocumentPageScriptId(content::RenderFrameHost*) {
  return g_page_script_id;
}

uint64_t GetDocumentNavSeq(content::RenderFrameHost*) { return g_nav_seq; }

CdpSession::CdpSession(CdpAccess access) : access_(access) {}
CdpSession::~CdpSession() = default;
std::unique_ptr<CdpSession> CdpSession::Attach(content::WebContents*,
                                               CdpAccess access,
                                               std::string*) {
  return std::unique_ptr<CdpSession>(new CdpSession(access));
}
void CdpSession::Send(std::string_view method,
                      base::DictValue params,
                      CdpDone done,
                      std::string_view session,
                      std::optional<base::TimeDelta>) {
  ++g_cdp_sends;
  if (g_cdp_handler) {
    g_cdp_handler(std::string(method), std::move(params), std::move(done),
                  std::string(session));
  } else {
    std::move(done).Run(
        base::unexpected("unexpected cdp call: " + std::string(method)));
  }
}
void CdpSession::DispatchProtocolMessage(content::DevToolsAgentHost*,
                                         base::span<const uint8_t>) {}
void CdpSession::AgentHostClosed(content::DevToolsAgentHost*) {}
bool CdpSession::MayAttachToURL(const GURL&, bool) { return true; }
bool CdpSession::MayAttachToRenderFrameHost(content::RenderFrameHost*) {
  return true;
}
bool CdpSession::IsTrusted() { return false; }
bool CdpSession::MayReadLocalFiles() { return false; }
bool CdpSession::MayWriteLocalFiles() { return false; }

namespace cli_hit_probe_internal {

HitProbeCounts& ProbeCounts() {
  static HitProbeCounts counts;
  return counts;
}

bool IsClickType(const std::string& type) {
  return type == "click" || type == "auxclick" || type == "dblclick" ||
         type == "mousedown" || type == "mouseup" || type == "pointerdown" ||
         type == "pointerup" || type == "touchstart" || type == "touchend";
}

std::string Clipped(const std::string& text, size_t bytes) {
  return text.size() <= bytes ? text : text.substr(0, bytes);
}

bool IsDocumentElement(const std::string& name) {
  return name == "HTML" || name == "BODY" || name == "html" || name == "body";
}

bool FrameInspectable(content::RenderFrameHost*) { return true; }

bool ReachableFramesInspectable(content::WebContents*) { return true; }

content::RenderFrameHost* FrameWithId(content::WebContents* contents,
                                      const std::string& frame_id) {
  return ardia::FrameWithToken(contents, frame_id);
}

const std::string* ObjectId(const base::DictValue& result) {
  const base::DictValue* obj = result.FindDict("object");
  if (!obj) obj = result.FindDict("result");
  return obj ? obj->FindString("objectId") : nullptr;
}

std::optional<ProbeReply> ParseProbeReply(std::string_view) {
  return std::nullopt;
}

std::vector<std::string> AncestorObjects(const base::DictValue&, size_t) {
  return {};
}

}

}

namespace {

using blink::mojom::ArdiaFrameSnapshot;
using blink::mojom::ArdiaHitAncestor;
using blink::mojom::ArdiaHitProbeResult;
using blink::mojom::ArdiaPageSnapshot;
using blink::mojom::ArdiaSnapshotAxNode;
using blink::mojom::ArdiaSnapshotDomNode;

std::unique_ptr<ArdiaSnapshotAxNode> MakeAx(int32_t id,
                                            int32_t parent,
                                            int32_t dom,
                                            const std::string& role,
                                            const std::string& name,
                                            const std::string& value,
                                            const std::string& url,
                                            std::vector<int32_t> children) {
  auto n = std::make_unique<ArdiaSnapshotAxNode>();
  n->node_id = id;
  n->parent_id = parent;
  n->backend_dom_node_id = dom;
  n->role = role;
  n->name = name;
  n->value = value;
  n->url = url;
  n->child_ids = std::move(children);
  return n;
}

std::unique_ptr<ArdiaSnapshotDomNode> MakeDom(int32_t dom,
                                              gfx::RectF bounds,
                                              bool clickable,
                                              bool sensitive,
                                              const std::string& child_frame = "") {
  auto n = std::make_unique<ArdiaSnapshotDomNode>();
  n->backend_node_id = dom;
  n->has_bounds = true;
  n->bounds = bounds;
  n->clickable = clickable;
  n->sensitive = sensitive;
  n->child_frame_token = child_frame;
  return n;
}

void TestMojoDirectSnapshotProvenanceSessionsAndHealing() {
  content::WebContents wc;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  main_rfh.url = GURL("https://example.test/");

  content::RenderFrameHost child_rfh;
  child_rfh.token = "F_CHILD";
  child_rfh.url = GURL("https://embed.test/");
  child_rfh.parent = &main_rfh;
  child_rfh.cross_process = true;
  main_rfh.children.push_back(&child_rfh);
  wc.main_frame = &main_rfh;

  content::RenderWidgetHost main_rwh;
  content::RenderWidgetHost child_rwh;
  main_rfh.widget_host = &main_rwh;
  child_rfh.widget_host = &child_rwh;

  int32_t main_seen_script_id = -999;
  int32_t child_seen_script_id = -999;
  std::vector<std::string> main_allowed;
  std::vector<std::string> child_allowed;
  content::RenderWidgetHost::ArdiaPageSnapshotCallback held_main_cb;

  main_rwh.snapshot_handler =
      [&](int32_t excluded_script_id, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>& allowed,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        main_seen_script_id = excluded_script_id;
        main_allowed = allowed;
        held_main_cb = std::move(cb);
      };

  child_rwh.snapshot_handler =
      [&](int32_t excluded_script_id, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>& allowed,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        child_seen_script_id = excluded_script_id;
        child_allowed = allowed;
        auto snap = std::make_unique<ArdiaPageSnapshot>();
        snap->viewport = gfx::SizeF(1, 1);
        snap->viewport_ok = true;

        auto spoof_main = std::make_unique<ArdiaFrameSnapshot>();
        spoof_main->frame_token = "F_MAIN";
        spoof_main->document_url = "https://evil.test/";
        spoof_main->classified = true;
        spoof_main->dom_nodes.push_back(MakeDom(99, gfx::RectF(0, 0, 1, 1), false, false));
        spoof_main->ax_nodes.push_back(MakeAx(99, 0, 99, "RootWebArea", "Spoof", "", "https://evil.test/", {}));
        snap->frames.push_back(std::move(spoof_main));

        auto f = std::make_unique<ArdiaFrameSnapshot>();
        f->frame_token = "F_CHILD";
        f->parent_frame_token = "F_MAIN";
        f->document_url = "https://embed.test/";
        f->frame_size = gfx::SizeF(396, 296);
        f->classified = true;
        f->dom_nodes.push_back(MakeDom(20, gfx::RectF(0, 0, 396, 296), false, false));
        f->dom_nodes.push_back(MakeDom(21, gfx::RectF(10, 10, 80, 30), true, false));
        f->ax_nodes.push_back(MakeAx(100, 0, 20, "RootWebArea", "Child", "", "https://embed.test/", {101}));
        f->ax_nodes.push_back(MakeAx(101, 100, 21, "link", "Open Child", "", "https://embed.test/go", {}));
        snap->frames.push_back(std::move(f));
        std::move(cb).Run(std::move(snap));
      };

  g_cdp_sends = 0;
  g_page_script_id = 77;
  g_nav_seq = 42;
  std::map<std::string, std::string> children;
  children["F_CHILD"] = "sess-child-1";
  ardia::PageReader reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> result;
  reader.Read(base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
    result = std::move(r);
  }));
  assert(held_main_cb);
  {
    auto snap = std::make_unique<ArdiaPageSnapshot>();
    snap->viewport = gfx::SizeF(1280, 720);
    snap->viewport_ok = true;
    auto f = std::make_unique<ArdiaFrameSnapshot>();
    f->frame_token = "F_MAIN";
    f->document_url = "https://example.test/";
    f->frame_size = gfx::SizeF(1280, 720);
    f->classified = true;
    f->dom_nodes.push_back(MakeDom(10, gfx::RectF(0, 0, 1280, 720), false, false));
    f->dom_nodes.push_back(MakeDom(11, gfx::RectF(20, 30, 100, 40), true, false));
    f->dom_nodes.push_back(MakeDom(12, gfx::RectF(20, 90, 200, 32), false, true));
    auto host_dom = MakeDom(13, gfx::RectF(40, 150, 400, 300), false, false, "F_CHILD");
    host_dom->has_client_rect = true;
    host_dom->client_rect = gfx::RectF(2, 2, 396, 296);
    f->dom_nodes.push_back(std::move(host_dom));

    auto root = MakeAx(1, 0, 10, "RootWebArea", "Example", "", "https://example.test/", {2, 3, 4});
    auto btn = MakeAx(2, 1, 11, "button", "Submit", "", "", {});
    btn->disabled = true;
    auto pwd = MakeAx(3, 1, 12, "textbox", "Password", "supersecret", "", {});
    auto iframe = MakeAx(4, 1, 13, "Iframe", "Embedded", "", "", {});
    f->ax_nodes.push_back(std::move(root));
    f->ax_nodes.push_back(std::move(btn));
    f->ax_nodes.push_back(std::move(pwd));
    f->ax_nodes.push_back(std::move(iframe));
    snap->frames.push_back(std::move(f));
    std::move(held_main_cb).Run(std::move(snap));
  }
  DrainTasks();

  assert(result.has_value() && result->has_value());
  assert(g_cdp_sends == 0);
  assert(main_seen_script_id == 77);
  assert(child_seen_script_id == -1);
  assert(main_allowed.size() == 1 && main_allowed[0] == "F_MAIN");
  assert(child_allowed.size() == 1 && child_allowed[0] == "F_CHILD");

  const ardia::PageModel& model = **result;
  assert(model.viewport.width() == 1280.0f && model.viewport.height() == 720.0f);
  assert(model.main_frame_id == "F_MAIN");
  assert(model.main_nav_seq == 42);
  assert(model.frames.size() == 2);
  assert(model.frames[1].session == "sess-child-1");
  assert(model.frames[1].reachable);
  assert(model.frames[1].host >= 0);

  const int btn_idx = model.Find(0, 11);
  assert(btn_idx >= 0 && model.items[btn_idx].disabled && model.items[btn_idx].interactive);
  const int pwd_idx = model.Find(0, 12);
  assert(pwd_idx >= 0 && model.items[pwd_idx].redacted && model.items[pwd_idx].value.empty());

  const int child_link = model.Find(1, 21);
  assert(child_link >= 0 && model.items[child_link].frame == 1);
  assert(std::abs(model.items[child_link].box.x() - 52.0f) < 0.1f);
  assert(std::abs(model.items[child_link].box.y() - 162.0f) < 0.1f);

  ardia::RefStore::CreateForWebContents(&wc);
  ardia::RefStore* refs = ardia::RefStore::FromWebContents(&wc);
  std::map<int, int> occluded;
  ardia::SnapshotRender render;
  base::DictValue rendered = ardia::RenderSnapshot(model, refs, occluded, render);
  assert(*rendered.FindString("frameId") == "F_MAIN");
  assert(rendered.FindInt("mainNavSeq") == 42);

  const std::string link_ref = refs->RefFor(model, child_link);
  ardia::PageModel moved = model;
  moved.items[child_link].dom = 999;
  moved.by_dom.erase({1, 21});
  moved.by_dom[{1, 999}] = child_link;
  auto healed = refs->Resolve(link_ref, moved);
  assert(healed.item == child_link && healed.rebound);

  children.clear();
  main_rwh.snapshot_handler =
      [](int32_t, uint32_t, uint32_t, uint32_t,
         const std::vector<std::string>&,
         content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        auto snap = std::make_unique<ArdiaPageSnapshot>();
        snap->viewport = gfx::SizeF(1280, 720);
        snap->viewport_ok = true;
        auto f = std::make_unique<ArdiaFrameSnapshot>();
        f->frame_token = "F_MAIN";
        f->document_url = "https://example.test/";
        f->classified = true;
        f->dom_nodes.push_back(MakeDom(10, gfx::RectF(0, 0, 1280, 720), false, false));
        f->ax_nodes.push_back(MakeAx(1, 0, 10, "RootWebArea", "Example", "", "https://example.test/", {}));
        snap->frames.push_back(std::move(f));
        std::move(cb).Run(std::move(snap));
      };
  ardia::PageReader no_sess_reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> no_sess_res;
  no_sess_reader.Read(base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
    no_sess_res = std::move(r);
  }));
  DrainTasks();
  assert(no_sess_res.has_value() && no_sess_res->has_value());
  assert((*no_sess_res)->frames[1].session.empty());
  assert(!(*no_sess_res)->frames[1].reachable);
}

void TestMojoOversizeDeadlineAndFallback() {
  content::WebContents wc;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  main_rfh.url = GURL("https://big.test/");
  wc.main_frame = &main_rfh;

  content::RenderWidgetHost main_rwh;
  main_rfh.widget_host = &main_rwh;
  main_rwh.snapshot_handler =
      [](int32_t, uint32_t, uint32_t, uint32_t,
         const std::vector<std::string>&,
         content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        auto snap = std::make_unique<ArdiaPageSnapshot>();
        snap->viewport = gfx::SizeF(800, 600);
        snap->viewport_ok = true;
        auto f = std::make_unique<ArdiaFrameSnapshot>();
        f->frame_token = "F_MAIN";
        f->document_url = "https://big.test/";
        f->dom_truncated = true;
        snap->frames.push_back(std::move(f));
        std::move(cb).Run(std::move(snap));
      };

  std::map<std::string, std::string> children;
  ardia::PageReader reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> result;
  reader.Read(base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
    result = std::move(r);
  }));
  DrainTasks();
  assert(result.has_value() && !result->has_value());
  assert(reader.failed_permanently());

  main_rwh.snapshot_handler =
      [](int32_t, uint32_t, uint32_t, uint32_t,
         const std::vector<std::string>&,
         content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        auto snap = std::make_unique<ArdiaPageSnapshot>();
        snap->viewport = gfx::SizeF(800, 600);
        snap->viewport_ok = true;
        auto f = std::make_unique<ArdiaFrameSnapshot>();
        f->frame_token = "F_MAIN";
        f->document_url = "https://big.test/";
        f->classified = true;
        f->ax_truncated = true;
        f->dom_nodes.push_back(MakeDom(10, gfx::RectF(0, 0, 800, 600), false, false));
        f->ax_nodes.push_back(MakeAx(1, 0, 10, "RootWebArea", "Slow", "", "https://big.test/", {}));
        snap->frames.push_back(std::move(f));
        std::move(cb).Run(std::move(snap));
      };
  g_cdp_sends = 0;
  g_cdp_handler = [](const std::string&, base::DictValue, ardia::CdpDone done,
                     const std::string&) {
    std::move(done).Run(base::unexpected("cdp fallback after ax timeout"));
  };
  std::string ax_attach_err;
  auto ax_cdp = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, &ax_attach_err);
  ardia::PageReader ax_timeout_reader(&wc, ax_cdp.get(), &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> ax_to_res;
  ax_timeout_reader.Read(
      base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
        ax_to_res = std::move(r);
      }));
  DrainTasks();
  assert(g_cdp_sends > 0);
  assert(ax_to_res.has_value() && !ax_to_res->has_value());
  assert(!ax_timeout_reader.failed_permanently());

  content::RenderFrameHost silent_child;
  silent_child.token = "F_SILENT";
  silent_child.url = GURL("https://silent.test/");
  silent_child.parent = &main_rfh;
  silent_child.cross_process = true;
  content::RenderWidgetHost silent_rwh;
  silent_child.widget_host = &silent_rwh;
  main_rfh.children.push_back(&silent_child);
  content::RenderWidgetHost::ArdiaPageSnapshotCallback silent_child_cb;
  silent_rwh.snapshot_handler =
      [&](int32_t, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>&,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        silent_child_cb = std::move(cb);
      };
  main_rwh.snapshot_handler =
      [](int32_t, uint32_t, uint32_t, uint32_t,
         const std::vector<std::string>&,
         content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        auto snap = std::make_unique<ArdiaPageSnapshot>();
        snap->viewport = gfx::SizeF(800, 600);
        snap->viewport_ok = true;
        auto f = std::make_unique<ArdiaFrameSnapshot>();
        f->frame_token = "F_MAIN";
        f->document_url = "https://big.test/";
        f->classified = true;
        f->dom_nodes.push_back(MakeDom(10, gfx::RectF(0, 0, 800, 600), false, false));
        f->ax_nodes.push_back(MakeAx(1, 0, 10, "RootWebArea", "Main", "", "https://big.test/", {}));
        snap->frames.push_back(std::move(f));
        std::move(cb).Run(std::move(snap));
      };
  ardia::PageReader silent_reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> silent_res;
  silent_reader.Read(
      base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
        silent_res = std::move(r);
      }));
  base::OneShotTimer::FireAll();
  DrainTasks();
  assert(silent_res.has_value() && silent_res->has_value());
  assert((*silent_res)->frames_truncated);
  main_rfh.children.clear();
  base::OneShotTimer::ClearAll();

  content::RenderWidgetHost::ArdiaPageSnapshotCallback stalled_cb;
  main_rwh.snapshot_handler =
      [&](int32_t, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>&,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        stalled_cb = std::move(cb);
      };
  g_cdp_sends = 0;
  g_cdp_handler = [](const std::string&, base::DictValue, ardia::CdpDone done,
                     const std::string&) {
    std::move(done).Run(base::unexpected("cdp fallback after deadline"));
  };
  std::string attach_err;
  auto fake_cdp = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, &attach_err);
  ardia::PageReader timeout_reader(&wc, fake_cdp.get(), &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> to_res;
  timeout_reader.Read(
      base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
        to_res = std::move(r);
      }));
  assert(g_cdp_sends == 0);
  base::OneShotTimer::FireAll();
  DrainTasks();
  assert(g_cdp_sends > 0);
  assert(to_res.has_value() && !to_res->has_value());
  base::OneShotTimer::ClearAll();
}

void TestMojoHitProbeDirectRemoteFrameAndDeadlineFallback() {
  content::WebContents wc;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  main_rfh.url = GURL("https://example.test/");

  content::RenderFrameHost remote_rfh;
  remote_rfh.token = "F_REMOTE";
  remote_rfh.url = GURL("https://remote.test/");
  remote_rfh.parent = &main_rfh;
  remote_rfh.cross_process = true;
  main_rfh.children.push_back(&remote_rfh);
  wc.main_frame = &main_rfh;

  content::RenderWidgetHost main_rwh;
  main_rfh.widget_host = &main_rwh;

  main_rwh.hit_probe_handler =
      [](double, double, int32_t, bool, int32_t,
         content::RenderWidgetHost::ArdiaHitProbeCallback cb) {
        auto res = std::make_unique<ArdiaHitProbeResult>();
        res->ok = true;
        res->hit_backend_node_id = 300;
        res->hit_frame_id = "F_MAIN";
        res->hit_node_name = "IFRAME";
        res->owned_frame_id = "F_REMOTE";
        std::move(cb).Run(std::move(res));
      };

  std::optional<base::expected<base::DictValue, std::string>> remote_reply;
  auto cancel_remote = ardia::StartHitProbe(
      &wc, 50.0, 60.0, 999,
      base::BindOnce([&](base::expected<base::DictValue, std::string> r) {
        remote_reply = std::move(r);
      }));
  DrainTasks();
  assert(remote_reply.has_value() && remote_reply->has_value());
  const base::DictValue* rf = (*remote_reply)->FindDict("remoteFrame");
  assert(rf && *rf->FindString("frameId") == "F_REMOTE");

  content::DevToolsAgentHost host;
  host.contents = &wc;
  content::DevToolsAgentHost::g_instance = &host;
  int raw_cdp_calls = 0;
  host.on_message = [&](content::DevToolsAgentHostClient*, std::string_view) {
    ++raw_cdp_calls;
  };
  content::RenderWidgetHost::ArdiaHitProbeCallback stalled_hit_cb;
  main_rwh.hit_probe_handler =
      [&](double, double, int32_t, bool, int32_t,
          content::RenderWidgetHost::ArdiaHitProbeCallback cb) {
        stalled_hit_cb = std::move(cb);
      };
  auto cancel_fb = ardia::StartHitProbe(
      &wc, 10.0, 20.0, std::nullopt,
      base::BindOnce([](base::expected<base::DictValue, std::string>) {}));
  assert(raw_cdp_calls == 0);
  base::OneShotTimer::FireAll();
  DrainTasks();
  assert(raw_cdp_calls == 1);
  cancel_fb.RunAndReset();
  DrainTasks();
  base::OneShotTimer::ClearAll();

  main_rwh.hit_probe_handler =
      [](double, double, int32_t, bool, int32_t,
         content::RenderWidgetHost::ArdiaHitProbeCallback cb) {
        auto res = std::make_unique<ArdiaHitProbeResult>();
        res->ok = false;
        res->error = "ardia: there's no node with that backendNodeId";
        std::move(cb).Run(std::move(res));
      };
  int overlay_cdp_calls = 0;
  host.on_message = [&](content::DevToolsAgentHostClient*, std::string_view) {
    ++overlay_cdp_calls;
  };
  auto cancel_overlay = ardia::StartHitProbe(
      &wc, 10.0, 20.0, 999,
      base::BindOnce([](base::expected<base::DictValue, std::string>) {}));
  DrainTasks();
  assert(overlay_cdp_calls == 1);
  cancel_overlay.RunAndReset();
  DrainTasks();
  base::OneShotTimer::ClearAll();

  main_rwh.hit_probe_handler =
      [](double, double, int32_t, bool, int32_t,
         content::RenderWidgetHost::ArdiaHitProbeCallback cb) {
        auto res = std::make_unique<ArdiaHitProbeResult>();
        res->ok = true;
        res->hit_backend_node_id = 10;
        res->hit_frame_id = std::string(300, 'X');
        std::move(cb).Run(std::move(res));
      };
  int bad_token_cdp_calls = 0;
  host.on_message = [&](content::DevToolsAgentHostClient*, std::string_view) {
    ++bad_token_cdp_calls;
  };
  auto cancel_bad_token = ardia::StartHitProbe(
      &wc, 10.0, 20.0, std::nullopt,
      base::BindOnce([](base::expected<base::DictValue, std::string>) {}));
  DrainTasks();
  assert(bad_token_cdp_calls == 1);
  cancel_bad_token.RunAndReset();
  DrainTasks();
  base::OneShotTimer::ClearAll();
  content::DevToolsAgentHost::g_instance = nullptr;
}

void TestMojoLargeChildListAndAggregateOopifBudget() {
  content::WebContents wc;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  main_rfh.url = GURL("https://list.test/");
  wc.main_frame = &main_rfh;

  content::RenderWidgetHost main_rwh;
  main_rfh.widget_host = &main_rwh;
  main_rwh.snapshot_handler =
      [](int32_t, uint32_t, uint32_t, uint32_t,
         const std::vector<std::string>&,
         content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        auto snap = std::make_unique<ArdiaPageSnapshot>();
        snap->viewport = gfx::SizeF(1280, 720);
        snap->viewport_ok = true;
        auto f = std::make_unique<ArdiaFrameSnapshot>();
        f->frame_token = "F_MAIN";
        f->document_url = "https://list.test/";
        f->classified = true;
        f->dom_nodes.push_back(MakeDom(10, gfx::RectF(0, 0, 1280, 720), false, false));
        std::vector<int32_t> many_children;
        many_children.reserve(4097);
        for (int32_t i = 0; i < 4097; ++i) {
          many_children.push_back(100 + i);
        }
        f->ax_nodes.push_back(
            MakeAx(1, 0, 10, "RootWebArea", "LargeList", "", "https://list.test/",
                   many_children));
        snap->frames.push_back(std::move(f));
        std::move(cb).Run(std::move(snap));
      };
  std::map<std::string, std::string> children;
  ardia::PageReader list_reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> list_res;
  list_reader.Read(base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
    list_res = std::move(r);
  }));
  DrainTasks();
  assert(list_res.has_value() && list_res->has_value());
  assert(!list_reader.failed_permanently());

  content::RenderFrameHost child1;
  child1.token = "F_C1";
  child1.url = GURL("https://c1.test/");
  child1.parent = &main_rfh;
  child1.cross_process = true;
  content::RenderWidgetHost rwh1;
  child1.widget_host = &rwh1;

  content::RenderFrameHost child2;
  child2.token = "F_C2";
  child2.url = GURL("https://c2.test/");
  child2.parent = &main_rfh;
  child2.cross_process = true;
  content::RenderWidgetHost rwh2;
  child2.widget_host = &rwh2;

  main_rfh.children = {&child1, &child2};
  children["F_C1"] = "S1";
  children["F_C2"] = "S2";

  content::RenderWidgetHost::ArdiaPageSnapshotCallback main_cb;
  main_rwh.snapshot_handler =
      [&](int32_t, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>&,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        main_cb = std::move(cb);
      };
  auto make_big_child = [](const std::string& token, const std::string& url,
                           int dom_count) {
    auto snap = std::make_unique<ArdiaPageSnapshot>();
    auto f = std::make_unique<ArdiaFrameSnapshot>();
    f->frame_token = token;
    f->document_url = url;
    f->classified = true;
    f->dom_nodes.reserve(static_cast<size_t>(dom_count));
    for (int i = 1; i <= dom_count; ++i) {
      f->dom_nodes.push_back(MakeDom(i, gfx::RectF(0, 0, 10, 10), false, false));
    }
    f->ax_nodes.push_back(MakeAx(1, 0, 1, "RootWebArea", token, "", url, {}));
    snap->frames.push_back(std::move(f));
    return snap;
  };
  rwh1.snapshot_handler =
      [&](int32_t, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>&,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        std::move(cb).Run(make_big_child("F_C1", "https://c1.test/", 6000));
      };
  rwh2.snapshot_handler =
      [&](int32_t, uint32_t, uint32_t, uint32_t,
          const std::vector<std::string>&,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        std::move(cb).Run(make_big_child("F_C2", "https://c2.test/", 6000));
      };

  ardia::PageReader agg_reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> agg_res;
  agg_reader.Read(base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
    agg_res = std::move(r);
  }));
  assert(static_cast<bool>(main_cb));
  auto main_snap = std::make_unique<ArdiaPageSnapshot>();
  main_snap->viewport = gfx::SizeF(1280, 720);
  main_snap->viewport_ok = true;
  auto mf = std::make_unique<ArdiaFrameSnapshot>();
  mf->frame_token = "F_MAIN";
  mf->document_url = "https://list.test/";
  mf->classified = true;
  mf->dom_nodes.push_back(MakeDom(10, gfx::RectF(0, 0, 1280, 720), false, false));
  mf->ax_nodes.push_back(MakeAx(1, 0, 10, "RootWebArea", "Main", "", "https://list.test/", {}));
  main_snap->frames.push_back(std::move(mf));
  std::move(main_cb).Run(std::move(main_snap));
  DrainTasks();
  assert(agg_res.has_value() && agg_res->has_value());
  assert((*agg_res)->frames_truncated);
  base::OneShotTimer::ClearAll();
}

}

int main() {
  TestMojoDirectSnapshotProvenanceSessionsAndHealing();
  TestMojoOversizeDeadlineAndFallback();
  TestMojoHitProbeDirectRemoteFrameAndDeadlineFallback();
  TestMojoLargeChildListAndAggregateOopifBudget();
  std::cout << "track c mojo snapshot scenarios passed\n";
  return 0;
}
