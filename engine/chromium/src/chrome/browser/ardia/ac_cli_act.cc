// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_act.h"

#include <algorithm>
#include <deque>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <tuple>
#include <utility>

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/gfx/geometry/size.h"

namespace ardia {
namespace {

constexpr base::TimeDelta kActPresentationCap = base::Milliseconds(500);
constexpr base::TimeDelta kActExtraBudget = base::Seconds(15);

std::set<content::WebContents*>& ActiveActTabs() {
  static std::set<content::WebContents*> active;
  return active;
}

class ActOp : public content::WebContentsObserver {
 public:
  static base::ScopedClosureRunner Start(content::WebContents* contents,
                                         ActArgs args,
                                         ActDone done) {
    ActOp* op = new ActOp(contents, std::move(args), std::move(done));
    base::WeakPtr<ActOp> weak = op->weak_factory_.GetWeakPtr();
    op->Begin();
    return base::ScopedClosureRunner(
        base::BindOnce(&ActOp::Fail, weak, std::string("cancelled")));
  }

  void WebContentsDestroyed() override { Fail("the tab closed"); }

  void PrimaryMainFrameRenderProcessGone(
      base::TerminationStatus status) override {
    Fail("the page's process went away");
  }

  ~ActOp() override {
    ReleaseTabLock();
    if (op_id_) FinishCliOp(op_id_);
  }

 private:
  ActOp(content::WebContents* contents, ActArgs args, ActDone done)
      : content::WebContentsObserver(contents),
        args_(std::move(args)),
        done_(std::move(done)) {}

  void ReleaseTabLock() {
    if (locked_tab_) {
      ActiveActTabs().erase(locked_tab_);
      locked_tab_ = nullptr;
    }
  }

  void Begin() {
    ++CliCounts().acts;
    content::WebContents* contents = web_contents();
    if (auto refused = CliReadRefusal(contents, args_.allow_file_pages)) return Fail(*refused);
    if (ActiveActTabs().contains(contents)) {
      return Fail("another tabs.act is already running on this tab");
    }
    ActiveActTabs().insert(contents);
    locked_tab_ = contents;
    if (!args_.owner.empty()) {
      op_id_ = RegisterCliOp(
          args_.owner, base::BindOnce(&ActOp::Fail, weak_factory_.GetWeakPtr(),
                                      std::string("cancelled")));
    }
    policy_ = std::make_unique<CliPolicyWatch>(
        contents, base::BindRepeating(&ActOp::PolicyChanged,
                                      weak_factory_.GetWeakPtr()));
    drawing_ = contents->IncrementCapturerCount(gfx::Size(), true, false, false);
    deadline_.Start(
        FROM_HERE, args_.settle_args.timeout + kActExtraBudget,
        base::BindOnce(&ActOp::Fail, base::Unretained(this),
                       std::string("the action didn't finish in time")));
    cursors_ = CaptureActCursors(contents, args_);

    std::string error;
    cdp_ = CdpSession::Attach(
        contents, CdpAccess{.allow_file_pages = args_.allow_file_pages},
        &error);
    if (!cdp_) return Fail(error);
    cdp_->SetEventSink(
        base::BindRepeating(&ActOp::OnCdpEvent, weak_factory_.GetWeakPtr()));
    cdp_->Send("Page.enable", base::DictValue(),
               base::BindOnce(&ActOp::OnPageEnabled, weak_factory_.GetWeakPtr()));
  }

  void PolicyChanged() {
    if (auto refused = CliReadRefusal(web_contents(), args_.allow_file_pages)) Fail(*refused);
  }

  void OnCdpEvent(const std::string& method,
                  base::DictValue params,
                  const std::string& session,
                  size_t,
                  bool) {
    if (finished_) return;
    if (method == "Target.attachedToTarget") {
      const std::string* child = params.FindString("sessionId");
      const base::DictValue* info = params.FindDict("targetInfo");
      const std::string* type = info ? info->FindString("type") : nullptr;
      const std::string* target_id = info ? info->FindString("targetId") : nullptr;
      if (args_.settle && child && !child->empty() && type &&
          *type == "iframe" && child_targets_.size() < 32 &&
          child_targets_.emplace(*child, target_id ? *target_id : std::string()).second) {
        if (!dispatched_) arming_pending_ += 2;
        cdp_->Send("Network.enable", base::DictValue(),
                   base::BindOnce(&ActOp::OnArmStep, weak_factory_.GetWeakPtr()), *child);
        cdp_->Send("Target.setAutoAttach", ActAutoAttachParams(),
                   base::BindOnce(&ActOp::OnArmStep, weak_factory_.GetWeakPtr()), *child);
      }
      return;
    }
    if (method == "Target.detachedFromTarget") {
      if (HandleActTargetDetach(params, &child_targets_, &in_flight_requests_,
                                finish_settle_request_) && waiting_action_net_) {
        CheckActionNet();
      }
      return;
    }
    if (method == "Network.requestWillBeSent") {
      TrackActRequestStart(params, session, child_targets_,
                           &in_flight_requests_, &action_requests_seen_,
                           start_settle_request_);
      return;
    }
    if (method == "Network.loadingFinished" || method == "Network.loadingFailed") {
      if (const std::string* id = params.FindString("requestId")) {
        const std::string key = ActRequestKey(session, child_targets_, *id);
        in_flight_requests_.erase(key);
        if (finish_settle_request_) finish_settle_request_.Run(key);
        if (waiting_action_net_) CheckActionNet();
      }
      return;
    }
    if (method != "Page.javascriptDialogOpening" || js_dialog_.has_value()) return;
    js_dialog_ = ParseActDialog(web_contents(), params);
    if (acting_ && dispatch_sent_) {
      input_delivered_ = true;
      if (final_step_dispatched_) {
        action_ok_ = true;
      } else {
        action_ok_ = false;
        action_details_ = base::DictValue().Set("reason", "interrupted by dialog");
      }
    } else if (!input_delivered_) {
      ++CliCounts().acts_not_delivered;
    }
    acting_ = dispatch_sent_ = final_step_dispatched_ = false;
    settling_ = waiting_action_net_ = waiting_presentation_ = observing_ = false;
    start_settle_request_.Reset();
    finish_settle_request_.Reset();
    queued_keys_.clear();
    action_net_timer_.Stop();
    presentation_timer_.Stop();
    ++child_epoch_;
    cancel_child_.RunAndReset();
    Complete(std::nullopt);
  }

  void OnPageEnabled(CdpResult) {
    if (finished_ || js_dialog_.has_value()) return;
    if (args_.settle) {
      arming_pending_ = 2;
      cdp_->Send("Network.enable", base::DictValue(),
                 base::BindOnce(&ActOp::OnArmStep, weak_factory_.GetWeakPtr()));
      cdp_->Send("Target.setAutoAttach", ActAutoAttachParams(),
                 base::BindOnce(&ActOp::OnArmStep, weak_factory_.GetWeakPtr()));
      return;
    }
    DispatchAction();
  }

  void OnArmStep(CdpResult) {
    if (finished_ || js_dialog_.has_value() || dispatched_) return;
    if (--arming_pending_ <= 0) DispatchAction();
  }

  void DispatchAction() {
    if (finished_ || dispatched_) return;
    dispatched_ = true;
    acting_ = true;
    switch (args_.action) {
      case ActAction::kClick:
        return RunClick(true);
      case ActAction::kType:
        return (!args_.ref.empty() || args_.point.has_value()) ? RunClick(false)
                                                               : RunTypeClear();
      case ActAction::kPress:
        return (!args_.ref.empty() || args_.point.has_value())
                   ? RunClick(false)
                   : RunPressKey(args_.key, args_.code, args_.modifiers, true);
      case ActAction::kNavigate:
        return RunNavigate();
    }
  }

  void InstallChild(uint64_t epoch, base::ScopedClosureRunner runner) {
    if (!finished_ && child_epoch_ == epoch) cancel_child_ = std::move(runner);
    else std::ignore = runner.Release();
  }
  void OnClickInputDispatched(bool final_action) {
    if (finished_ || !acting_) return;
    dispatch_sent_ = true;
    if (final_action) final_step_dispatched_ = true;
  }
  void RunClick(bool final_action) {
    const uint64_t epoch = ++child_epoch_;
    InstallChild(epoch, StartTabOpCallback(
        web_contents(),
        BuildActClickArgs(args_, final_action,
            base::BindRepeating(&ActOp::OnClickInputDispatched,
                                weak_factory_.GetWeakPtr(), final_action)),
        base::BindOnce(&ActOp::OnClickDone, weak_factory_.GetWeakPtr(), final_action)));
  }

  void OnClickDone(bool final_action,
                   base::expected<base::DictValue, std::string> outcome) {
    ++child_epoch_;
    std::ignore = cancel_child_.Release();
    if (finished_ || !acting_) return;
    if (!outcome.has_value()) {
      if (auto refused = CliReadRefusal(web_contents(), args_.allow_file_pages)) {
        return Fail(*refused);
      }
      base::DictValue details;
      details.Set("clicked", false);
      details.Set("reason", outcome.error());
      action_details_ = std::move(details);
      acting_ = false;
      input_delivered_ = false;
      ++CliCounts().acts_not_delivered;
      return StartObserve();
    }
    const bool clicked = outcome->FindBool("clicked").value_or(false);
    action_details_ = std::move(*outcome);
    if (!clicked) {
      acting_ = false;
      input_delivered_ = false;
      ++CliCounts().acts_not_delivered;
      return StartObserve();
    }
    if (final_action) {
      acting_ = false;
      input_delivered_ = true;
      action_ok_ = true;
      return StartSettle();
    }
    input_delivered_ = true;
    if (args_.action == ActAction::kType) return RunTypeClear();
    RunPressKey(args_.key, args_.code, args_.modifiers, true);
  }

  void RunTypeClear() {
    if (auto refused = FocusedFrameRefusal(web_contents(), args_.allow_file_pages))
      return Fail(*refused);
    if (!args_.clear) return RunInsertText();
    queued_keys_ = BuildActClearKeys();
    PumpQueuedKeys(base::BindOnce(&ActOp::OnClearDone, weak_factory_.GetWeakPtr()), false);
  }
  void OnClearDone() {
    if (!finished_ && acting_) {
      clear_sent_ = true;
      RunInsertText();
    }
  }
  void PumpQueuedKeys(base::OnceClosure then, bool final_step) {
    if (finished_ || !acting_) return;
    if (auto refused = FocusedFrameRefusal(web_contents(), args_.allow_file_pages))
      return Fail(*refused);
    if (queued_keys_.empty()) return std::move(then).Run();
    base::DictValue next = std::move(queued_keys_.front());
    queued_keys_.pop_front();
    dispatch_sent_ = true;
    if (final_step) final_step_dispatched_ = true;
    cdp_->Send("Input.dispatchKeyEvent", std::move(next),
               base::BindOnce(&ActOp::OnQueuedKeyDone,
                              weak_factory_.GetWeakPtr(), std::move(then), final_step));
  }
  void OnQueuedKeyDone(base::OnceClosure then, bool final_step, CdpResult result) {
    if (finished_ || !acting_) return;
    if (!result.has_value()) return ActionFailed(result.error());
    input_delivered_ = true;
    PumpQueuedKeys(std::move(then), final_step);
  }
  void RunInsertText() {
    if (auto refused = FocusedFrameRefusal(web_contents(), args_.allow_file_pages))
      return Fail(*refused);
    if (args_.text.empty()) {
      if (args_.submit) return RunPressKey("Enter", "Enter", 0, true);
      acting_ = false;
      action_ok_ = input_delivered_;
      if (!input_delivered_) ++CliCounts().acts_not_delivered;
      return StartSettle();
    }
    dispatch_sent_ = true;
    if (!args_.submit) final_step_dispatched_ = true;
    cdp_->Send("Input.insertText", base::DictValue().Set("text", args_.text),
               base::BindOnce(&ActOp::OnTextInserted, weak_factory_.GetWeakPtr()));
  }
  void OnTextInserted(CdpResult result) {
    if (finished_ || !acting_) return;
    if (!result.has_value()) return ActionFailed(result.error());
    text_inserted_ = true;
    input_delivered_ = true;
    if (args_.submit) return RunPressKey("Enter", "Enter", 0, true);
    acting_ = false;
    action_ok_ = true;
    StartSettle();
  }
  void RunPressKey(const std::string& key,
                   const std::string& code,
                   int modifiers,
                   bool final_step) {
    if (auto refused = FocusedFrameRefusal(web_contents(), args_.allow_file_pages))
      return Fail(*refused);
    queued_keys_ = BuildActPressKeys(key, code, modifiers);
    PumpQueuedKeys(base::BindOnce(&ActOp::OnKeySequenceDone,
                                  weak_factory_.GetWeakPtr(), final_step), final_step);
  }
  void OnKeySequenceDone(bool final_step) {
    if (!finished_ && acting_ && final_step) {
      acting_ = false;
      input_delivered_ = true;
      action_ok_ = true;
      StartSettle();
    }
  }
  void RunNavigate() {
    dispatch_sent_ = true;
    final_step_dispatched_ = true;
    cdp_->Send("Page.navigate", base::DictValue().Set("url", args_.url),
               base::BindOnce(&ActOp::OnNavigated, weak_factory_.GetWeakPtr()));
  }

  void OnNavigated(CdpResult result) {
    if (finished_ || !acting_) return;
    if (!result.has_value()) return ActionFailed(result.error());
    if (const std::string* err = result->FindString("errorText");
        err && !err->empty()) return ActionFailed(*err);
    acting_ = false;
    input_delivered_ = true;
    action_ok_ = true;
    StartSettle();
  }
  void ActionFailed(const std::string& reason) {
    acting_ = dispatch_sent_ = final_step_dispatched_ = action_ok_ = false;
    action_details_ = base::DictValue().Set("reason", ClippedUtf8(reason, 200));
    input_delivered_ = input_delivered_ || text_inserted_ || clear_sent_;
    if (!input_delivered_) ++CliCounts().acts_not_delivered;
    StartObserve();
  }

  void StartSettle() {
    if (finished_) return;
    if (!args_.settle || js_dialog_.has_value()) return StartPresentation();
    if (auto refused = CliReadRefusal(web_contents(), args_.allow_file_pages)) {
      return Fail(*refused);
    }
    settle_started_ = base::TimeTicks::Now();
    settle_deadline_ = settle_started_ + args_.settle_args.timeout;
    CheckActionNet();
  }

  void CheckActionNet() {
    if (finished_ || js_dialog_.has_value()) return;
    int long_lived = 0;
    std::optional<base::TimeTicks> next_expiry;
    const int active = CountActInflight(
        in_flight_requests_, args_.settle_args.long_request, &long_lived,
        &next_expiry);
    if (active <= args_.settle_args.max_inflight) {
      waiting_action_net_ = false;
      action_net_timer_.Stop();
      return BeginSettleChild();
    }
    const base::TimeTicks now = base::TimeTicks::Now();
    if (now >= settle_deadline_) {
      waiting_action_net_ = false;
      action_net_timer_.Stop();
      settle_summary_ = BuildActTimeoutSettle(
          (now - settle_started_).InMilliseconds(), active, long_lived,
          action_requests_seen_, args_.allow_file_pages);
      return StartPresentation();
    }
    waiting_action_net_ = true;
    const base::TimeTicks wake =
        next_expiry ? std::min(*next_expiry, settle_deadline_) : settle_deadline_;
    action_net_timer_.Start(
        FROM_HERE, std::max(base::TimeDelta(), wake - now),
        base::BindOnce(&ActOp::CheckActionNet, weak_factory_.GetWeakPtr()));
  }

  void BeginSettleChild() {
    if (finished_ || js_dialog_.has_value()) return StartPresentation();
    const base::TimeTicks now = base::TimeTicks::Now();
    const base::TimeDelta remaining = settle_deadline_ - now;
    if (remaining <= base::TimeDelta()) {
      int long_lived = 0;
      const int active = CountActInflight(
          in_flight_requests_, args_.settle_args.long_request, &long_lived,
          nullptr);
      settle_summary_ = BuildActTimeoutSettle(
          (now - settle_started_).InMilliseconds(), active, long_lived,
          action_requests_seen_, args_.allow_file_pages);
      return StartPresentation();
    }
    settling_ = true;
    start_settle_request_.Reset();
    finish_settle_request_.Reset();
    SettleArgs child_args = args_.settle_args;
    child_args.timeout = remaining;
    child_args.initial_inflight = in_flight_requests_;
    child_args.start_inflight_out = &start_settle_request_;
    child_args.finish_inflight_out = &finish_settle_request_;
    const uint64_t epoch = ++child_epoch_;
    InstallChild(
        epoch,
        StartSettleOpCallback(
            web_contents(), std::move(child_args),
            base::BindOnce(&ActOp::OnSettled, weak_factory_.GetWeakPtr())));
  }

  void OnSettled(base::expected<base::DictValue, std::string> outcome) {
    ++child_epoch_;
    std::ignore = cancel_child_.Release();
    start_settle_request_.Reset();
    finish_settle_request_.Reset();
    if (finished_ || !settling_) return;
    settling_ = false;
    if (outcome.has_value()) settle_summary_ = std::move(*outcome);
    StartPresentation();
  }

  void StartPresentation() {
    if (finished_) return;
    if (js_dialog_.has_value() || !input_delivered_) {
      presented_ = false;
      return StartObserve();
    }
    content::RenderFrameHost* main = web_contents()->GetPrimaryMainFrame();
    content::RenderWidgetHost* widget = main ? main->GetRenderWidgetHost() : nullptr;
    if (!widget) {
      presented_ = false;
      return StartObserve();
    }
    waiting_presentation_ = true;
    presentation_timer_.Start(
        FROM_HERE, kActPresentationCap,
        base::BindOnce(&ActOp::OnPresented, weak_factory_.GetWeakPtr(), false));
    widget->ForceRedrawAndNotifyPresentation(
        base::BindOnce(&ActOp::OnPresented, weak_factory_.GetWeakPtr()));
  }

  void OnPresented(bool presented) {
    if (!waiting_presentation_ || finished_) return;
    waiting_presentation_ = false;
    presentation_timer_.Stop();
    presented_ = presented;
    StartObserve();
  }

  void StartObserve() {
    if (finished_) return;
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) return Fail("the tab closed");
    if (auto refused = CliReadRefusal(contents, args_.allow_file_pages)) return Fail(*refused);
    if (!args_.observe_page || js_dialog_.has_value()) return Complete(std::nullopt);
    observing_ = true;
    const uint64_t epoch = ++child_epoch_;
    InstallChild(epoch, StartTabOpCallback(
        contents, BuildActPageDeltaArgs(args_, cursors_),
        base::BindOnce(&ActOp::OnPageDelta, weak_factory_.GetWeakPtr())));
  }

  void OnPageDelta(base::expected<base::DictValue, std::string> outcome) {
    ++child_epoch_;
    std::ignore = cancel_child_.Release();
    if (!finished_ && observing_) {
      observing_ = false;
      Complete(outcome.has_value() ? std::optional<base::DictValue>(std::move(*outcome)) : std::nullopt);
    }
  }

  void Complete(std::optional<base::DictValue> page_delta) {
    auto result = BuildFinalActOutcome(
        web_contents(), args_, cursors_, action_ok_, input_delivered_, presented_,
        std::move(action_details_), std::move(settle_summary_),
        std::move(js_dialog_), std::move(page_delta));
    if (!result.has_value()) return Fail(result.error());
    Finish(std::move(*result));
  }

  void Fail(const std::string& why) {
    ++CliCounts().acts_failed;
    Finish(base::unexpected(why));
  }

  void Finish(base::expected<base::DictValue, std::string> outcome) {
    if (finished_) return;
    finished_ = true;
    acting_ = settling_ = waiting_action_net_ = waiting_presentation_ = observing_ = false;
    start_settle_request_.Reset();
    finish_settle_request_.Reset();
    deadline_.Stop();
    action_net_timer_.Stop();
    presentation_timer_.Stop();
    ++child_epoch_;
    cancel_child_.RunAndReset();
    drawing_.RunAndReset();
    cdp_.reset();
    ReleaseTabLock();
    Observe(nullptr);
    if (done_) std::move(done_).Run(std::move(outcome));
    weak_factory_.InvalidateWeakPtrs();
    base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE, this);
  }

  ActArgs args_;
  ActDone done_;
  ActCursors cursors_;
  content::WebContents* locked_tab_ = nullptr;
  int op_id_ = 0;
  uint64_t child_epoch_ = 0;
  bool finished_ = false;
  bool dispatched_ = false;
  bool acting_ = false;
  bool dispatch_sent_ = false;
  bool final_step_dispatched_ = false;
  bool action_ok_ = false;
  int arming_pending_ = 0;
  std::map<std::string, std::string> child_targets_;
  bool clear_sent_ = false;
  bool text_inserted_ = false;
  bool input_delivered_ = false;
  bool presented_ = false;
  bool settling_ = false;
  bool waiting_action_net_ = false;
  bool waiting_presentation_ = false;
  bool observing_ = false;
  int action_requests_seen_ = 0;
  base::TimeTicks settle_started_;
  base::TimeTicks settle_deadline_;
  std::map<std::string, base::TimeTicks> in_flight_requests_;
  base::RepeatingCallback<void(const std::string&, base::TimeTicks)> start_settle_request_;
  base::RepeatingCallback<void(const std::string&)> finish_settle_request_;
  std::optional<ActDialog> js_dialog_;
  std::optional<base::DictValue> action_details_;
  std::optional<base::DictValue> settle_summary_;
  std::deque<base::DictValue> queued_keys_;
  base::ScopedClosureRunner drawing_;
  base::ScopedClosureRunner cancel_child_;
  std::unique_ptr<CliPolicyWatch> policy_;
  std::unique_ptr<CdpSession> cdp_;
  base::OneShotTimer deadline_;
  base::OneShotTimer action_net_timer_;
  base::OneShotTimer presentation_timer_;
  base::WeakPtrFactory<ActOp> weak_factory_{this};
};

}

base::ScopedClosureRunner StartActOpCallback(content::WebContents* contents,
                                             ActArgs args,
                                             ActDone done) {
  return ActOp::Start(contents, std::move(args), std::move(done));
}

}
