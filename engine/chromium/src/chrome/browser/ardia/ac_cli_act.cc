// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_act.h"

#include <deque>
#include <memory>
#include <optional>
#include <string>
#include <utility>

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "build/build_config.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/gfx/geometry/size.h"
#include "url/gurl.h"

namespace ardia {
namespace {

constexpr base::TimeDelta kActPresentationCap = base::Milliseconds(500);
constexpr base::TimeDelta kActExtraBudget = base::Seconds(15);

bool KeyNeedsCharEvent(std::string_view key, int modifiers) {
  if ((modifiers & (2 | 4)) != 0) {
    return false;
  }
  return key == "Enter" || key.size() == 1;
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
    if (op_id_) {
      FinishCliOp(op_id_);
    }
  }

 private:
  ActOp(content::WebContents* contents, ActArgs args, ActDone done)
      : content::WebContentsObserver(contents),
        args_(std::move(args)),
        done_(std::move(done)) {}

  void Begin() {
    ++CliCounts().acts;
    content::WebContents* contents = web_contents();
    if (std::optional<std::string> refused =
            CliReadRefusal(contents, args_.allow_file_pages)) {
      return Fail(*refused);
    }
    if (!args_.owner.empty()) {
      op_id_ = RegisterCliOp(
          args_.owner,
          base::BindOnce(&ActOp::Fail, weak_factory_.GetWeakPtr(),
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

    RefStore::CreateForWebContents(contents);
    cursors_.before_url = SafePageUrl(contents->GetLastCommittedURL());
    cursors_.before_main_nav_seq = RefStore::MainNavSeqOf(contents);
    cursors_.console_cursor = CurrentConsoleCursor(contents);
    cursors_.network_cursor = CurrentNetworkCursor(contents);
    if (args_.since_gen.has_value()) {
      cursors_.page_since_gen = args_.since_gen;
    } else if (const uint64_t latest = PageDeltaCache::LatestGenOf(contents);
               latest > 0) {
      cursors_.page_since_gen = latest;
    }

    std::string error;
    cdp_ = CdpSession::Attach(
        contents, CdpAccess{.allow_file_pages = args_.allow_file_pages},
        &error);
    if (!cdp_) {
      return Fail(error);
    }
    cdp_->SetEventSink(
        base::BindRepeating(&ActOp::OnCdpEvent, weak_factory_.GetWeakPtr()));
    cdp_->Send("Page.enable", base::DictValue(),
               base::BindOnce(&ActOp::OnPageEnabled,
                              weak_factory_.GetWeakPtr()));
  }

  void PolicyChanged() {
    if (std::optional<std::string> refused =
            CliReadRefusal(web_contents(), args_.allow_file_pages)) {
      Fail(*refused);
    }
  }

  void OnCdpEvent(const std::string& method,
                  base::DictValue params,
                  const std::string&,
                  size_t,
                  bool) {
    if (finished_ || method != "Page.javascriptDialogOpening" ||
        js_dialog_.has_value()) {
      return;
    }
    ActDialog dialog;
    if (const std::string* type = params.FindString("type")) {
      dialog.type = ClippedUtf8(*type, 32);
    }
    if (const std::string* msg = params.FindString("message")) {
      dialog.message = ClippedUtf8(*msg, 512);
    }
    if (const std::string* url = params.FindString("url")) {
      dialog.url = SafePageUrl(GURL(*url));
    }
    if (const std::string* prompt = params.FindString("defaultPrompt")) {
      dialog.default_prompt = ClippedUtf8(*prompt, 256);
    }
    js_dialog_ = std::move(dialog);
    if (settling_) {
      settling_ = false;
      cancel_child_.RunAndReset();
      StartObserve();
    }
  }

  void OnPageEnabled(CdpResult) {
    if (finished_) {
      return;
    }
    switch (args_.action) {
      case ActAction::kClick:
        return RunClick(true);
      case ActAction::kType:
        if (!args_.ref.empty() || args_.point.has_value()) {
          return RunClick(false);
        }
        return RunTypeClear();
      case ActAction::kPress:
        if (!args_.ref.empty() || args_.point.has_value()) {
          return RunClick(false);
        }
        return RunPressKey(args_.key, args_.code, args_.modifiers, true);
      case ActAction::kNavigate:
        return RunNavigate();
    }
  }

  void RunClick(bool final_action) {
    TabOpArgs click;
    click.kind = TabOpKind::kClick;
    click.owner = args_.owner;
    click.ref = args_.ref;
    click.point = args_.point;
    click.force = args_.force;
    click.button = final_action ? args_.button : "left";
    click.click_count = final_action ? args_.click_count : 1;
    click.modifiers = final_action ? args_.modifiers : 0;
    click.allow_file_pages = args_.allow_file_pages;
    cancel_child_ = StartTabOpCallback(
        web_contents(), std::move(click),
        base::BindOnce(&ActOp::OnClickDone, weak_factory_.GetWeakPtr(),
                       final_action));
  }

  void OnClickDone(bool final_action,
                   base::expected<base::DictValue, std::string> outcome) {
    cancel_child_.Release();
    if (finished_) {
      return;
    }
    if (!outcome.has_value()) {
      if (std::optional<std::string> refused =
              CliReadRefusal(web_contents(), args_.allow_file_pages)) {
        return Fail(*refused);
      }
      base::DictValue details;
      details.Set("clicked", false);
      details.Set("reason", outcome.error());
      action_details_ = std::move(details);
      input_delivered_ = false;
      ++CliCounts().acts_not_delivered;
      return StartObserve();
    }
    const bool clicked = outcome->FindBool("clicked").value_or(false);
    action_details_ = std::move(*outcome);
    if (!clicked) {
      input_delivered_ = false;
      ++CliCounts().acts_not_delivered;
      return StartObserve();
    }
    if (final_action) {
      input_delivered_ = true;
      return StartSettle();
    }
    if (args_.action == ActAction::kType) {
      return RunTypeClear();
    }
    RunPressKey(args_.key, args_.code, args_.modifiers, true);
  }

  void RunTypeClear() {
    if (!args_.clear) {
      return RunInsertText();
    }
#if BUILDFLAG(IS_MAC)
    const int select_all_mod = 4;
#else
    const int select_all_mod = 2;
#endif
    queued_keys_.clear();
    queued_keys_.push_back(
        KeyEventParams("rawKeyDown", "a", "KeyA", select_all_mod));
    queued_keys_.push_back(
        KeyEventParams("keyUp", "a", "KeyA", select_all_mod));
    queued_keys_.push_back(
        KeyEventParams("rawKeyDown", "Backspace", "Backspace", 0));
    queued_keys_.push_back(
        KeyEventParams("keyUp", "Backspace", "Backspace", 0));
    PumpQueuedKeys(base::BindOnce(&ActOp::RunInsertText,
                                  weak_factory_.GetWeakPtr()));
  }

  void PumpQueuedKeys(base::OnceClosure then) {
    if (finished_) {
      return;
    }
    if (queued_keys_.empty()) {
      std::move(then).Run();
      return;
    }
    base::DictValue next = std::move(queued_keys_.front());
    queued_keys_.pop_front();
    cdp_->Send("Input.dispatchKeyEvent", std::move(next),
               base::BindOnce(&ActOp::OnQueuedKeyDone,
                              weak_factory_.GetWeakPtr(), std::move(then)));
  }

  void OnQueuedKeyDone(base::OnceClosure then, CdpResult result) {
    if (finished_) {
      return;
    }
    if (!result.has_value()) {
      return ActionFailed(result.error());
    }
    PumpQueuedKeys(std::move(then));
  }

  void RunInsertText() {
    if (args_.text.empty()) {
      if (args_.submit) {
        return RunPressKey("Enter", "Enter", 0, true);
      }
      input_delivered_ = true;
      return StartSettle();
    }
    cdp_->Send("Input.insertText", base::DictValue().Set("text", args_.text),
               base::BindOnce(&ActOp::OnTextInserted,
                              weak_factory_.GetWeakPtr()));
  }

  void OnTextInserted(CdpResult result) {
    if (finished_) {
      return;
    }
    if (!result.has_value()) {
      return ActionFailed(result.error());
    }
    if (args_.submit) {
      return RunPressKey("Enter", "Enter", 0, true);
    }
    input_delivered_ = true;
    StartSettle();
  }

  void RunPressKey(const std::string& key,
                   const std::string& code,
                   int modifiers,
                   bool final_step) {
    queued_keys_.clear();
    queued_keys_.push_back(KeyEventParams("rawKeyDown", key, code, modifiers));
    if (KeyNeedsCharEvent(key, modifiers)) {
      queued_keys_.push_back(KeyEventParams("char", key, code, modifiers));
    }
    queued_keys_.push_back(KeyEventParams("keyUp", key, code, modifiers));
    PumpQueuedKeys(base::BindOnce(&ActOp::OnKeySequenceDone,
                                  weak_factory_.GetWeakPtr(), final_step));
  }

  void OnKeySequenceDone(bool final_step) {
    if (finished_) {
      return;
    }
    if (final_step) {
      input_delivered_ = true;
      StartSettle();
    }
  }

  void RunNavigate() {
    cdp_->Send("Page.navigate", base::DictValue().Set("url", args_.url),
               base::BindOnce(&ActOp::OnNavigated, weak_factory_.GetWeakPtr()));
  }

  void OnNavigated(CdpResult result) {
    if (finished_) {
      return;
    }
    if (!result.has_value()) {
      return ActionFailed(result.error());
    }
    if (const std::string* err = result->FindString("errorText");
        err && !err->empty()) {
      return ActionFailed(*err);
    }
    input_delivered_ = true;
    StartSettle();
  }

  void ActionFailed(const std::string& reason) {
    base::DictValue details;
    details.Set("reason", ClippedUtf8(reason, 200));
    action_details_ = std::move(details);
    input_delivered_ = false;
    ++CliCounts().acts_not_delivered;
    StartObserve();
  }

  void StartSettle() {
    if (finished_) {
      return;
    }
    if (!args_.settle || js_dialog_.has_value()) {
      return StartPresentation();
    }
    if (std::optional<std::string> refused =
            CliReadRefusal(web_contents(), args_.allow_file_pages)) {
      return Fail(*refused);
    }
    settling_ = true;
    cancel_child_ = StartSettleOpCallback(
        web_contents(), args_.settle_args,
        base::BindOnce(&ActOp::OnSettled, weak_factory_.GetWeakPtr()));
  }

  void OnSettled(base::expected<base::DictValue, std::string> outcome) {
    cancel_child_.Release();
    if (finished_ || !settling_) {
      return;
    }
    settling_ = false;
    if (outcome.has_value()) {
      settle_summary_ = std::move(*outcome);
    }
    StartPresentation();
  }

  void StartPresentation() {
    if (finished_) {
      return;
    }
    if (js_dialog_.has_value() || !input_delivered_) {
      presented_ = false;
      return StartObserve();
    }
    content::RenderFrameHost* main = web_contents()->GetPrimaryMainFrame();
    content::RenderWidgetHost* widget =
        main ? main->GetRenderWidgetHost() : nullptr;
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
    if (!waiting_presentation_ || finished_) {
      return;
    }
    waiting_presentation_ = false;
    presentation_timer_.Stop();
    presented_ = presented;
    StartObserve();
  }

  void StartObserve() {
    if (finished_) {
      return;
    }
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) {
      return Fail("the tab closed");
    }
    if (std::optional<std::string> refused =
            CliReadRefusal(contents, args_.allow_file_pages)) {
      return Fail(*refused);
    }
    if (auto console =
            ConsoleDelta(contents, cursors_.console_cursor.seq,
                         cursors_.console_cursor.generation > 0
                             ? std::optional<double>(
                                   cursors_.console_cursor.generation)
                             : std::nullopt,
                         args_.console_limit);
        console.has_value()) {
      console_delta_ = std::move(*console);
    }
    if (auto network =
            NetworkDelta(contents, cursors_.network_cursor.seq,
                         cursors_.network_cursor.generation > 0
                             ? std::optional<double>(
                                   cursors_.network_cursor.generation)
                             : std::nullopt,
                         args_.network_limit);
        network.has_value()) {
      network_delta_ = std::move(*network);
    }
    if (!args_.observe_page || js_dialog_.has_value()) {
      return Complete(std::nullopt);
    }
    TabOpArgs delta;
    delta.kind = TabOpKind::kPageDelta;
    delta.owner = args_.owner;
    delta.since_gen = cursors_.page_since_gen;
    delta.max_refs = args_.max_refs;
    delta.max_text = args_.max_text;
    delta.interactive_only = args_.interactive_only;
    delta.whole_page = args_.whole_page;
    delta.occlusion = args_.occlusion;
    delta.max_delta_bytes = args_.max_delta_bytes;
    delta.allow_file_pages = args_.allow_file_pages;
    cancel_child_ = StartTabOpCallback(
        contents, std::move(delta),
        base::BindOnce(&ActOp::OnPageDelta, weak_factory_.GetWeakPtr()));
  }

  void OnPageDelta(base::expected<base::DictValue, std::string> outcome) {
    cancel_child_.Release();
    if (finished_) {
      return;
    }
    if (outcome.has_value()) {
      Complete(std::move(*outcome));
    } else {
      Complete(std::nullopt);
    }
  }

  void Complete(std::optional<base::DictValue> page_delta) {
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) {
      return Fail("the tab closed");
    }
    const std::string after_url = SafePageUrl(contents->GetLastCommittedURL());
    const std::string after_title =
        ClippedUtf8(base::UTF16ToUTF8(contents->GetTitle()), 512);
    const uint64_t after_nav_seq = RefStore::MainNavSeqOf(contents);
    Finish(AssembleActReply(
        args_.action, input_delivered_, presented_, cursors_, after_url,
        after_title, after_nav_seq, std::move(action_details_),
        std::move(settle_summary_), std::move(js_dialog_),
        std::move(console_delta_), std::move(network_delta_),
        std::move(page_delta), args_.allow_file_pages));
  }

  void Fail(const std::string& why) {
    ++CliCounts().acts_failed;
    Finish(base::unexpected(why));
  }

  void Finish(base::expected<base::DictValue, std::string> outcome) {
    if (finished_) {
      return;
    }
    finished_ = true;
    settling_ = false;
    waiting_presentation_ = false;
    deadline_.Stop();
    presentation_timer_.Stop();
    cancel_child_.RunAndReset();
    drawing_.RunAndReset();
    cdp_.reset();
    Observe(nullptr);
    if (done_) {
      std::move(done_).Run(std::move(outcome));
    }
    weak_factory_.InvalidateWeakPtrs();
    base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE, this);
  }

  ActArgs args_;
  ActDone done_;
  ActCursors cursors_;
  int op_id_ = 0;
  bool finished_ = false;
  bool input_delivered_ = false;
  bool presented_ = false;
  bool settling_ = false;
  bool waiting_presentation_ = false;
  std::optional<ActDialog> js_dialog_;
  std::optional<base::DictValue> action_details_;
  std::optional<base::DictValue> settle_summary_;
  std::deque<base::DictValue> queued_keys_;
  base::DictValue console_delta_;
  base::DictValue network_delta_;
  base::ScopedClosureRunner drawing_;
  base::ScopedClosureRunner cancel_child_;
  std::unique_ptr<CliPolicyWatch> policy_;
  std::unique_ptr<CdpSession> cdp_;
  base::OneShotTimer deadline_;
  base::OneShotTimer presentation_timer_;
  base::WeakPtrFactory<ActOp> weak_factory_{this};
};

}

void StartActOp(content::WebContents* contents, ActArgs args, Reply out) {
  std::ignore = StartActOpCallback(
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

base::ScopedClosureRunner StartActOpCallback(content::WebContents* contents,
                                             ActArgs args,
                                             ActDone done) {
  return ActOp::Start(contents, std::move(args), std::move(done));
}

}
