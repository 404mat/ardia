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
  CHECK([np.commandFrame isEqualToString:@"1:2"]);
}

static void TheMainFrameStillReportsWithoutAMediaSession() {
  current_case = "with no routed frame, the main frame's report shows and gets the keys";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:1" page:Paused(@"Video") main:YES routed:nil];
  [np noteFrame:@"1:9" page:Playing(@"Ad") main:NO routed:nil];
  CHECK([np.frame isEqualToString:@"1:1"]);
  CHECK([np.commandFrame isEqualToString:@"1:1"]);
  current_case = "an unverified subframe alone is never shown and never gets the keys";
  ArdiaNowPlaying* lone = [ArdiaNowPlaying new];
  CHECK([lone noteFrame:@"1:9" page:Playing(@"Ad") main:NO routed:nil] == nil);
  CHECK(lone.frame == nil);
  CHECK([lone.commandFrame isEqualToString:@""]);
}

static void ARouteChangeMovesTheSelection() {
  current_case = "when the session routes to a subframe later, rerouting picks it and reports the change";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  CHECK([np noteFrame:@"1:4" page:Playing(@"Embed") main:NO routed:nil] == nil);
  CHECK([np route:@"1:4"]);
  CHECK([np.frame isEqualToString:@"1:4"]);
  CHECK([np.commandFrame isEqualToString:@"1:4"]);
  CHECK(![np route:@"1:4"]);
  current_case = "when the route goes away the subframe is dropped again";
  CHECK([np route:nil]);
  CHECK(np.frame == nil);
}

static void TheRoutedFrameGetsCommandsEvenBeforeItReports() {
  current_case = "commands go to the routed frame even when another frame is shown";
  ArdiaNowPlaying* np = [ArdiaNowPlaying new];
  [np noteFrame:@"1:1" page:Paused(@"Page") main:YES routed:@"1:5"];
  CHECK([np.frame isEqualToString:@"1:1"]);
  CHECK([np.commandFrame isEqualToString:@"1:5"]);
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
  CHECK([np.commandFrame isEqualToString:@"w:2"]);
}

int main() {
  @autoreleasepool {
    ASilentAdFrameCannotTakeTheKeysFromTheRoutedPlayer();
    TheMainFrameStillReportsWithoutAMediaSession();
    ARouteChangeMovesTheSelection();
    TheRoutedFrameGetsCommandsEvenBeforeItReports();
    ClearsAndResetsWork();
  }
  if (failures) {
    std::printf("%d failure(s)\n", failures);
    return 1;
  }
  std::printf("now playing: all passed\n");
  return 0;
}
