// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_input_frame_rate.h"

#import <AppKit/AppKit.h>

#include <algorithm>
#include <limits>
#include <map>

#include "base/functional/bind.h"
#include "base/no_destructor.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/performance_manager/public/user_tuning/battery_saver_mode_manager.h"

namespace ardia {

namespace {

using performance_manager::user_tuning::BatterySaverModeManager;

constexpr base::TimeDelta kHoldEvery = base::Milliseconds(100);
constexpr base::TimeDelta kCheckButtonsEvery = base::Milliseconds(100);
constexpr base::TimeDelta kInputExpiry = base::Seconds(30);

struct InputSpans {
  NSUInteger buttons = 0;
  NSTimer* button_check = nil;
  base::TimeTicks scroll_expiry;
  std::map<unsigned short, base::TimeTicks> key_expiries;
  base::OneShotTimer key_and_scroll_expiry;
  bool reported = false;
  base::TimeTicks last_hold;
};

InputSpans& Spans() {
  static base::NoDestructor<InputSpans> spans;
  return *spans;
}

void ReportSpan() {
  InputSpans& spans = Spans();
  if (!spans.buttons && spans.button_check) {
    [spans.button_check invalidate];
    spans.button_check = nil;
  }
  const bool active = spans.buttons || !spans.scroll_expiry.is_null() ||
                      !spans.key_expiries.empty();
  if (active == spans.reported) {
    return;
  }
  spans.reported = active;
  if (BatterySaverModeManager::HasInstance()) {
    BatterySaverModeManager::GetInstance()->SetFullFrameRateInputInProgress(
        active);
  }
}

void ScheduleKeyAndScrollExpiry() {
  InputSpans& spans = Spans();
  if (spans.key_expiries.empty() && spans.scroll_expiry.is_null()) {
    spans.key_and_scroll_expiry.Stop();
    return;
  }
  if (spans.key_and_scroll_expiry.IsRunning()) {
    return;
  }
  base::TimeTicks earliest = spans.scroll_expiry;
  for (const auto& key : spans.key_expiries) {
    earliest = earliest.is_null() ? key.second : std::min(earliest, key.second);
  }
  spans.key_and_scroll_expiry.Start(
      FROM_HERE, earliest - base::TimeTicks::Now(), base::BindOnce([] {
        InputSpans& spans = Spans();
        const base::TimeTicks now = base::TimeTicks::Now();
        std::erase_if(spans.key_expiries,
                      [now](const auto& key) { return key.second <= now; });
        if (spans.scroll_expiry <= now) {
          spans.scroll_expiry = base::TimeTicks();
        }
        ReportSpan();
        ScheduleKeyAndScrollExpiry();
      }));
}

void TrackButton(NSInteger number, bool down) {
  const auto button_number = static_cast<NSUInteger>(number);
  if (button_number >= std::numeric_limits<NSUInteger>::digits) {
    return;
  }
  InputSpans& spans = Spans();
  const NSUInteger button = NSUInteger{1} << button_number;
  if (!down) {
    spans.buttons &= ~button;
    return;
  }
  spans.buttons |= button;
  if (!spans.button_check) {
    spans.button_check =
        [NSTimer timerWithTimeInterval:kCheckButtonsEvery.InSecondsF()
                               repeats:YES
                                 block:^(NSTimer*) {
                                   Spans().buttons &= NSEvent.pressedMouseButtons;
                                   ReportSpan();
                                 }];
    [NSRunLoop.mainRunLoop addTimer:spans.button_check
                           forMode:NSRunLoopCommonModes];
  }
}

bool PhaseEnds(NSEventPhase phase) {
  return phase & (NSEventPhaseEnded | NSEventPhaseCancelled);
}

void TrackSpan(NSEvent* event, base::TimeTicks now) {
  InputSpans& spans = Spans();
  switch (event.type) {
    case NSEventTypeLeftMouseDown:
    case NSEventTypeRightMouseDown:
    case NSEventTypeOtherMouseDown:
      TrackButton(event.buttonNumber, true);
      break;
    case NSEventTypeLeftMouseUp:
    case NSEventTypeRightMouseUp:
    case NSEventTypeOtherMouseUp:
      TrackButton(event.buttonNumber, false);
      break;
    case NSEventTypeKeyDown:
      spans.key_expiries[event.keyCode] = now + kInputExpiry;
      break;
    case NSEventTypeKeyUp:
      spans.key_expiries.erase(event.keyCode);
      break;
    case NSEventTypeScrollWheel: {
      const NSEventPhase phase = event.momentumPhase != NSEventPhaseNone
                                     ? event.momentumPhase
                                     : event.phase;
      if (phase != NSEventPhaseNone) {
        spans.scroll_expiry =
            PhaseEnds(phase) ? base::TimeTicks() : now + kInputExpiry;
      }
      break;
    }
    default:
      return;
  }
  ScheduleKeyAndScrollExpiry();
  ReportSpan();
}

void EndSpans() {
  InputSpans& spans = Spans();
  spans.buttons = 0;
  spans.key_expiries.clear();
  spans.scroll_expiry = base::TimeTicks();
  spans.key_and_scroll_expiry.Stop();
  ReportSpan();
}

}

void HoldFullFrameRateDuringInput() {
  static id monitor = nil;
  if (monitor) {
    return;
  }
  const NSEventMask input =
      NSEventMaskScrollWheel | NSEventMaskKeyDown | NSEventMaskKeyUp |
      NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp |
      NSEventMaskLeftMouseDragged | NSEventMaskRightMouseDown |
      NSEventMaskRightMouseUp | NSEventMaskRightMouseDragged |
      NSEventMaskOtherMouseDown | NSEventMaskOtherMouseUp |
      NSEventMaskOtherMouseDragged | NSEventMaskMouseMoved |
      NSEventMaskMagnify | NSEventMaskSmartMagnify | NSEventMaskSwipe |
      NSEventMaskRotate;
  monitor = [NSEvent
      addLocalMonitorForEventsMatchingMask:input
                                   handler:^NSEvent*(NSEvent* event) {
                                     const base::TimeTicks now =
                                         base::TimeTicks::Now();
                                     TrackSpan(event, now);
                                     InputSpans& spans = Spans();
                                     if (now - spans.last_hold >= kHoldEvery &&
                                         BatterySaverModeManager::
                                             HasInstance()) {
                                       spans.last_hold = now;
                                       BatterySaverModeManager::GetInstance()
                                           ->HoldFullFrameRateForInput();
                                     }
                                     return event;
                                   }];
  [NSNotificationCenter.defaultCenter
      addObserverForName:NSApplicationDidResignActiveNotification
                  object:nil
                   queue:nil
              usingBlock:^(NSNotification*) {
                EndSpans();
              }];
}

}
