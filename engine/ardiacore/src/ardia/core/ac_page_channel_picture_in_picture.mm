#include "ardia/core/ac_page_channel.h"

#include <algorithm>
#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/task/bind_post_task.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "mojo/public/cpp/bindings/callback_helpers.h"
#include "ardia/core/ac_content_hooks.h"
#include "services/network/public/mojom/permissions_policy/permissions_policy_feature.mojom.h"

namespace ardiacore {

namespace {

constexpr size_t kMaxPictureInPictureChildFrames = 16;
constexpr base::TimeDelta kChildFrameDeadline = base::Seconds(2);

}

PictureInPictureRoute PageChannel::EnterPictureInPictureForClick(
    std::optional<base::TimeTicks> click,
    base::OnceCallback<void(bool)> element_opened) {
  if (!click || !MainDocumentUnchangedSince(*click)) {
    return PictureInPictureRoute::kNone;
  }
  const uint64_t search = ++picture_in_picture_search_;
  picture_in_picture_opened_in_ = content::GlobalRenderFrameHostId();
  picture_in_picture_player_.reset();
  CancelPictureInPictureSearches();
  if (content::ArdiaMainFrameHandlesEnterPictureInPicture(&GetWebContents())) {
    content::MediaSession::Get(&GetWebContents())->EnterPictureInPicture();
    return PictureInPictureRoute::kMediaSession;
  }
  mojom::ACPage* page = MainPage();
  if (!page) {
    return PictureInPictureRoute::kNone;
  }
  auto opened = mojo::WrapCallbackWithDefaultInvokeIfNotRun(
      base::BindPostTaskToCurrentDefault(base::BindOnce(
          [](base::WeakPtr<PageChannel> channel, uint64_t search,
             base::TimeTicks click,
             base::OnceCallback<void(bool)> element_opened, bool entered) {
            std::move(element_opened)
                .Run(entered && channel &&
                     channel->PictureInPictureStillOpen(search, click));
          },
          weak_factory_.GetWeakPtr(), search, *click,
          std::move(element_opened))),
      false);
  page->PictureInPictureDocument(base::BindOnce(
      &PageChannel::EnterPictureInPictureInDocument, weak_factory_.GetWeakPtr(),
      search, GetWebContents().GetPrimaryMainFrame()->GetGlobalId(), *click,
      std::move(opened)));
  return PictureInPictureRoute::kElement;
}

bool PageChannel::PictureInPictureStillOpen(uint64_t search,
                                            base::TimeTicks click) {
  content::RenderFrameHost* frame =
      content::RenderFrameHost::FromID(picture_in_picture_opened_in_);
  return search == picture_in_picture_search_ && frame && frame->IsActive() &&
         content::WebContents::FromRenderFrameHost(frame) ==
             &GetWebContents() &&
         MainDocumentUnchangedSince(click) &&
         FrameDocumentUnchangedSince(frame, click) &&
         GetWebContents().HasPictureInPictureVideo() &&
         picture_in_picture_player_ &&
         content::ArdiaPictureInPicturePlayer(&GetWebContents()) ==
             picture_in_picture_player_;
}

bool PageChannel::NotePictureInPictureOpenedIn(
    content::GlobalRenderFrameHostId frame,
    std::optional<int32_t> player) {
  if (!player) {
    return false;
  }
  const content::MediaPlayerId opened(frame, *player);
  if (content::ArdiaPictureInPicturePlayer(&GetWebContents()) != opened) {
    return false;
  }
  picture_in_picture_opened_in_ = frame;
  picture_in_picture_player_ = opened;
  return true;
}

void PageChannel::CancelPictureInPictureSearches() {
  pending_child_attempt_ = 0;
  if (child_picture_in_picture_page_) {
    child_picture_in_picture_page_->CancelPictureInPictureForUser();
    child_picture_in_picture_page_.reset();
  }
  if (mojom::ACPage* page = MainPage()) {
    page->CancelPictureInPictureForUser();
  }
}

void PageChannel::EnterPictureInPictureInDocument(
    uint64_t search,
    content::GlobalRenderFrameHostId frame,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    const std::optional<std::string>& document) {
  if (search != picture_in_picture_search_ ||
      GetWebContents().GetPrimaryMainFrame()->GetGlobalId() != frame ||
      !MainDocumentUnchangedSince(click)) {
    std::move(opened).Run(false);
    return;
  }
  mojom::ACPage* page = document ? MainPage() : nullptr;
  if (!page) {
    EnterPictureInPictureInChildFrames(search,
                                       PictureInPictureChildFrames(click), 0,
                                       click, std::move(opened));
    return;
  }
  page->EnterPictureInPictureForUser(
      *document, mojo::WrapCallbackWithDefaultInvokeIfNotRun(
                     base::BindPostTaskToCurrentDefault(base::BindOnce(
                         &PageChannel::MainDocumentEnteredPictureInPicture,
                         weak_factory_.GetWeakPtr(), search, click,
                         std::move(opened))),
                     std::optional<int32_t>()));
}

void PageChannel::MainDocumentEnteredPictureInPicture(
    uint64_t search,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    std::optional<int32_t> player) {
  if (search != picture_in_picture_search_) {
    std::move(opened).Run(false);
    return;
  }
  if (player) {
    std::move(opened).Run(NotePictureInPictureOpenedIn(
        GetWebContents().GetPrimaryMainFrame()->GetGlobalId(), player));
    return;
  }
  if (!MainDocumentUnchangedSince(click)) {
    std::move(opened).Run(false);
    return;
  }
  EnterPictureInPictureInChildFrames(search, PictureInPictureChildFrames(click),
                                     0, click, std::move(opened));
}

bool PageChannel::ChildFrameMayEnterPictureInPicture(
    content::RenderFrameHost* frame,
    base::TimeTicks click) {
  return frame && !frame->IsInPrimaryMainFrame() &&
         !frame->IsNestedWithinFencedFrame() &&
         frame->IsFeatureEnabled(
             network::mojom::PermissionsPolicyFeature::kPictureInPicture) &&
         FrameDocumentUnchangedSince(frame, click);
}

std::vector<content::GlobalRenderFrameHostId>
PageChannel::PictureInPictureChildFrames(base::TimeTicks click) {
  std::vector<std::pair<base::TimeTicks, content::GlobalRenderFrameHostId>>
      playing;
  std::vector<content::GlobalRenderFrameHostId> frames;
  GetWebContents().GetPrimaryMainFrame()->ForEachRenderFrameHost(
      [&](content::RenderFrameHost* frame) {
        if (!ChildFrameMayEnterPictureInPicture(frame, click)) {
          return;
        }
        auto players = playing_video_.find(frame->GetGlobalId());
        if (players == playing_video_.end() || players->second.empty()) {
          frames.push_back(frame->GetGlobalId());
          return;
        }
        base::TimeTicks latest;
        for (const auto& [player, since] : players->second) {
          latest = std::max(latest, since);
        }
        playing.emplace_back(latest, frame->GetGlobalId());
      });
  std::ranges::stable_sort(playing, std::greater<>{},
                           [](const auto& entry) { return entry.first; });
  std::vector<content::GlobalRenderFrameHostId> ordered;
  for (const auto& [since, frame] : playing) {
    ordered.push_back(frame);
  }
  ordered.insert(ordered.end(), frames.begin(), frames.end());
  if (ordered.size() > kMaxPictureInPictureChildFrames) {
    ordered.resize(kMaxPictureInPictureChildFrames);
  }
  return ordered;
}

void PageChannel::EnterPictureInPictureInChildFrames(
    uint64_t search,
    std::vector<content::GlobalRenderFrameHostId> frames,
    size_t next,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened) {
  if (search != picture_in_picture_search_) {
    std::move(opened).Run(false);
    return;
  }
  for (; next < frames.size() && MainDocumentUnchangedSince(click); ++next) {
    content::RenderFrameHost* frame =
        content::RenderFrameHost::FromID(frames[next]);
    if (!ChildFrameMayEnterPictureInPicture(frame, click)) {
      continue;
    }
    child_picture_in_picture_page_ = PageOf(frame);
    if (!child_picture_in_picture_page_) {
      continue;
    }
    child_picture_in_picture_page_->PictureInPictureDocument(
        mojo::WrapCallbackWithDefaultInvokeIfNotRun(
            base::BindPostTaskToCurrentDefault(base::BindOnce(
                &PageChannel::EnterPictureInPictureInChildFrame,
                weak_factory_.GetWeakPtr(), search, ArmChildFrameDeadline(),
                std::move(frames), next, click, std::move(opened))),
            std::optional<std::string>()));
    return;
  }
  pending_child_attempt_ = 0;
  child_picture_in_picture_page_.reset();
  std::move(opened).Run(false);
}

uint64_t PageChannel::ArmChildFrameDeadline() {
  pending_child_attempt_ = ++child_attempts_;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&PageChannel::ChildFrameAttemptTimedOut,
                     weak_factory_.GetWeakPtr(), pending_child_attempt_),
      kChildFrameDeadline);
  return pending_child_attempt_;
}

void PageChannel::ChildFrameAttemptTimedOut(uint64_t attempt) {
  if (attempt != pending_child_attempt_) {
    return;
  }
  timed_out_child_attempt_ = attempt;
  pending_child_attempt_ = 0;
  if (child_picture_in_picture_page_) {
    child_picture_in_picture_page_->CancelPictureInPictureForUser();
    child_picture_in_picture_page_.reset();
  }
}

void PageChannel::EnterPictureInPictureInChildFrame(
    uint64_t search,
    uint64_t attempt,
    std::vector<content::GlobalRenderFrameHostId> frames,
    size_t index,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    const std::optional<std::string>& document) {
  const bool timed_out = attempt == timed_out_child_attempt_;
  if (!timed_out && attempt != pending_child_attempt_) {
    std::move(opened).Run(false);
    return;
  }
  content::RenderFrameHost* frame =
      content::RenderFrameHost::FromID(frames[index]);
  if (timed_out || search != picture_in_picture_search_ || !document ||
      !child_picture_in_picture_page_ ||
      !MainDocumentUnchangedSince(click) ||
      !ChildFrameMayEnterPictureInPicture(frame, click)) {
    EnterPictureInPictureInChildFrames(search, std::move(frames), index + 1,
                                       click, std::move(opened));
    return;
  }
  child_picture_in_picture_page_->EnterPictureInPictureForUser(
      *document,
      mojo::WrapCallbackWithDefaultInvokeIfNotRun(
          base::BindPostTaskToCurrentDefault(base::BindOnce(
              &PageChannel::ChildFrameEnteredPictureInPicture,
              weak_factory_.GetWeakPtr(), search, ArmChildFrameDeadline(),
              std::move(frames), index, click, std::move(opened))),
          std::optional<int32_t>()));
}

void PageChannel::ChildFrameEnteredPictureInPicture(
    uint64_t search,
    uint64_t attempt,
    std::vector<content::GlobalRenderFrameHostId> frames,
    size_t index,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    std::optional<int32_t> player) {
  const bool timed_out = attempt == timed_out_child_attempt_;
  if ((!timed_out && attempt != pending_child_attempt_) ||
      search != picture_in_picture_search_) {
    std::move(opened).Run(false);
    return;
  }
  pending_child_attempt_ = 0;
  if (player && !timed_out) {
    std::move(opened).Run(NotePictureInPictureOpenedIn(frames[index], player));
    return;
  }
  EnterPictureInPictureInChildFrames(search, std::move(frames), index + 1,
                                     click, std::move(opened));
}

void PageChannel::MediaStartedPlaying(const MediaPlayerInfo& video_type,
                                      const content::MediaPlayerId& id) {
  if (video_type.has_video) {
    playing_video_[id.frame_routing_id][id.player_id] = base::TimeTicks::Now();
  } else {
    ForgetPlayingVideo(id);
  }
}

void PageChannel::MediaStoppedPlaying(
    const MediaPlayerInfo& video_type,
    const content::MediaPlayerId& id,
    WebContentsObserver::MediaStoppedReason reason) {
  ForgetPlayingVideo(id);
}

void PageChannel::MediaDestroyed(const content::MediaPlayerId& id) {
  ForgetPlayingVideo(id);
}

void PageChannel::ForgetPlayingVideo(const content::MediaPlayerId& id) {
  auto players = playing_video_.find(id.frame_routing_id);
  if (players == playing_video_.end()) {
    return;
  }
  players->second.erase(id.player_id);
  if (players->second.empty()) {
    playing_video_.erase(players);
  }
}

}
