#import "../ios/ArdiaActingTabs.h"

#include <cstdio>
#include <cstdlib>

static int failures = 0;

static void Expect(bool condition, const char *what) {
  if (condition) return;
  std::fprintf(stderr, "FAIL: %s\n", what);
  failures++;
}

static bool Applied(NSDictionary *reply, double generation) {
  return [reply[@"applied"] boolValue] && [reply[@"generation"] doubleValue] == generation;
}

static bool Refused(NSDictionary *reply) {
  return ![reply[@"applied"] boolValue];
}

static NSSet<NSString *> *Changed(ArdiaActingTabs *acting, id tabs, id revision, id session, NSDictionary **reply) {
  NSSet<NSString *> *changed = nil;
  *reply = [acting setTabs:tabs revision:revision session:session changed:&changed];
  return changed;
}

static void RevisionsOnlyMoveForward() {
  ArdiaActingTabs *acting = [ArdiaActingTabs new];
  NSDictionary *reply = nil;
  NSSet *changed = Changed(acting, @[ @"tab-a" ], @1, @"bridgeA", &reply);
  Expect(Applied(reply, 1), "the first revision of a new session applies and is acknowledged");
  Expect([changed isEqualToSet:[NSSet setWithObject:@"tab-a"]], "the tab that started acting is reported");
  Expect([acting isActing:@"tab-a"] && ![acting isActing:@"tab-b"], "only the listed tab is acting");

  changed = Changed(acting, @[], @0, @"bridgeA", &reply);
  Expect(Refused(reply) && [reply[@"generation"] doubleValue] == 1, "an older revision is refused and names the current one");
  Expect([acting isActing:@"tab-a"] && changed.count == 0, "a refused revision changes nothing");

  changed = Changed(acting, @[ @"tab-a" ], @1, @"bridgeA", &reply);
  Expect(Applied(reply, 1) && changed.count == 0, "repeating the same revision with the same tabs is acknowledged again");
  Changed(acting, @[ @"tab-b" ], @1, @"bridgeA", &reply);
  Expect(Refused(reply) && [acting isActing:@"tab-a"], "the same revision with other tabs is a conflict and refused");

  changed = Changed(acting, @[ @"tab-b", @"tab-b" ], @5, @"bridgeA", &reply);
  Expect(Applied(reply, 5), "a newer revision applies, gaps allowed");
  Expect([changed isEqualToSet:([NSSet setWithObjects:@"tab-a", @"tab-b", nil])], "both the released and the new tab are reported");
  Expect(![acting isActing:@"tab-a"] && [acting isActing:@"tab-b"], "the set is replaced whole");
}

static void SessionsFollowTheLiveBridge() {
  ArdiaActingTabs *acting = [ArdiaActingTabs new];
  NSDictionary *reply = nil;
  Changed(acting, @[ @"tab-a" ], @40, @"bridgeA", &reply);
  Changed(acting, @[ @"tab-c" ], @1, @"bridgeB", &reply);
  Expect(Applied(reply, 1), "a new bridge starts from its own revisions");
  Expect(![acting isActing:@"tab-a"] && [acting isActing:@"tab-c"], "the old bridge's tabs end with it");
  Changed(acting, @[ @"tab-a" ], @99, @"bridgeA", &reply);
  Expect(Refused(reply) && ![acting isActing:@"tab-a"], "a retired bridge can't set tabs again, whatever its revision");

  NSSet *ended = [acting endSession];
  Expect([ended isEqualToSet:[NSSet setWithObject:@"tab-c"]], "ending the bridge reports the tabs it freed");
  Expect(acting.tabs.count == 0 && acting.session.length == 0, "nothing acts once the bridge is gone");
  Changed(acting, @[ @"tab-c" ], @2, @"bridgeB", &reply);
  Expect(Refused(reply), "the ended bridge stays retired");
  Changed(acting, @[], @0, @"bridgeC", &reply);
  Expect(Applied(reply, 0), "the next bridge registers itself");
}

static void InputIsValidated() {
  ArdiaActingTabs *acting = [ArdiaActingTabs new];
  NSDictionary *reply = nil;
  NSMutableArray *tooMany = [NSMutableArray array];
  for (NSUInteger i = 0; i <= ArdiaActingTabsMax; i++) [tooMany addObject:[NSString stringWithFormat:@"tab-%lu", (unsigned long)i]];
  NSString *longId = [@"" stringByPaddingToLength:ArdiaActingTabIdMaxLength + 1 withString:@"x" startingAtIndex:0];
  NSString *longSession = [@"" stringByPaddingToLength:ArdiaActingSessionMaxLength + 1 withString:@"s" startingAtIndex:0];
  struct Case {
    id tabs;
    id revision;
    id session;
    const char *what;
  } cases[] = {
      {@[ @"tab" ], @1.5, @"bridge", "a fractional revision"},
      {@[ @"tab" ], @(-1), @"bridge", "a negative revision"},
      {@[ @"tab" ], @(9007199254740992.0), @"bridge", "a revision past the largest safe integer"},
      {@[ @"tab" ], @(NAN), @"bridge", "a NaN revision"},
      {@[ @"tab" ], @YES, @"bridge", "a boolean revision"},
      {@[ @"tab" ], @"1", @"bridge", "a text revision"},
      {@[ @"tab" ], nil, @"bridge", "no revision"},
      {@[ @"tab" ], @1, @"", "an empty session"},
      {@[ @"tab" ], @1, @"bad session!", "a session with other characters"},
      {@[ @"tab" ], @1, longSession, "a session that's too long"},
      {@[ @"tab" ], @1, @7, "a session that isn't text"},
      {@"tab", @1, @"bridge", "tabs that aren't a list"},
      {@[ @1 ], @1, @"bridge", "a tab id that isn't text"},
      {@[ @"" ], @1, @"bridge", "an empty tab id"},
      {@[ longId ], @1, @"bridge", "a tab id that's too long"},
      {@[ @"tab\n" ], @1, @"bridge", "a tab id with a control character"},
      {tooMany, @1, @"bridge", "more tabs than the cap"},
  };
  for (const Case &c : cases) {
    NSSet *changed = Changed(acting, c.tabs, c.revision, c.session, &reply);
    if (!Refused(reply) || changed.count || acting.tabs.count) {
      std::fprintf(stderr, "FAIL: accepted %s\n", c.what);
      failures++;
    }
  }
  Expect(acting.session.length == 0, "no refused input registers a session");
  NSMutableArray *atCap = [tooMany mutableCopy];
  [atCap removeLastObject];
  Changed(acting, atCap, @(9007199254740991.0), @"bridge-ok_1", &reply);
  Expect(Applied(reply, 9007199254740991.0) && acting.tabs.count == ArdiaActingTabsMax, "the cap and the largest safe revision are accepted");
}

static void EpochsInvalidateOlderMessages() {
  ArdiaActingTabs *acting = [ArdiaActingTabs new];
  NSDictionary *reply = nil;
  Expect([acting epochOf:@"tab-a"] == 0 && [acting epoch:0 isCurrentFor:@"tab-a"], "a tab that never acted takes messages without an epoch");
  Changed(acting, @[ @"tab-a" ], @1, @"bridge", &reply);
  const double during = [acting epochOf:@"tab-a"];
  Expect(during > 0 && ![acting epoch:0 isCurrentFor:@"tab-a"], "a click queued before the act began is stale");
  Changed(acting, @[], @2, @"bridge", &reply);
  const double after = [acting epochOf:@"tab-a"];
  Expect(after > during, "releasing moves the epoch on again");
  Expect(![acting epoch:0 isCurrentFor:@"tab-a"] && ![acting epoch:during isCurrentFor:@"tab-a"],
         "after a quick acquire and release, a click or focus reply from before either is still stale");
  Expect([acting epoch:after isCurrentFor:@"tab-a"], "a message sent after the page heard the release is current");
  Expect(![acting epoch:NAN isCurrentFor:@"tab-a"] && ![acting epoch:-1 isCurrentFor:@"tab-a"], "a malformed epoch is stale");
  Expect([acting epoch:0 isCurrentFor:@"tab-b"], "other tabs are untouched");
  Expect(![acting isActing:nil] && [acting epochOf:nil] == 0, "no tab is never acting");
}

int main() {
  @autoreleasepool {
    RevisionsOnlyMoveForward();
    SessionsFollowTheLiveBridge();
    InputIsValidated();
    EpochsInvalidateOlderMessages();
  }
  if (failures) return EXIT_FAILURE;
  std::printf("acting-tabs: ok\n");
  return EXIT_SUCCESS;
}
