#import "../ios/ArdiaLaunchConfig.h"

#include <cstdio>

static int failures = 0;
#define CHECK(cond)                                                \
  do {                                                             \
    if (!(cond)) {                                                 \
      std::printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);  \
      failures++;                                                  \
    }                                                              \
  } while (0)

static NSString *const kExecutable = @"/Applications/Ardia Dev.app/Contents/MacOS/Ardia";
static NSString *gHome;

static NSString *InHome(NSString *path) {
  return [gHome stringByAppendingPathComponent:path];
}

static ArdiaLaunchConfig *Config(NSDictionary<NSString *, NSString *> *environment, NSArray<NSString *> *arguments = @[], BOOL distribution = NO) {
  return [[ArdiaLaunchConfig alloc] initWithEnvironment:environment
                                              arguments:[@[ kExecutable ] arrayByAddingObjectsFromArray:arguments]
                                          homeDirectory:gHome
                                  signedForDistribution:^BOOL { return distribution; }];
}

static NSString *LiveProfile() {
  return InHome(@"Library/Application Support/com.ardia.browser");
}

static void MakeHome() {
  char pattern[] = "/tmp/ardia-launch-config-XXXXXX";
  gHome = [NSString stringWithUTF8String:mkdtemp(pattern)];
  NSFileManager *files = NSFileManager.defaultManager;
  for (NSString *folder in @[ @"Library/Application Support/com.ardia.browser/Chromium", @"Library/Application Support/Ardia", @"scratch" ])
    [files createDirectoryAtPath:InHome(folder) withIntermediateDirectories:YES attributes:nil error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/live-link") withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/legacy-link") withDestinationPath:InHome(@"Library/Application Support/Ardia") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/deep") withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser/Chromium") error:nil];
  for (NSString *folder in @[ @"scratch/engine-link", @"scratch/engine-legacy", @"scratch/engine-own/Chromium" ])
    [files createDirectoryAtPath:InHome(folder) withIntermediateDirectories:YES attributes:nil error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/engine-link/Chromium") withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser/Chromium") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/engine-legacy/Chromium") withDestinationPath:InHome(@"Library/Application Support/Ardia") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/support-link") withDestinationPath:InHome(@"Library/Application Support") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/home-link") withDestinationPath:gHome error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/chain-link") withDestinationPath:InHome(@"scratch/live-link") error:nil];
}

static NSArray<NSString *> *LivePaths() {
  return @[
    @"Library/Application Support/com.ardia.browser",
    @"Library/Application Support/com.ardia.browser/",
    @"Library/Application Support/com.ardia.browser//",
    @"Library/Application Support/com.ardia.browser/Chromium",
    @"Library/Application Support/com.ardia.browser/Chromium/Default",
    @"Library/Application Support/com.ardia.browser/not-made-yet",
    @"Library/Application Support/com.ardia.browser/not-made-yet/deeper/still",
    @"Library/Application Support/Ardia",
    @"Library/Application Support/Ardia/Default",
    @"library/application support/COM.ARDIA.BROWSER",
    @"Library/Application Support/./com.ardia.browser/../com.ardia.browser",
    @"scratch/live-link",
    @"scratch/live-link/",
    @"scratch/live-link/Chromium",
    @"scratch/live-link/not-made-yet",
    @"scratch/chain-link",
    @"scratch/chain-link/not-made-yet",
    @"scratch/legacy-link",
    @"scratch/support-link/com.ardia.browser",
    @"scratch/support-link/Ardia/not-made-yet",
    @"scratch/home-link/Library/Application Support/com.ardia.browser",
    @"scratch/deep/..",
    @"scratch/deep/../made-later",
    @"scratch/missing/../live-link",
    @"scratch/missing/../deep/../made-later",
    @"scratch/engine-link",
    @"scratch/engine-legacy",
  ];
}

static NSArray<NSString *> *SafePaths() {
  return @[
    @"scratch", @"scratch/webui", @"Library/Application Support/Ardia WebUI Dev", @"Library/Application Support/com.ardia.browser-copy",
    @"Library/Application Support/Ardia copy", @"scratch/../scratch/fresh", @"scratch/engine-own", @"scratch/deep/../../../../scratch/after-climb",
    @"scratch/support-link", @"scratch/support-link/Ardia Dev", @"scratch/home-link/scratch/fresh",
  ];
}

static void CheckRefused(ArdiaLaunchConfig *config, NSString *path) {
  if (config.dataDirectory || !config.refusedDataDirectory) std::printf("FAIL live profile accepted: %s\n", path.UTF8String);
  CHECK(config.refusedDataDirectory);
  CHECK(config.dataDirectory == nil);
  CHECK(!config.isolated);
  CHECK(!config.testInstance);
  CHECK(!config.webUIShell);
  CHECK([config.snapshot[@"refusedDataDirectory"] isEqual:@YES]);
  CHECK([config.snapshot[@"dataDirectory"] isEqual:NSNull.null]);
  CHECK([config.snapshot[@"isolated"] isEqual:@NO]);
  CHECK([config.snapshot[@"testInstance"] isEqual:@NO]);
  CHECK([config.snapshot[@"test"] count] == 0);
  CHECK([config testValue:@"keychain"] == nil);
  CHECK(![config traced:@"visibility"]);
  for (NSString *engineSwitch in config.engineSwitches) {
    CHECK(![engineSwitch hasPrefix:@"--ardia-data-dir="]);
    CHECK(![engineSwitch hasPrefix:@"--ardia-test="]);
    CHECK(![engineSwitch hasPrefix:@"--ardia-trace="]);
  }
}

static void RefusesLiveProfilesInEveryBuild() {
  NSDictionary *extras = @{@"ARDIA_BACKGROUND" : @"1", @"ARDIA_REMOTE_DEBUGGING_PORT" : @"9333", @"ARDIA_TEST" : @"keychain,contextMenu", @"ARDIA_TRACE" : @"visibility"};
  for (NSString *path in LivePaths()) {
    NSMutableDictionary *environment = [extras mutableCopy];
    environment[@"ARDIA_DATA_DIR"] = InHome(path);
    CheckRefused(Config(environment), path);
    CheckRefused(Config(environment, @[], YES), path);
    CheckRefused(Config(@{@"ARDIA_DATA_DIR" : InHome(path)}), path);
  }
  for (NSString *alias in @[ [@"/private" stringByAppendingString:LiveProfile()], [@"/System/Volumes/Data/private" stringByAppendingString:LiveProfile()],
                             [[@"/private" stringByAppendingString:LiveProfile()] stringByAppendingPathComponent:@"not-made-yet"] ]) {
    CheckRefused(Config(@{@"ARDIA_DATA_DIR" : alias}), alias);
    CheckRefused(Config(@{@"ARDIA_DATA_DIR" : alias}, @[], YES), alias);
  }
  NSString *cwd = NSFileManager.defaultManager.currentDirectoryPath;
  [NSFileManager.defaultManager changeCurrentDirectoryPath:InHome(@"scratch")];
  for (NSString *relative in @[ @"live-link", @"./live-link/not-made-yet", @"../Library/Application Support/Ardia" ]) CheckRefused(Config(@{@"ARDIA_DATA_DIR" : relative}), relative);
  [NSFileManager.defaultManager changeCurrentDirectoryPath:cwd];
  for (NSString *path in SafePaths()) {
    ArdiaLaunchConfig *config = Config(@{@"ARDIA_DATA_DIR" : InHome(path), @"ARDIA_TEST" : @"keychain"});
    if (!config.dataDirectory) std::printf("FAIL safe directory refused: %s\n", path.UTF8String);
    CHECK(!config.refusedDataDirectory);
    CHECK(config.dataDirectory != nil);
    CHECK(config.isolated);
    CHECK(config.testInstance);
    CHECK([[config testValue:@"keychain"] isEqualToString:@"1"]);
    CHECK([config.snapshot[@"refusedDataDirectory"] isEqual:@NO]);
    ArdiaLaunchConfig *distribution = Config(@{@"ARDIA_DATA_DIR" : InHome(path), @"ARDIA_TEST" : @"keychain"}, @[], YES);
    CHECK(distribution.isolated);
    CHECK(!distribution.testInstance);
    CHECK(!distribution.refusedDataDirectory);
  }
  ArdiaLaunchConfig *tmp = Config(@{@"ARDIA_DATA_DIR" : @"/tmp/ardia-scratch-236"});
  CHECK([tmp.dataDirectory isEqualToString:@"/tmp/ardia-scratch-236"]);
  CHECK(tmp.isolated);
  CHECK(!tmp.refusedDataDirectory);
  CHECK([tmp.engineSwitches containsObject:@"--ardia-data-dir=/tmp/ardia-scratch-236"]);
  for (NSDictionary *environment in @[ @{}, @{@"ARDIA_DATA_DIR" : @""}, @{@"ARDIA_BACKGROUND" : @"1"} ]) {
    ArdiaLaunchConfig *config = Config(environment);
    CHECK(!config.refusedDataDirectory);
    CHECK(config.dataDirectory == nil);
    CHECK(!config.isolated);
  }
}

static void EveryRequest(void (^check)(ArdiaLaunchConfig *config)) {
  check(Config(@{@"ARDIA_SHELL" : @"webui"}));
  check(Config(@{@"ARDIA_SHELL" : @" WebUI "}));
  check(Config(@{}, @[ @"--ardia-shell=webui" ]));
  check(Config(@{}, @[ @"--x", @"--ardia-shell=WEBUI" ]));
  check(Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_WEBUI_APP" : @"/tmp/Ardia WebUI.app", @"ARDIA_WEBUI_HANDED_OFF" : @"1"}, @[ @"--ardia-shell=webui" ]));
}

static void Neither() {
  for (ArdiaLaunchConfig *config in @[
         Config(@{}), Config(@{@"ARDIA_SHELL" : @"native"}), Config(@{@"ARDIA_SHELL" : @""}), Config(@{@"ARDIA_SHELL_X" : @"webui"}),
         Config(@{}, @[ @"--ardia-shell=native" ]), Config(@{}, @[ @"--ardia-shell", @"webui" ]),
       ]) {
    CHECK(!config.webUIShell);
    CHECK(config.dataDirectory == nil);
    CHECK(!config.isolated);
    CHECK(!config.webUIDataDirectoryDefaulted);
  }
  ArdiaLaunchConfig *executableOnly = [[ArdiaLaunchConfig alloc] initWithEnvironment:@{}
                                                                           arguments:@[ @"--ardia-shell=webui" ]
                                                                       homeDirectory:gHome
                                                               signedForDistribution:^BOOL { return NO; }];
  CHECK(!executableOnly.webUIShell);
}

#if DEBUG
static NSString *DevDataDirectory() {
  return InHome(@"Library/Application Support/Ardia WebUI Dev");
}

static void RefusesLiveProfiles() {
  for (NSString *path in LivePaths()) {
    ArdiaLaunchConfig *config = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_DATA_DIR" : InHome(path), @"ARDIA_WEBUI_APP" : @"/tmp/Ardia WebUI.app"});
    if (config.webUIShell || !config.webUIRefusedDataDirectory) std::printf("FAIL live profile accepted: %s\n", path.UTF8String);
    CHECK(!config.webUIShell);
    CHECK(config.webUIRefusedDataDirectory);
    CHECK(config.webUIHostApp == nil);
    CHECK(!config.webUIDataDirectoryDefaulted);
    CHECK([config.snapshot[@"webUIRefusedDataDirectory"] isEqual:@YES]);
    CheckRefused(config, path);
  }
  for (NSString *path in SafePaths()) {
    ArdiaLaunchConfig *config = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_DATA_DIR" : InHome(path)});
    if (!config.webUIShell) std::printf("FAIL safe directory refused: %s\n", path.UTF8String);
    CHECK(!config.webUIRefusedDataDirectory);
  }
  for (NSString *alias in @[ [@"/private" stringByAppendingString:LiveProfile()], [@"/System/Volumes/Data/private" stringByAppendingString:LiveProfile()] ]) {
    ArdiaLaunchConfig *config = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_DATA_DIR" : alias});
    if (config.webUIShell) std::printf("FAIL firmlink alias accepted: %s\n", alias.UTF8String);
    CHECK(!config.webUIShell);
    CHECK(config.webUIRefusedDataDirectory);
    CHECK(config.dataDirectory == nil);
  }
  ArdiaLaunchConfig *withoutFlag = Config(@{@"ARDIA_DATA_DIR" : LiveProfile()});
  CHECK(!withoutFlag.webUIRefusedDataDirectory);
  CheckRefused(withoutFlag, LiveProfile());

  [NSFileManager.defaultManager createSymbolicLinkAtPath:DevDataDirectory() withDestinationPath:LiveProfile() error:nil];
  ArdiaLaunchConfig *linkedDefault = Config(@{@"ARDIA_SHELL" : @"webui"});
  CHECK(!linkedDefault.webUIShell);
  CHECK(linkedDefault.webUIRefusedDataDirectory);
  CHECK(!linkedDefault.webUIDataDirectoryDefaulted);
  CheckRefused(linkedDefault, DevDataDirectory());
  ArdiaLaunchConfig *linkedWithoutFlag = Config(@{@"ARDIA_DATA_DIR" : DevDataDirectory()});
  CheckRefused(linkedWithoutFlag, DevDataDirectory());
  CHECK(!linkedWithoutFlag.webUIRefusedDataDirectory);
  [NSFileManager.defaultManager removeItemAtPath:DevDataDirectory() error:nil];
}

static void DebugBuild() {
  Neither();
  EveryRequest(^(ArdiaLaunchConfig *config) {
    CHECK(config.webUIShell);
    CHECK([config.snapshot[@"webUIShell"] isEqual:@YES]);
    CHECK([config.dataDirectory isEqualToString:DevDataDirectory()]);
    CHECK(![config.dataDirectory isEqualToString:LiveProfile()]);
    CHECK(config.webUIDataDirectoryDefaulted);
    CHECK(config.isolated);
    CHECK([config.configDirectory isEqualToString:[DevDataDirectory() stringByAppendingPathComponent:@"config"]]);
    CHECK([config.engineSwitches containsObject:[@"--ardia-data-dir=" stringByAppendingString:DevDataDirectory()]]);
  });
  ArdiaLaunchConfig *explicitDirectory = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_DATA_DIR" : @"/tmp/scratch-webui"});
  CHECK(explicitDirectory.webUIShell);
  CHECK([explicitDirectory.dataDirectory isEqualToString:@"/tmp/scratch-webui"]);
  CHECK(!explicitDirectory.webUIDataDirectoryDefaulted);
  ArdiaLaunchConfig *host = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_WEBUI_APP" : @"/tmp/Ardia WebUI.app", @"ARDIA_WEBUI_HANDED_OFF" : @"1"});
  CHECK([host.webUIHostApp isEqualToString:@"/tmp/Ardia WebUI.app"]);
  CHECK(host.webUIHandedOff);
  ArdiaLaunchConfig *unrequested = Config(@{@"ARDIA_WEBUI_APP" : @"/tmp/Ardia WebUI.app", @"ARDIA_WEBUI_HANDED_OFF" : @"1"});
  CHECK(unrequested.webUIHostApp == nil);
  CHECK(!unrequested.webUIHandedOff);
  RefusesLiveProfiles();
}
#else
static void ReleaseBuild() {
  Neither();
  EveryRequest(^(ArdiaLaunchConfig *config) {
    CHECK(!config.webUIShell);
    CHECK([config.snapshot[@"webUIShell"] isEqual:@NO]);
    CHECK(config.dataDirectory == nil);
    CHECK(!config.isolated);
    CHECK(!config.webUIDataDirectoryDefaulted);
    CHECK(config.webUIHostApp == nil);
    CHECK(!config.webUIHandedOff);
  });
  ArdiaLaunchConfig *explicitDirectory = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_DATA_DIR" : @"/tmp/scratch-webui"});
  CHECK(!explicitDirectory.webUIShell);
  ArdiaLaunchConfig *linked = Config(@{@"ARDIA_SHELL" : @"webui", @"ARDIA_DATA_DIR" : InHome(@"scratch/live-link")});
  CHECK(!linked.webUIRefusedDataDirectory);
  CheckRefused(linked, @"scratch/live-link");
  CHECK([explicitDirectory.dataDirectory isEqualToString:@"/tmp/scratch-webui"]);
}
#endif

int main() {
  @autoreleasepool {
    MakeHome();
    RefusesLiveProfilesInEveryBuild();
#if DEBUG
    DebugBuild();
    std::printf("launch-config-webui debug: %d failures\n", failures);
#else
    ReleaseBuild();
    std::printf("launch-config-webui release: %d failures\n", failures);
#endif
    [NSFileManager.defaultManager removeItemAtPath:gHome error:nil];
  }
  return failures ? 1 : 0;
}
