// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_settle_internal.h"

#include <optional>
#include <utility>
#include <vector>

#include "base/functional/callback_helpers.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_tab_probe_cache.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"

namespace ardia {
namespace {

constexpr char kIdleScript[] =
    "new Promise(r=>requestIdleCallback(d=>r(d.didTimeout),{timeout:1000}))";

}

SettleRequests::SettleRequests() = default;

SettleRequests::~SettleRequests() = default;

bool SettleRequests::Attach(const std::string& parent,
                            const std::string& child,
                            const std::string& target_id) {
  if (child.empty() || (!parent.empty() && !parents_.contains(parent))) {
    return false;
  }
  if (!parents_.contains(child) && parents_.size() >= kMaxSettleSessions) {
    return false;
  }
  parents_[child] = parent;
  if (!target_id.empty()) {
    targets_[child] = target_id;
  }
  return true;
}

std::string SettleRequests::ExternalKey(const std::string& session,
                                        const std::string& request) const {
  if (session.empty()) {
    return request;
  }
  auto target = targets_.find(session);
  if (target == targets_.end() || target->second.empty()) {
    return std::string();
  }
  return "target:" + target->second + ":" + request;
}

std::string SettleRequests::CanonicalKey(const std::string& session,
                                         const std::string& request) const {
  if (session.empty()) {
    return request;
  }
  const std::string ext = ExternalKey(session, request);
  if (!ext.empty()) {
    return ext;
  }
  return "session:" + session + ":" + request;
}

void SettleRequests::MarkCompleted(const std::string& key) {
  if (key.empty() || !completed_.insert(key).second) {
    return;
  }
  completed_order_.push_back(key);
  if (completed_order_.size() > kMaxSettleCompleted) {
    completed_.erase(completed_order_.front());
    completed_order_.pop_front();
  }
}

bool SettleRequests::WasCompleted(const std::string& session,
                                  const std::string& request) const {
  return completed_.contains(CanonicalKey(session, request));
}

size_t SettleRequests::Detach(const std::string& session) {
  if (session.empty()) {
    return 0;
  }
  size_t purged = 0;
  std::vector<std::string> pending = {session};
  while (!pending.empty()) {
    const std::string current = std::move(pending.back());
    pending.pop_back();
    for (const auto& [child, parent] : parents_) {
      if (parent == current && child != current) {
        pending.push_back(child);
      }
    }
    parents_.erase(current);
    purged += setup_pending_.erase(current);
    auto target = targets_.find(current);
    if (target != targets_.end()) {
      const std::string prefix = "target:" + target->second + ":";
      auto root = by_session_.find(std::string());
      if (root != by_session_.end()) {
        for (auto it = root->second.begin(); it != root->second.end();) {
          if (it->first.starts_with(prefix)) {
            MarkCompleted(it->first);
            it = root->second.erase(it);
            --size_;
            ++purged;
          } else {
            ++it;
          }
        }
        if (root->second.empty()) {
          by_session_.erase(root);
        }
      }
    }
    auto requests = by_session_.find(current);
    if (requests != by_session_.end()) {
      for (const auto& [req, _] : requests->second) {
        MarkCompleted(CanonicalKey(current, req));
      }
      purged += requests->second.size();
      size_ -= requests->second.size();
      by_session_.erase(requests);
    }
    if (target != targets_.end()) {
      targets_.erase(target);
    }
  }
  return purged;
}

bool SettleRequests::Add(const std::string& session,
                         const std::string& request,
                         base::TimeTicks now) {
  if (!session.empty() && !parents_.contains(session)) {
    return false;
  }
  if (Contains(session, request) || WasCompleted(session, request)) {
    return false;
  }
  if (size_ >= kMaxSettleRequests) {
    overflowed_ = true;
    return false;
  }
  by_session_[session][request] = now;
  ++size_;
  return true;
}

size_t SettleRequests::Seed(
    const std::map<std::string, base::TimeTicks>& initial) {
  size_t added = 0;
  for (const auto& [request, since] : initial) {
    if (Add(std::string(), request, since)) {
      ++added;
    }
  }
  return added;
}

void SettleRequests::SetupStarted(const std::string& session, int steps) {
  if (Tracks(session)) {
    setup_pending_[session] += steps;
  }
}

bool SettleRequests::SetupAnswered(const std::string& session,
                                   bool succeeded) {
  auto pending = setup_pending_.find(session);
  if (pending == setup_pending_.end()) {
    return true;
  }
  if (--pending->second <= 0) {
    setup_pending_.erase(pending);
  }
  return succeeded;
}

bool SettleRequests::Contains(const std::string& session,
                              const std::string& request) const {
  auto requests = by_session_.find(session);
  if (requests != by_session_.end() && requests->second.contains(request)) {
    return true;
  }
  if (!session.empty()) {
    const std::string ext = ExternalKey(session, request);
    if (!ext.empty()) {
      auto root = by_session_.find(std::string());
      if (root != by_session_.end() && root->second.contains(ext)) {
        return true;
      }
    }
    return false;
  }
  if (request.starts_with("target:")) {
    for (const auto& [child, tid] : targets_) {
      const std::string prefix = "target:" + tid + ":";
      if (request.starts_with(prefix)) {
        auto child_reqs = by_session_.find(child);
        if (child_reqs != by_session_.end() &&
            child_reqs->second.contains(request.substr(prefix.size()))) {
          return true;
        }
      }
    }
  }
  return false;
}

bool SettleRequests::Finish(const std::string& session,
                            const std::string& request) {
  auto requests = by_session_.find(session);
  if (requests != by_session_.end() && requests->second.erase(request)) {
    --size_;
    if (requests->second.empty()) {
      by_session_.erase(requests);
    }
    MarkCompleted(CanonicalKey(session, request));
    return true;
  }
  if (!session.empty()) {
    const std::string ext = ExternalKey(session, request);
    if (!ext.empty()) {
      auto root = by_session_.find(std::string());
      if (root != by_session_.end() && root->second.erase(ext)) {
        --size_;
        if (root->second.empty()) {
          by_session_.erase(root);
        }
        MarkCompleted(ext);
        return true;
      }
    }
    return false;
  }
  if (request.starts_with("target:")) {
    for (const auto& [child, tid] : targets_) {
      const std::string prefix = "target:" + tid + ":";
      if (request.starts_with(prefix)) {
        auto child_reqs = by_session_.find(child);
        if (child_reqs != by_session_.end() &&
            child_reqs->second.erase(request.substr(prefix.size()))) {
          --size_;
          if (child_reqs->second.empty()) {
            by_session_.erase(child_reqs);
          }
          MarkCompleted(request);
          return true;
        }
      }
    }
  }
  return false;
}

int SettleRequests::Count(base::TimeDelta long_request,
                          int* long_lived,
                          std::optional<base::TimeTicks>* next_expiry) const {
  int counted = 0;
  *long_lived = 0;
  for (const auto& [session, requests] : by_session_) {
    int session_long = 0;
    counted +=
        CountSettleInflight(requests, long_request, &session_long, next_expiry);
    *long_lived += session_long;
  }
  return counted;
}

base::DictValue SettleAutoAttachParams() {
  return base::DictValue()
      .Set("autoAttach", true)
      .Set("waitForDebuggerOnStart", false)
      .Set("flatten", true)
      .Set("filter", IframeOnlyTargetFilter());
}

base::DictValue SettleWorldParams(const std::string& frame_token) {
  return base::DictValue()
      .Set("frameId", frame_token)
      .Set("worldName", "ardia-settle")
      .Set("grantUniveralAccess", false);
}

bool AttachSettleChild(CdpSession* cdp,
                       SettleRequests& requests,
                       const std::string& session,
                       const base::DictValue& params,
                       SettleStepDone step_done) {
  const std::string* child = params.FindString("sessionId");
  const base::DictValue* info = params.FindDict("targetInfo");
  const std::string* type = info ? info->FindString("type") : nullptr;
  const std::string* target_id = info ? info->FindString("targetId") : nullptr;
  if (child && type && *type == "iframe" &&
      requests.Attach(session, *child, target_id ? *target_id : std::string())) {
    requests.SetupStarted(*child, 2);
    const auto report = [](SettleStepDone done, std::string session,
                           CdpResult result) {
      done.Run(std::move(session), std::move(result));
    };
    cdp->Send("Target.setAutoAttach", SettleAutoAttachParams(),
              base::BindOnce(report, step_done, *child), *child);
    cdp->Send("Network.enable", base::DictValue(),
              base::BindOnce(report, step_done, *child), *child);
    return true;
  }
  if (child && !child->empty()) {
    cdp->Send("Target.detachFromTarget",
              base::DictValue().Set("sessionId", *child),
              base::DoNothingAs<void(CdpResult)>(), session);
  }
  return false;
}

base::DictValue SettleIdleEvalParams(int context) {
  return base::DictValue()
      .Set("expression", kIdleScript)
      .Set("contextId", context)
      .Set("awaitPromise", true)
      .Set("returnByValue", true)
      .Set("silent", true);
}

int CountSettleInflight(const std::map<std::string, base::TimeTicks>& inflight,
                        base::TimeDelta long_request,
                        int* long_lived,
                        std::optional<base::TimeTicks>* next_expiry) {
  const base::TimeTicks now = base::TimeTicks::Now();
  int counted = 0;
  *long_lived = 0;
  for (const auto& [key, since] : inflight) {
    if (now - since >= long_request) {
      ++*long_lived;
    } else {
      ++counted;
      if (next_expiry) {
        const base::TimeTicks expiry = since + long_request;
        if (!*next_expiry || expiry < **next_expiry) {
          *next_expiry = expiry;
        }
      }
    }
  }
  return counted;
}

const char* SettleWaitingOn(bool settled,
                            bool loading,
                            bool network_busy,
                            bool idle_phase,
                            bool frame_phase) {
  if (settled) {
    return nullptr;
  }
  return loading        ? "navigation"
         : network_busy ? "network"
         : idle_phase   ? "idle"
         : frame_phase  ? "frame"
                        : "quiet";
}

std::string SettleFrameToken(content::WebContents* contents) {
  content::RenderFrameHost* main = contents->GetPrimaryMainFrame();
  return main ? main->GetDevToolsFrameToken().ToString() : std::string();
}

base::DictValue BuildSettleDict(const SettleSummary& summary) {
  base::DictValue out;
  out.Set("settled", summary.settled);
  out.Set("waitedMs", static_cast<double>(summary.waited_ms));
  if (!summary.settled) {
    out.Set("timedOut", true);
    if (summary.waiting_on) {
      out.Set("waitingOn", summary.waiting_on);
    }
  }
  out.Set("navigations", base::DictValue()
                             .Set("pending", summary.pending_navigations)
                             .Set("seen", summary.navigations_seen));
  out.Set("network",
          base::DictValue()
              .Set("inflight", summary.inflight)
              .Set("longLived", summary.long_lived)
              .Set("seen", summary.requests_seen)
              .Set("tracked", summary.network_tracked)
              .Set("eventsDropped",
                   static_cast<double>(summary.events_dropped)));
  out.Set("idle", summary.idle);
  out.Set("frame", summary.frame);
  out.Set("loops", summary.loops);
  if (summary.quiet_at_ms) {
    out.Set("quietAtMs", static_cast<double>(*summary.quiet_at_ms));
  }
  out.Set("idleMs", static_cast<double>(summary.idle_ms));
  out.Set("frameMs", static_cast<double>(summary.frame_ms));
  if (!summary.allow_file_pages) {
    out.Set("allowFilePages", false);
  }
  return out;
}

void StartSettleOp(content::WebContents* contents, SettleArgs args, Reply out) {
  std::ignore = StartSettleOpCallback(
      contents, std::move(args),
      base::BindOnce(
          [](Reply out, base::expected<base::DictValue, std::string> outcome) {
            if (outcome.has_value()) {
              out.Send(std::move(outcome.value()));
            } else {
              out.Error(outcome.error());
            }
          },
          std::move(out)))
                    .Release();
}

}

AC_ARGS_CALL(ac_cli_wait_settled) {
  ardia::Reply out = call.TakeReply();
  std::optional<int> tab = call.args().FindInt("tab");
  content::WebContents* contents = tab ? ardia::TabWithId(*tab) : nullptr;
  if (!contents || contents->IsBeingDestroyed()) {
    return out.Error("no such tab");
  }
  ardia::SettleArgs args;
  args.owner = call.String("owner");
  if (!args.owner.empty() && !ardia::ValidCliOwner(args.owner)) {
    return out.Error("bad owner");
  }
  const auto read_ms = [&](const char* key, int low, int high,
                           base::TimeDelta* into) {
    std::optional<int> ms = call.args().FindInt(key);
    if (!ms) {
      return true;
    }
    if (*ms < low || *ms > high) {
      return false;
    }
    *into = base::Milliseconds(*ms);
    return true;
  };
  if (!read_ms("timeoutMs", 100, 60000, &args.timeout) ||
      !read_ms("quietMs", 0, 5000, &args.quiet) ||
      !read_ms("longRequestMs", 500, 60000, &args.long_request)) {
    return out.Error(
        "timeoutMs must be 100 to 60000, quietMs 0 to 5000 and longRequestMs "
        "500 to 60000");
  }
  if (std::optional<int> inflight = call.args().FindInt("maxInflight")) {
    if (*inflight < 0 || *inflight > 16) {
      return out.Error("maxInflight must be 0 to 16");
    }
    args.max_inflight = *inflight;
  }
  args.idle = call.Bool("idle", true);
  args.frame = call.Bool("frame", true);
  args.allow_file_pages = call.Bool("allowFilePages", true);
  ardia::StartSettleOp(contents, std::move(args), std::move(out));
}
