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

void TestMojoDirectSnapshotParityAndNavigationEpoch() {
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

  int32_t seen_script_id = -999;
  main_rwh.snapshot_handler =
      [&](int32_t excluded_script_id, uint32_t, uint32_t, uint32_t,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        seen_script_id = excluded_script_id;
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
        std::move(cb).Run(std::move(snap));
      };

  child_rwh.snapshot_handler =
      [&](int32_t, uint32_t, uint32_t, uint32_t,
          content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        auto snap = std::make_unique<ArdiaPageSnapshot>();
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
  ardia::PageReader reader(&wc, nullptr, &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> result;
  reader.Read(base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
    result = std::move(r);
  }));
  DrainTasks();

  assert(result.has_value());
  assert(result->has_value());
  assert(g_cdp_sends == 0);
  assert(seen_script_id == 77);

  const ardia::PageModel& model = **result;
  assert(model.main_frame_id == "F_MAIN");
  assert(model.main_nav_seq == 42);
  assert(model.frames.size() == 2);
  assert(model.frames[1].host >= 0);

  const int btn_idx = model.Find(0, 11);
  assert(btn_idx >= 0);
  assert(model.items[btn_idx].role == "button");
  assert(model.items[btn_idx].name == "Submit");
  assert(model.items[btn_idx].disabled);
  assert(model.items[btn_idx].interactive);
  assert(std::abs(model.items[btn_idx].box.x() - 20.0f) < 0.01f);

  const int pwd_idx = model.Find(0, 12);
  assert(pwd_idx >= 0);
  assert(model.items[pwd_idx].redacted);
  assert(model.items[pwd_idx].value.empty());

  const int child_link = model.Find(1, 21);
  assert(child_link >= 0);
  assert(model.items[child_link].frame == 1);
  assert(model.items[child_link].role == "link");
  assert(model.items[child_link].name == "Open Child");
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
  auto resolved = refs->Resolve(link_ref, model);
  assert(resolved.item == child_link);
  assert(!resolved.rebound);

  ardia::PageModel moved = model;
  moved.items[child_link].dom = 999;
  moved.by_dom.erase({1, 21});
  moved.by_dom[{1, 999}] = child_link;
  auto healed = refs->Resolve(link_ref, moved);
  assert(healed.item == child_link);
  assert(healed.rebound);
}

void TestMojoOversizeAndFallback() {
  content::WebContents wc;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  main_rfh.url = GURL("https://big.test/");
  wc.main_frame = &main_rfh;

  content::RenderWidgetHost main_rwh;
  main_rfh.widget_host = &main_rwh;
  main_rwh.snapshot_handler =
      [](int32_t, uint32_t, uint32_t, uint32_t,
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
         content::RenderWidgetHost::ArdiaPageSnapshotCallback cb) {
        std::move(cb).Run(nullptr);
      };
  g_cdp_sends = 0;
  g_cdp_handler = [](const std::string&, base::DictValue, ardia::CdpDone done,
                     const std::string&) {
    std::move(done).Run(base::unexpected("cdp fallback invoked"));
  };
  std::string attach_err;
  auto fake_cdp = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, &attach_err);
  ardia::PageReader fallback_reader(&wc, fake_cdp.get(), &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> fb_res;
  fallback_reader.Read(
      base::BindOnce([&](base::expected<ardia::PageModel, std::string> r) {
        fb_res = std::move(r);
      }));
  DrainTasks();
  assert(g_cdp_sends > 0);
  assert(fb_res.has_value() && !fb_res->has_value());
}

void TestMojoHitProbeDirectAndFallback() {
  content::WebContents wc;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  main_rfh.url = GURL("https://example.test/");
  wc.main_frame = &main_rfh;

  content::RenderWidgetHost main_rwh;
  main_rfh.widget_host = &main_rwh;

  int32_t probe_script_id = -1;
  main_rwh.hit_probe_handler =
      [&](double x, double y, int32_t target, bool has_target,
          int32_t excluded_script_id,
          content::RenderWidgetHost::ArdiaHitProbeCallback cb) {
        assert(x == 50.0 && y == 60.0);
        assert(has_target && target == 100);
        probe_script_id = excluded_script_id;
        auto res = std::make_unique<ArdiaHitProbeResult>();
        res->ok = true;
        res->hit_backend_node_id = 200;
        res->hit_frame_id = "F_MAIN";
        res->hit_node_name = "SPAN";
        res->has_target_result = true;
        res->occluded = true;
        res->target_found = true;

        auto a0 = std::make_unique<ArdiaHitAncestor>();
        a0->backend_node_id = 200;
        a0->node_name = "SPAN";
        auto a1 = std::make_unique<ArdiaHitAncestor>();
        a1->backend_node_id = 201;
        a1->node_name = "BUTTON";
        a1->click_types = {"click", "pointerdown"};
        res->ancestors.push_back(std::move(a0));
        res->ancestors.push_back(std::move(a1));
        std::move(cb).Run(std::move(res));
      };

  g_page_script_id = 88;
  std::optional<base::expected<base::DictValue, std::string>> reply;
  auto cancel = ardia::StartHitProbe(
      &wc, 50.0, 60.0, 100,
      base::BindOnce([&](base::expected<base::DictValue, std::string> r) {
        reply = std::move(r);
      }));
  DrainTasks();
  assert(probe_script_id == 88);
  assert(reply.has_value() && reply->has_value());
  assert((*reply)->FindBool("occluded") == true);
  assert((*reply)->FindBool("hasClickListener") == true);
  const base::DictValue* listener = (*reply)->FindDict("listener");
  assert(listener && listener->FindInt("backendNodeId") == 201);
  const base::DictValue* blocked = (*reply)->FindDict("blockedBy");
  assert(blocked && blocked->FindInt("backendNodeId") == 200);
  assert(*blocked->FindString("nodeName") == "SPAN");

  content::DevToolsAgentHost host;
  host.contents = &wc;
  content::DevToolsAgentHost::g_instance = &host;
  int raw_cdp_calls = 0;
  host.on_message = [&](content::DevToolsAgentHostClient*, std::string_view) {
    ++raw_cdp_calls;
  };
  main_rwh.hit_probe_handler =
      [](double, double, int32_t, bool, int32_t,
         content::RenderWidgetHost::ArdiaHitProbeCallback cb) {
        std::move(cb).Run(nullptr);
      };
  auto cancel_fb = ardia::StartHitProbe(
      &wc, 10.0, 20.0, std::nullopt,
      base::BindOnce([](base::expected<base::DictValue, std::string>) {}));
  DrainTasks();
  assert(raw_cdp_calls == 1);
  cancel_fb.RunAndReset();
  DrainTasks();
  content::DevToolsAgentHost::g_instance = nullptr;
}

}

int main() {
  TestMojoDirectSnapshotParityAndNavigationEpoch();
  TestMojoOversizeAndFallback();
  TestMojoHitProbeDirectAndFallback();
  std::cout << "track c mojo snapshot scenarios passed\n";
  return 0;
}
