#include "ardia/core/ac_page_channel.h"

#import <Foundation/Foundation.h>

#include <algorithm>
#include <functional>
#include <map>
#include <string_view>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/task/bind_post_task.h"
#include "base/strings/strcat.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/string_util.h"
#include "base/strings/sys_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/page.h"
#include "content/public/browser/permission_controller.h"
#include "content/public/browser/permission_descriptor_util.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "mojo/public/cpp/bindings/associated_remote.h"
#include "mojo/public/cpp/bindings/callback_helpers.h"
#include "third_party/blink/public/mojom/frame/user_activation_notification_type.mojom.h"
#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_content_hooks.h"
#include "ardia/core/ac_contents_background.h"
#include "ardia/core/ac_page_limits.h"
#import "ardia/core/ardiacore_internal.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_provider.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"
#include "third_party/blink/public/common/permissions/permission_utils.h"
#include "third_party/blink/public/mojom/permissions/permission_status.mojom.h"
#include "services/network/public/mojom/permissions_policy/permissions_policy_feature.mojom.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace ardiacore {

namespace {

constexpr size_t kMaxPictureInPictureChildFrames = 16;

bool MayShowNotification(content::RenderFrameHost& frame) {
  return frame.GetBrowserContext()
             ->GetPermissionController()
             ->GetPermissionStatusForCurrentDocument(
                 content::PermissionDescriptorUtil::
                     CreatePermissionDescriptorForPermissionType(
                         blink::PermissionType::NOTIFICATIONS),
                 &frame) == blink::mojom::PermissionStatus::GRANTED;
}

bool MayRequestDisplayMedia(content::RenderFrameHost& frame) {
  return frame.IsFeatureEnabled(
             network::mojom::PermissionsPolicyFeature::kDisplayCapture) &&
         frame.HasTransientUserActivation();
}

mojo::AssociatedRemote<mojom::ACPage> PageOf(content::RenderFrameHost* frame) {
  mojo::AssociatedRemote<mojom::ACPage> page;
  if (frame && frame->IsRenderFrameLive()) {
    frame->GetRemoteAssociatedInterfaces()->GetInterface(&page);
  }
  return page;
}

}

void RegisterPageChannelBinders(content::RenderFrameHost& render_frame_host,
                                blink::AssociatedInterfaceRegistry& registry) {
  registry.AddInterface<mojom::ACPageHost>(base::BindRepeating(
      [](content::RenderFrameHost* frame,
         mojo::PendingAssociatedReceiver<mojom::ACPageHost> receiver) {
        content::WebContents* contents =
            content::WebContents::FromRenderFrameHost(frame);
        if (contents) {
          PageChannel::GetOrCreate(contents)->Bind(frame, std::move(receiver));
        }
      },
      &render_frame_host));
}

PageChannel::PageChannel(content::WebContents* contents)
    : content::WebContentsObserver(contents),
      content::WebContentsUserData<PageChannel>(*contents),
      receivers_(contents, this),
      main_document_at_(base::TimeTicks::Now()) {
  contents->ForEachRenderFrameHost(
      [&](content::RenderFrameHost* frame) { FrameDocumentChanged(frame); });
}

void PageChannel::MainDocumentChanged() {
  main_document_at_ = base::TimeTicks::Now();
}

void PageChannel::FrameDocumentChanged(content::RenderFrameHost* frame) {
  document_at_[frame->GetGlobalId()] = base::TimeTicks::Now();
}

bool PageChannel::FrameDocumentUnchangedSince(content::RenderFrameHost* frame,
                                              base::TimeTicks click) {
  if (!frame || !frame->IsRenderFrameLive() || !frame->GetPage().IsPrimary()) {
    return false;
  }
  auto it = document_at_.find(frame->GetGlobalId());
  if (it == document_at_.end() || it->second >= click) {
    return false;
  }
  const content::FrameTreeNodeId node = frame->GetFrameTreeNodeId();
  return std::ranges::none_of(commits_pending_, [&](const auto& pending) {
    return pending.second == node;
  });
}

bool PageChannel::MainDocumentUnchangedSince(base::TimeTicks click) {
  return main_document_at_ < click &&
         FrameDocumentUnchangedSince(GetWebContents().GetPrimaryMainFrame(),
                                     click);
}

void PageChannel::PrimaryMainFrameRenderProcessGone(
    base::TerminationStatus status) {
  MainDocumentChanged();
  main_page_.reset();
  held_.clear();
  held_bytes_ = 0;
}

void PageChannel::PrimaryPageChanged(content::Page& page) {
  MainDocumentChanged();
  main_page_.reset();
  held_.clear();
  held_bytes_ = 0;
  if (auto remote = PageOf(&page.GetMainDocument())) {
    remote->SetPageColor(page_color_);
  }
}

void PageChannel::ReadyToCommitNavigation(
    content::NavigationHandle* navigation) {
  content::RenderFrameHost* frame = navigation->GetRenderFrameHost();
  if (!navigation->IsSameDocument()) {
    commits_pending_[navigation->GetNavigationId()] =
        navigation->GetFrameTreeNodeId();
    if (frame) {
      FrameDocumentChanged(frame);
    }
    if (navigation->IsInPrimaryMainFrame()) {
      MainDocumentChanged();
    }
  }
  if (frame && !frame->GetParentOrOuterDocument()) {
    if (auto remote = PageOf(frame)) {
      remote->SetPageColor(page_color_);
    }
  }
}

void PageChannel::RenderFrameCreated(content::RenderFrameHost* frame) {
  FrameDocumentChanged(frame);
  if (frame->IsInPrimaryMainFrame()) {
    MainDocumentChanged();
  }
  if (!page_color_.empty() && !frame->GetParentOrOuterDocument()) {
    if (auto remote = PageOf(frame)) {
      remote->SetPageColor(page_color_);
    }
  }
}

void PageChannel::SetPageColor(const std::string& color) {
  const bool valid = !color.empty() && color.size() <= 16 &&
                     std::all_of(color.begin(), color.end(), [](char c) {
                       return c >= 'a' && c <= 'z';
                     });
  const std::string next = valid ? color : std::string();
  if (next == page_color_) {
    return;
  }
  page_color_ = next;
  GetWebContents().ForEachRenderFrameHost([&](content::RenderFrameHost* frame) {
    if (!frame->GetParentOrOuterDocument()) {
      if (auto remote = PageOf(frame)) {
        remote->SetPageColor(page_color_);
      }
    }
  });
}

PageChannel::~PageChannel() = default;

PageChannel* PageChannel::GetOrCreate(content::WebContents* contents) {
  CreateForWebContents(contents);
  return FromWebContents(contents);
}

std::string PageChannel::FrameId(content::RenderFrameHost* frame) {
  const content::GlobalRenderFrameHostId id = frame->GetGlobalId();
  return base::StrCat({base::NumberToString(id.child_id.GetUnsafeValue()), ":",
                       base::NumberToString(id.frame_routing_id)});
}

void PageChannel::Bind(content::RenderFrameHost* frame,
                       mojo::PendingAssociatedReceiver<mojom::ACPageHost> receiver) {
  receivers_.Bind(frame, std::move(receiver));
}

void PageChannel::Post(const std::string& kind, const std::string& json) {
  content::RenderFrameHost& frame = receivers_.CurrentTargetFrame();
  if (frame.IsInLifecycleState(
          content::RenderFrameHost::LifecycleState::kPrerendering)) {
    return;
  }
  if (kind.size() > kMaxPageMessageKind ||
      json.size() > MaxPageMessageBytes(kind)) {
    return;
  }
  if (kind == "notification" && !MayShowNotification(frame)) {
    return;
  }
  if (kind == "displayMedia" && !MayRequestDisplayMedia(frame)) {
    return;
  }
  if (!Deliver(frame, kind, json)) {
    Hold(frame, kind, json);
  }
}

bool PageChannel::Deliver(content::RenderFrameHost& frame,
                          const std::string& kind,
                          const std::string& json) {
  const bool main = frame.IsInPrimaryMainFrame();
  ArdiaCoreTab* tab = TabBridge::GetOrCreate(&GetWebContents())->tab();
  id<ArdiaCoreTabDelegate> delegate = tab.delegate;
  NSString* ns_kind = base::SysUTF8ToNSString(kind);
  NSString* ns_json = base::SysUTF8ToNSString(json);
  if ([delegate respondsToSelector:@selector
                (tab:didReceivePageMessage:json:frame:main:origin:)]) {
    [delegate tab:tab
        didReceivePageMessage:ns_kind
                         json:ns_json
                        frame:base::SysUTF8ToNSString(FrameId(&frame))
                         main:main
                       origin:base::SysUTF8ToNSString(
                                  frame.GetLastCommittedOrigin().Serialize())];
    return true;
  }
  return false;
}

void PageChannel::RenderFrameDeleted(content::RenderFrameHost* frame) {
  document_at_.erase(frame->GetGlobalId());
  playing_video_.erase(frame->GetGlobalId());
  if (frame->IsInPrimaryMainFrame()) {
    MainDocumentChanged();
  }
  ForgetHeld(FrameId(frame));
}

void PageChannel::DidFinishNavigation(content::NavigationHandle* navigation) {
  commits_pending_.erase(navigation->GetNavigationId());
  if (!navigation->IsSameDocument() && navigation->HasCommitted()) {
    if (navigation->GetRenderFrameHost()) {
      FrameDocumentChanged(navigation->GetRenderFrameHost());
    }
    if (navigation->IsInPrimaryMainFrame()) {
      MainDocumentChanged();
    }
  }
  if (navigation->HasCommitted() && !navigation->IsSameDocument() &&
      navigation->GetRenderFrameHost()) {
    ForgetHeld(FrameId(navigation->GetRenderFrameHost()));
  }
}

mojom::ACPage* PageChannel::MainPage() {
  content::RenderFrameHost* frame = GetWebContents().GetPrimaryMainFrame();
  if (!frame->IsRenderFrameLive()) {
    return nullptr;
  }
  if (!main_page_.is_bound() || !main_page_.is_connected() ||
      main_page_frame_ != frame->GetGlobalId()) {
    main_page_.reset();
    frame->GetRemoteAssociatedInterfaces()->GetInterface(&main_page_);
    main_page_frame_ = frame->GetGlobalId();
  }
  return main_page_.get();
}

void PageChannel::CallPage(const std::string& kind, const std::string& json) {
  if (mojom::ACPage* page = MainPage()) {
    page->CallPage(kind, json);
  }
}

content::RenderFrameHost* PageChannel::FindFrame(const std::string& frame_id) {
  content::RenderFrameHost* target = nullptr;
  GetWebContents().GetPrimaryMainFrame()->ForEachRenderFrameHost(
      [&](content::RenderFrameHost* frame) {
        if (!target && FrameId(frame) == frame_id) {
          target = frame;
        }
      });
  return target;
}

void PageChannel::ExecuteInFrame(const std::string& frame_id,
                                 const std::string& code) {
  content::RenderFrameHost* target = FindFrame(frame_id);
  if (!target) {
    return;
  }
  if (target->IsInPrimaryMainFrame()) {
    Execute(code);
  } else if (auto page = PageOf(target)) {
    page->Execute(code);
  }
}

void PageChannel::GrantUserActivation(const std::string& frame_id) {
  content::RenderFrameHost* target =
      frame_id.empty() ? GetWebContents().GetPrimaryMainFrame()
                       : FindFrame(frame_id);
  if (target && target->IsRenderFrameLive()) {
    target->NotifyUserActivation(
        blink::mojom::UserActivationNotificationType::kInteraction);
  }
}

void PageChannel::CallFrame(const std::string& frame_id,
                            const std::string& kind,
                            const std::string& json) {
  content::RenderFrameHost* target = FindFrame(frame_id);
  if (!target) {
    return;
  }
  if (target->IsInPrimaryMainFrame()) {
    CallPage(kind, json);
  } else if (auto page = PageOf(target)) {
    page->CallPage(kind, json);
  }
}

void PageChannel::Execute(const std::string& code) {
  if (mojom::ACPage* page = MainPage()) {
    page->Execute(code);
  }
}

bool PageChannel::HasFrame(const std::string& frame_id) {
  content::RenderFrameHost* frame = FindFrame(frame_id);
  return frame && frame->IsRenderFrameLive();
}

PictureInPictureRoute PageChannel::EnterPictureInPictureForClick(
    std::optional<base::TimeTicks> click,
    base::OnceCallback<void(bool)> element_opened) {
  if (!click || !MainDocumentUnchangedSince(*click)) {
    return PictureInPictureRoute::kNone;
  }
  if (content::ArdiaMainFrameHandlesEnterPictureInPicture(&GetWebContents())) {
    content::MediaSession::Get(&GetWebContents())->EnterPictureInPicture();
    return PictureInPictureRoute::kMediaSession;
  }
  mojom::ACPage* page = MainPage();
  if (!page) {
    return PictureInPictureRoute::kNone;
  }
  auto opened = mojo::WrapCallbackWithDefaultInvokeIfNotRun(
      base::BindPostTaskToCurrentDefault(std::move(element_opened)), false);
  page->PictureInPictureDocument(base::BindOnce(
      &PageChannel::EnterPictureInPictureInDocument, weak_factory_.GetWeakPtr(),
      GetWebContents().GetPrimaryMainFrame()->GetGlobalId(), *click,
      std::move(opened)));
  return PictureInPictureRoute::kElement;
}

void PageChannel::EnterPictureInPictureInDocument(
    content::GlobalRenderFrameHostId frame,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    const std::optional<std::string>& document) {
  content::RenderFrameHost* main = GetWebContents().GetPrimaryMainFrame();
  mojom::ACPage* page = nullptr;
  const bool main_unchanged =
      main->GetGlobalId() == frame && MainDocumentUnchangedSince(click);
  if (document && main_unchanged) {
    page = MainPage();
  }
  if (!page && !document && main_unchanged) {
    EnterPictureInPictureInChildFrames(++picture_in_picture_search_,
                                       PictureInPictureChildFrames(click), 0,
                                       click, std::move(opened));
    return;
  }
  if (!page) {
    std::move(opened).Run(false);
    return;
  }
  page->EnterPictureInPictureForUser(*document, std::move(opened));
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
                weak_factory_.GetWeakPtr(), search, std::move(frames), next,
                click, std::move(opened))),
            std::optional<std::string>()));
    return;
  }
  child_picture_in_picture_page_.reset();
  std::move(opened).Run(false);
}

void PageChannel::EnterPictureInPictureInChildFrame(
    uint64_t search,
    std::vector<content::GlobalRenderFrameHostId> frames,
    size_t index,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    const std::optional<std::string>& document) {
  content::RenderFrameHost* frame =
      content::RenderFrameHost::FromID(frames[index]);
  if (search != picture_in_picture_search_ || !document ||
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
              weak_factory_.GetWeakPtr(), search, std::move(frames), index,
              click, std::move(opened))),
          false));
}

void PageChannel::ChildFrameEnteredPictureInPicture(
    uint64_t search,
    std::vector<content::GlobalRenderFrameHostId> frames,
    size_t index,
    base::TimeTicks click,
    base::OnceCallback<void(bool)> opened,
    bool entered) {
  if (entered || search != picture_in_picture_search_) {
    std::move(opened).Run(entered);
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

bool PageChannel::PageWindowDragDocumentCurrent(base::TimeTicks press) {
  return !InAheadBlank(&GetWebContents()) &&
         MainDocumentUnchangedSince(press);
}

void PageChannel::PageWindowDragHit(const std::string& hit_test,
                                    base::TimeTicks press,
                                    base::OnceCallback<void(bool)> reply) {
  auto answer = mojo::WrapCallbackWithDefaultInvokeIfNotRun(
      base::BindPostTaskToCurrentDefault(std::move(reply)), false);
  mojom::ACPage* page = PageWindowDragDocumentCurrent(press) ? MainPage() : nullptr;
  if (!page) {
    std::move(answer).Run(false);
    return;
  }
  page->PageWindowDragHit(
      hit_test,
      base::BindOnce(
          [](base::WeakPtr<PageChannel> channel, base::TimeTicks press,
             base::OnceCallback<void(bool)> answer, bool eligible) {
            std::move(answer).Run(eligible && channel &&
                                  channel->PageWindowDragDocumentCurrent(press));
          },
          weak_factory_.GetWeakPtr(), press, std::move(answer)));
}

void PageChannel::Evaluate(
    const std::string& code,
    base::OnceCallback<void(const std::optional<std::string>&)> callback) {
  auto answer = mojo::WrapCallbackWithDefaultInvokeIfNotRun(
      base::BindPostTaskToCurrentDefault(std::move(callback)), std::nullopt);
  mojom::ACPage* page = MainPage();
  if (!page) {
    std::move(answer).Run(std::nullopt);
    return;
  }
  page->Evaluate(code, std::move(answer));
}

WEB_CONTENTS_USER_DATA_KEY_IMPL(PageChannel);

}
