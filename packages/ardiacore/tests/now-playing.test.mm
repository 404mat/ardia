#import "../ios/ArdiaNowPlaying.h"

#include <cstdio>

static int failures = 0;
static const char* current_case = "";
#define CHECK(cond)                                                                  \
  do {                                                                               \
    if (!(cond)) {                                                                   \
      std::printf("FAIL %s: %s:%d: %s\n", current_case, __FILE__, __LINE__, #cond); \
      failures++;                                                                    \
    }                                                                                \
  } while (0)

static NSDictionary* Playing(NSString* title) {
  return @{@"title" : title, @"playbackState" : @"playing", @"controllable" : @YES, @"actions" : @[ @"play", @"pause" ]};
}

static NSDictionary* Paused(NSString* title) {
  return @{@"title" : title, @"playbackState" : @"paused", @"controllable" : @YES};
}

static void ASilentAdFrameCannotTakeTheKeysFromTheRoutedPlayer() {
  current_case = "an unrouted subframe claiming to play loses to the routed player";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:2" page:Paused(@"Song") main:NO routed:@"1:2"];
  [np noteFrame:@"1:9" page:Playing(@"Ad") main:NO routed:@"1:2"];
  CHECK([np.frame isEqualToString:@"1:2"]);
  CHECK([np.selected[@"title"] isEqualToString:@"Song"]);
  CHECK([np.frame isEqualToString:@"1:2"]);
}

static void TheMainFrameStillReportsWithoutAMediaSession() {
  current_case = "with no routed frame, the main frame's report shows and gets the keys";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:1" page:Paused(@"Video") main:YES routed:nil];
  [np noteFrame:@"1:9" page:Playing(@"Ad") main:NO routed:nil];
  CHECK([np.frame isEqualToString:@"1:1"]);
  CHECK([np.frame isEqualToString:@"1:1"]);
  current_case = "an unverified subframe alone is never shown and never gets the keys";
  ArdiaNowPlaying* lone = [ArdiaNowPlaying new];
  CHECK([lone noteFrame:@"1:9" page:Playing(@"Ad") main:NO routed:nil] == nil);
  CHECK(lone.frame == nil);
  CHECK(lone.frame == nil);
}

static void ARouteChangeMovesTheSelection() {
  current_case = "when the session routes to a subframe later, rerouting picks it and reports the change";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  CHECK([np noteFrame:@"1:4" page:Playing(@"Embed") main:NO routed:nil] == nil);
  CHECK([np route:@"1:4"]);
  CHECK([np.frame isEqualToString:@"1:4"]);
  CHECK([np.frame isEqualToString:@"1:4"]);
  CHECK(![np route:@"1:4"]);
  current_case = "when the route goes away the subframe is dropped again";
  CHECK([np route:nil]);
  CHECK(np.frame == nil);
}

static void CommandsGoOnlyToTheShownFrame() {
  current_case = "a routed frame with no report never takes commands from the frame Playing Now shows";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:1" page:Paused(@"Page") main:YES routed:@"1:5"];
  CHECK([np.frame isEqualToString:@"1:1"]);
  CHECK([np.selected[@"title"] isEqualToString:@"Page"]);
  current_case = "once the routed frame reports, it is shown and takes the commands";
  [np noteFrame:@"1:5" page:Paused(@"Embed") main:NO routed:@"1:5"];
  CHECK([np.frame isEqualToString:@"1:5"]);
  current_case = "a report that arrived before the route is shown when the route reaches it";
  ArdiaNowPlaying* early = [ArdiaNowPlaying new];
  CHECK([early noteFrame:@"1:6" page:Playing(@"Early") main:NO routed:nil] == nil);
  [early noteFrame:@"1:1" page:Paused(@"Page") main:YES routed:nil];
  CHECK([early.frame isEqualToString:@"1:1"]);
  CHECK([early route:@"1:6"]);
  CHECK([early.frame isEqualToString:@"1:6"]);
}

static void ADetachedFrameIsForgotten() {
  current_case = "a removed iframe's report is dropped and the selection falls back";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:1" page:Paused(@"Page") main:YES routed:@"1:7"];
  [np noteFrame:@"1:7" page:Playing(@"Embed") main:NO routed:@"1:7"];
  CHECK([np.frame isEqualToString:@"1:7"]);
  CHECK([np forgetFrame:@"1:7"]);
  CHECK([np.frame isEqualToString:@"1:1"]);
  CHECK(![np forgetFrame:@"1:7"]);
  current_case = "forgetting a frame that isn't shown keeps the selection";
  [np noteFrame:@"1:8" page:Playing(@"Other") main:NO routed:@"1:7"];
  CHECK(![np forgetFrame:@"1:8"]);
  CHECK([np.frame isEqualToString:@"1:1"]);
  CHECK([np forgetFrame:@"1:1"]);
  CHECK(np.frame == nil);
  CHECK(np.isEmpty);
}

static void ReportingFramesAreCapped() {
  current_case = "subframe reports past the cap are refused, but the main and routed frames still report";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  for (int i = 0; i < 40; ++i) [np noteFrame:[NSString stringWithFormat:@"2:%d", i] page:Playing(@"Ad") main:NO routed:@"9:9"];
  [np noteFrame:@"9:9" page:Paused(@"Song") main:NO routed:@"9:9"];
  CHECK([np.frame isEqualToString:@"9:9"]);
  [np noteFrame:@"9:1" page:Paused(@"Page") main:YES routed:@"9:9"];
  CHECK([np forgetFrame:@"9:9"]);
  CHECK([np.frame isEqualToString:@"9:1"]);
  CHECK(![np route:@"2:39"]);
  CHECK([np.frame isEqualToString:@"9:1"]);
}

static void ClearsAndResetsWork() {
  current_case = "a null report clears that frame, and reset forgets routing";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:1" page:Playing(@"A") main:YES routed:@"1:1"];
  CHECK([np noteFrame:@"1:1" page:nil main:YES routed:@"1:1"] == nil);
  CHECK(np.isEmpty);
  [np noteFrame:@"1:9" page:Playing(@"Ad") main:NO routed:@"1:1"];
  CHECK(np.frame == nil);
  CHECK([np reset]);
  CHECK(np.routedFrame == nil);
  current_case = "without routing (WebKit) the old ranking still applies";
  [np noteFrame:@"w:2" page:Playing(@"Sub") main:NO];
  [np noteFrame:@"w:1" page:Paused(@"Top") main:YES];
  CHECK([np.frame isEqualToString:@"w:2"]);
  CHECK([np.frame isEqualToString:@"w:2"]);
}

int main() {
  @autoreleasepool {
    ASilentAdFrameCannotTakeTheKeysFromTheRoutedPlayer();
    TheMainFrameStillReportsWithoutAMediaSession();
    ARouteChangeMovesTheSelection();
    CommandsGoOnlyToTheShownFrame();
    ADetachedFrameIsForgotten();
    ReportingFramesAreCapped();
    ClearsAndResetsWork();
  }
  if (failures) {
    std::printf("%d failure(s)\n", failures);
    return 1;
  }
  std::printf("now playing: all passed\n");
  return 0;
}
