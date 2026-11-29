#import "../ios/ArdiaLaunchConfig.h"

#include <cstdio>
#include <cstdlib>
#include <fcntl.h>
#include <initializer_list>
#include <limits.h>
#include <unistd.h>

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
static BOOL gCaseInsensitive;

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

static NSString *LegacyProfile() {
  return InHome(@"Library/Application Support/com.netnyahoo.browser");
}

static void MakeHome() {
  const char *temporary = std::getenv("TMPDIR");
  NSString *base = temporary && *temporary ? [NSString stringWithUTF8String:temporary] : @"/tmp";
  NSString *pattern = [base stringByAppendingPathComponent:@"ardia-launch-config-XXXXXX"];
  char buffer[PATH_MAX];
  strlcpy(buffer, pattern.fileSystemRepresentation, sizeof(buffer));
  gHome = [NSString stringWithUTF8String:mkdtemp(buffer)];
  gCaseInsensitive = pathconf(gHome.fileSystemRepresentation, _PC_CASE_SENSITIVE) != 1;
  NSFileManager *files = NSFileManager.defaultManager;
  for (NSString *folder in @[ @"Library/Application Support/com.ardia.browser/Chromium/Default", @"Library/Application Support/Ardia", @"scratch",
                              @"Library/Application Support/com.netnyahoo.browser", @"external-engine/Default", @"scratch/other" ])
    [files createDirectoryAtPath:InHome(folder) withIntermediateDirectories:YES attributes:nil error:nil];
  [@"{}" writeToFile:InHome(@"Library/Application Support/com.ardia.browser/Chromium/Local State") atomically:NO encoding:NSUTF8StringEncoding error:nil];
  [files createSymbolicLinkAtPath:[LegacyProfile() stringByAppendingPathComponent:@"Chromium"] withDestinationPath:InHome(@"external-engine") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/netnyahoo-link") withDestinationPath:LegacyProfile() error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/external-link") withDestinationPath:InHome(@"external-engine") error:nil];
  for (NSString *folder in @[ @"scratch/engine-netnyahoo", @"scratch/child-default/Chromium", @"scratch/child-profile/Chromium", @"scratch/child-top",
                              @"scratch/child-state/Chromium", @"scratch/child-external/Chromium", @"scratch/child-safe/Chromium/Real" ])
    [files createDirectoryAtPath:InHome(folder) withIntermediateDirectories:YES attributes:nil error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/engine-netnyahoo/Chromium") withDestinationPath:LegacyProfile() error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-default/Chromium/Default") withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser/Chromium/Default") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-profile/Chromium/Profile 1") withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser/Chromium") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-top/Preferences") withDestinationPath:InHome(@"Library/Application Support/Ardia") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-state/Chromium/Local State") withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser/Chromium/Local State") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-external/Chromium/Default") withDestinationPath:InHome(@"external-engine/Default") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-safe/Chromium/Default") withDestinationPath:InHome(@"scratch/other") error:nil];
  [files createSymbolicLinkAtPath:InHome(@"scratch/child-safe/Chromium/Missing") withDestinationPath:InHome(@"scratch/never-made") error:nil];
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
  NSMutableArray<NSString *> *paths = [NSMutableArray arrayWithArray:@[
    @"Library/Application Support/com.ardia.browser",
    @"Library/Application Support/com.ardia.browser/",
    @"Library/Application Support/com.ardia.browser//",
    @"Library/Application Support/com.ardia.browser/Chromium",
    @"Library/Application Support/com.ardia.browser/Chromium/Default",
    @"Library/Application Support/com.ardia.browser/not-made-yet",
    @"Library/Application Support/com.ardia.browser/not-made-yet/deeper/still",
    @"Library/Application Support/Ardia",
    @"Library/Application Support/Ardia/Default",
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
    @"Library/Application Support/com.netnyahoo.browser",
    @"Library/Application Support/com.netnyahoo.browser/not-made-yet",
    @"Library/Application Support/com.netnyahoo.browser/Chromium",
    @"Library/Application Support/com.netnyahoo.browser/Chromium/Default",
    @"scratch/netnyahoo-link",
    @"scratch/netnyahoo-link/not-made-yet",
    @"scratch/engine-netnyahoo",
    @"scratch/support-link/com.netnyahoo.browser",
    @"external-engine",
    @"external-engine/Default",
    @"external-engine/not-made-yet",
    @"scratch/external-link",
    @"scratch/external-link/Default",
    @"scratch/child-default",
    @"scratch/child-profile",
    @"scratch/child-top",
    @"scratch/child-state",
    @"scratch/child-external",
    @"scratch",
  ]];
  if (gCaseInsensitive)
    [paths addObjectsFromArray:@[ @"library/application support/COM.ARDIA.BROWSER", @"Library/Application Support/COM.NETNYAHOO.browser/x" ]];
  return paths;
}

static NSArray<NSString *> *SafePaths() {
  NSMutableArray<NSString *> *paths = [NSMutableArray arrayWithArray:@[
    @"scratch/webui", @"Library/Application Support/Ardia WebUI Dev", @"Library/Application Support/com.ardia.browser-copy",
    @"Library/Application Support/Ardia copy", @"scratch/../scratch/fresh", @"scratch/engine-own", @"scratch/deep/../../../../scratch/after-climb",
    @"scratch/support-link", @"scratch/support-link/Ardia Dev", @"scratch/home-link/scratch/fresh", @"scratch/child-safe",
    @"Library/Application Support/com.netnyahoo.browser-copy", @"external-engine-copy",
  ]];
  if (!gCaseInsensitive)
    [paths addObjectsFromArray:@[ @"library/application support/COM.ARDIA.BROWSER", @"Library/Application Support/COM.NETNYAHOO.browser/x" ]];
  return paths;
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

static NSArray<NSString *> *Aliases() {
  char resolved[PATH_MAX];
  NSString *realHome = realpath(gHome.fileSystemRepresentation, resolved) ? [NSString stringWithUTF8String:resolved] : gHome;
  NSString *suffix = @"Library/Application Support/com.ardia.browser";
  NSMutableArray<NSString *> *aliases = [NSMutableArray array];
  if (![realHome isEqualToString:gHome]) {
    [aliases addObject:[realHome stringByAppendingPathComponent:suffix]];
    [aliases addObject:[[realHome stringByAppendingPathComponent:suffix] stringByAppendingPathComponent:@"not-made-yet"]];
  }
  if ([realHome hasPrefix:@"/private/"]) [aliases addObject:[[@"/System/Volumes/Data" stringByAppendingString:realHome] stringByAppendingPathComponent:suffix]];
  return aliases;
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
  for (NSString *alias in Aliases()) {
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

static NSString *Captured(void (^run)(void)) {
  NSString *file = InHome(@"stderr.txt");
  fflush(stderr);
  const int saved = dup(STDERR_FILENO);
  const int target = open(file.fileSystemRepresentation, O_WRONLY | O_CREAT | O_TRUNC, 0600);
  dup2(target, STDERR_FILENO);
  close(target);
  run();
  fflush(stderr);
  dup2(saved, STDERR_FILENO);
  close(saved);
  return [NSString stringWithContentsOfFile:file encoding:NSUTF8StringEncoding error:nil] ?: @"";
}

static void CaseFoldsOnlyOnCaseInsensitiveVolumes() {
  NSString *bare = InHome(@"bare-home");
  [NSFileManager.defaultManager createDirectoryAtPath:bare withIntermediateDirectories:YES attributes:nil error:nil];
  ArdiaLaunchConfig *(^inBare)(NSString *) = ^(NSString *path) {
    return [[ArdiaLaunchConfig alloc] initWithEnvironment:@{@"ARDIA_DATA_DIR" : [bare stringByAppendingPathComponent:path]}
                                                arguments:@[ kExecutable ]
                                            homeDirectory:bare
                                    signedForDistribution:^BOOL { return NO; }];
  };
  CHECK(inBare(@"Library/Application Support/com.ardia.browser/not-made-yet").refusedDataDirectory);
  CHECK(inBare(@"Library/Application Support/com.netnyahoo.browser").refusedDataDirectory);
  CHECK(!inBare(@"Library/Application Support/com.ardia.browser-copy").refusedDataDirectory);
  for (NSString *variant in @[ @"library/application support/COM.ARDIA.BROWSER/x", @"Library/Application Support/Com.Netnyahoo.Browser",
                               @"LIBRARY/Application Support/ardia" ]) {
    ArdiaLaunchConfig *config = inBare(variant);
    if (config.refusedDataDirectory != gCaseInsensitive) std::printf("FAIL case %s on a %s volume\n", variant.UTF8String, gCaseInsensitive ? "case-insensitive" : "case-sensitive");
    CHECK(config.refusedDataDirectory == gCaseInsensitive);
  }
  NSString *decomposedHome = InHome(@"Jose\u0301");
  [NSFileManager.defaultManager createDirectoryAtPath:decomposedHome withIntermediateDirectories:YES attributes:nil error:nil];
  ArdiaLaunchConfig *composed = [[ArdiaLaunchConfig alloc]
      initWithEnvironment:@{@"ARDIA_DATA_DIR" : InHome(@"Jos\u00e9/Library/Application Support/com.ardia.browser/not-made-yet")}
                arguments:@[ kExecutable ]
            homeDirectory:decomposedHome
    signedForDistribution:^BOOL { return NO; }];
  CHECK(composed.refusedDataDirectory);
}

static void RefusalNotesEchoNoControlCharacters() {
  NSString *hostile = [LiveProfile() stringByAppendingPathComponent:@"x\n[ardia] forged\u202e\x1b[2J"];
  NSString *output = Captured(^{
    CheckRefused(Config(@{@"ARDIA_DATA_DIR" : hostile, @"ARDIA_INSTANCE" : @"bad\nkey\u202e=1"}), @"hostile");
  });
  CHECK([output containsString:@"ARDIA_DATA_DIR refused: it points into the installed app's profile"]);
  CHECK([output containsString:@"bad?key?"]);
  CHECK(![output containsString:@"forged"]);
  CHECK(![output containsString:@"\x1b"]);
  CHECK(![output containsString:@"\u202e"]);
  for (NSString *line in [output componentsSeparatedByString:@"\n"]) CHECK(!line.length || [line hasPrefix:@"[ardia] "]);
}

static void RecheckCatchesASwapAfterLaunch() {
  NSFileManager *files = NSFileManager.defaultManager;
  NSString *swapped = InHome(@"scratch-later/swapped");
  [files createDirectoryAtPath:swapped withIntermediateDirectories:YES attributes:nil error:nil];
  ArdiaLaunchConfig *config = Config(@{@"ARDIA_DATA_DIR" : swapped});
  CHECK(config.isolated);
  CHECK([config recheckDataDirectory]);
  [files createDirectoryAtPath:[swapped stringByAppendingPathComponent:@"Chromium/Default"] withIntermediateDirectories:YES attributes:nil error:nil];
  CHECK([config recheckDataDirectory]);
  [files removeItemAtPath:swapped error:nil];
  [files createSymbolicLinkAtPath:swapped withDestinationPath:LiveProfile() error:nil];
  CHECK(![config recheckDataDirectory]);

  NSString *elsewhere = InHome(@"scratch-later/moved");
  [files createDirectoryAtPath:elsewhere withIntermediateDirectories:YES attributes:nil error:nil];
  NSString *retargeted = InHome(@"scratch-later/retargeted");
  [files createDirectoryAtPath:retargeted withIntermediateDirectories:YES attributes:nil error:nil];
  ArdiaLaunchConfig *retarget = Config(@{@"ARDIA_DATA_DIR" : retargeted});
  CHECK([retarget recheckDataDirectory]);
  [files removeItemAtPath:retargeted error:nil];
  [files createSymbolicLinkAtPath:retargeted withDestinationPath:elsewhere error:nil];
  CHECK(![retarget recheckDataDirectory]);

  NSString *grown = InHome(@"scratch-later/grown");
  [files createDirectoryAtPath:[grown stringByAppendingPathComponent:@"Chromium"] withIntermediateDirectories:YES attributes:nil error:nil];
  ArdiaLaunchConfig *growing = Config(@{@"ARDIA_DATA_DIR" : grown});
  CHECK([growing recheckDataDirectory]);
  [files createSymbolicLinkAtPath:[grown stringByAppendingPathComponent:@"Chromium/Default"]
              withDestinationPath:InHome(@"Library/Application Support/com.ardia.browser/Chromium/Default")
                            error:nil];
  CHECK(![growing recheckDataDirectory]);

  NSString *made = InHome(@"scratch-later/made-at-launch");
  ArdiaLaunchConfig *missing = Config(@{@"ARDIA_DATA_DIR" : made});
  [files createDirectoryAtPath:[made stringByAppendingPathComponent:@"Chromium"] withIntermediateDirectories:YES attributes:nil error:nil];
  CHECK([missing recheckDataDirectory]);

  CHECK([Config(@{}) recheckDataDirectory]);
  CHECK(![Config(@{@"ARDIA_DATA_DIR" : LiveProfile()}) recheckDataDirectory]);
}

static void UserDataDirectorySwitches() {
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir=/x", "next") == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("-user-data-dir=/x", nullptr) == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--USER-DATA-DIR=/x", nullptr) == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir= /x", nullptr) == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir /x", nullptr) == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir", "/Users/me/Library/Application Support/com.ardia.browser/Chromium") == 2);
  CHECK(ArdiaUserDataDirectorySwitchSpan("-user-data-dir", "/x") == 2);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir", "--enable-logging") == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir", nullptr) == 1);
  CHECK(ArdiaUserDataDirectorySwitchSpan("--user-data-dir=", nullptr) == 1);
  for (const char *other : {"--user-data-directory=/x", "--user-data-dir-x", "---user-data-dir=/x", "user-data-dir=/x", "--profile-directory=Default",
                            "--ardia-data-dir=/x", "--", "-", "", "https://example.com/--user-data-dir=/x"})
    CHECK(ArdiaUserDataDirectorySwitchSpan(other, "/x") == 0);
  CHECK(ArdiaUserDataDirectorySwitchSpan(nullptr, "/x") == 0);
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
  for (NSString *alias in Aliases()) {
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
    CaseFoldsOnlyOnCaseInsensitiveVolumes();
    RefusalNotesEchoNoControlCharacters();
    RecheckCatchesASwapAfterLaunch();
    UserDataDirectorySwitches();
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
