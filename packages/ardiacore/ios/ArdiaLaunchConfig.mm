#import "ArdiaLaunchConfig.h"

#import <Security/Security.h>
#import <limits.h>
#import <stdlib.h>
#import <sys/stat.h>
#import <unistd.h>
#import <os/log.h>
#import <pwd.h>

#include <initializer_list>
#include <vector>

namespace {

NSString *const kDataDirVariable = @"ARDIA_DATA_DIR";
NSString *const kBackgroundVariable = @"ARDIA_BACKGROUND";
NSString *const kRemoteDebuggingPortVariable = @"ARDIA_REMOTE_DEBUGGING_PORT";
NSString *const kInstanceVariable = @"ARDIA_INSTANCE";
NSString *const kSwitchesVariable = @"ARDIA_SWITCHES";
NSString *const kTraceVariable = @"ARDIA_TRACE";
NSString *const kTestVariable = @"ARDIA_TEST";
NSString *const kPrewarmVariable = @"ARDIA_PREWARM";
NSString *const kFeedbackURLVariable = @"ARDIA_FEEDBACK_URL";
NSString *const kSwitchesCacheDocument = @"switches-cache.json";
NSString *const kShellVariable = @"ARDIA_SHELL";
NSString *const kShellArgument = @"--ardia-shell=webui";
NSString *const kWebUIShell = @"webui";
NSString *const kWebUIHostAppVariable = @"ARDIA_WEBUI_APP";
NSString *const kWebUIHandedOffVariable = @"ARDIA_WEBUI_HANDED_OFF";
NSString *const kWebUIDevDataFolder = @"Library/Application Support/Ardia WebUI Dev";
NSString *const kApplicationSupportFolder = @"Library/Application Support";
NSString *const kInstalledBundleIdentifier = @"com.ardia.browser";
NSString *const kLegacyProfileFolder = @"Ardia";
NSString *const kLegacyBundleIdentifier = @"com.netnyahoo.browser";
NSString *const kEngineDataFolder = @"Chromium";

NSArray<NSString *> *InstanceKeys() {
  return @[
    @"jsLocation", @"chromiumSwitches", @"downloadsDir", @"updateFeed", @"allowAudio", @"allowOcclusion", @"releaseNotes",
    @"cliHome", @"cliBinDir", @"cliUrl", @"syncFolder", @"sharedFolders", @"importSourceDir", @"importSafariHome", @"officialPluginsFrom",
  ];
}

NSArray<NSString *> *EngineInstanceKeys() {
  return @[ @"downloadsDir" ];
}

NSArray<NSString *> *EngineTestKeys() {
  return @[
    @"keychain", @"keychainHiddenReads", @"keychainFail", @"safeStorageAnswer", @"reauth", @"bluetoothChooser",
    @"externalProtocolNoLaunch", @"externalProtocolApp", @"mediaRouteProvider", @"systemMediaPermission", @"applyProfileGate", @"contextMenu",
    @"loginsDelay", @"loginsReleaseAfter", @"cdpTabsVisible", @"nativeDragRefused",
  ];
}

NSArray<NSString *> *AppTestKeys() {
  return @[
    @"pipSelfTest", @"pipHover", @"fakeFullScreenMs", @"shadersKeyWindow", @"peekStrict", @"peekMesh", @"peekReady", @"peekReduceMotion", @"peekSlow", @"importSecret", @"importDiaBundleId", @"importDiaWindows",
    @"cliInstallScript", @"legacySource", @"legacyCrashAfter", @"bangsUrl", @"onboarding", @"whatsNew", @"telemetry",
    @"liveMock", @"calendarFixture", @"appMenu", @"appDialog", @"loginsTimeout", @"screenRecording", @"systemLocationPermission", @"officialPin",
    @"applePasswordsPanel", @"systemPanelRace", @"controlDoorbell",
  ];
}

NSArray<NSString *> *KeysWhoseValuesHoldCommas() {
  return @[
    @"chromiumSwitches", @"downloadsDir", @"updateFeed", @"cliHome", @"cliBinDir", @"cliUrl", @"syncFolder", @"sharedFolders", @"importSourceDir",
    @"importSafariHome", @"importSecret", @"cliInstallScript", @"legacySource", @"bangsUrl", @"liveMock", @"officialPin", @"officialPluginsFrom",
  ];
}

NSArray<NSString *> *TraceAreas() {
  return @[ @"visibility", @"pip", @"pipZoom", @"trafficLights", @"profileGate" ];
}

NSString *Printable(NSString *line) {
  return [[line componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet] componentsJoinedByString:@"?"];
}

void Note(NSString *line) {
  NSString *printable = Printable(line);
  os_log(OS_LOG_DEFAULT, "[ardia] %{public}@", printable);
  fprintf(stderr, "[ardia] %s\n", printable.UTF8String);
}

NSString *Trimmed(NSString *text) {
  return [text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
}

NSString *Present(NSString *_Nullable value) {
  return value.length ? value : nil;
}

BOOL Truthy(NSString *_Nullable value) {
  return value && ![@[ @"0", @"off", @"false" ] containsObject:value];
}

NSNumber *_Nullable OnOff(NSString *value) {
  if ([@[ @"on", @"1", @"true" ] containsObject:value]) return @YES;
  if ([@[ @"off", @"0", @"false" ] containsObject:value]) return @NO;
  return nil;
}

NSDictionary<NSString *, NSString *> *KeyedEntries(NSString *_Nullable text, NSArray<NSString *> *known, NSString *variable) {
  NSMutableDictionary<NSString *, NSString *> *entries = [NSMutableDictionary dictionary];
  if (!text.length) return entries;
  NSMutableArray<NSString *> *pieces = [NSMutableArray array];
  NSString *previousKey = nil;
  for (NSString *piece in [text componentsSeparatedByString:@","]) {
    NSString *head = Trimmed([piece componentsSeparatedByString:@"="].firstObject ?: @"");
    if (![known containsObject:head] && [KeysWhoseValuesHoldCommas() containsObject:previousKey]) {
      pieces[pieces.count - 1] = [pieces.lastObject stringByAppendingFormat:@",%@", piece];
      continue;
    }
    [pieces addObject:piece];
    previousKey = head;
  }
  for (NSString *piece in pieces) {
    const NSRange equals = [piece rangeOfString:@"="];
    NSString *key = Trimmed(equals.location == NSNotFound ? piece : [piece substringToIndex:equals.location]);
    if (!key.length) continue;
    if (![known containsObject:key]) {
      Note([NSString stringWithFormat:@"%@: unknown key %@ ignored", variable, key]);
      continue;
    }
    entries[key] = equals.location == NSNotFound ? @"1" : Trimmed([piece substringFromIndex:NSMaxRange(equals)]);
  }
  return entries;
}

NSDictionary<NSString *, NSNumber *> *SwitchEntries(NSString *_Nullable text) {
  NSMutableDictionary<NSString *, NSNumber *> *entries = [NSMutableDictionary dictionary];
  for (NSString *piece in [text ?: @"" componentsSeparatedByString:@","]) {
    NSArray<NSString *> *pair = [piece componentsSeparatedByString:@"="];
    if (pair.count != 2) continue;
    NSString *name = Trimmed(pair[0]);
    NSNumber *value = OnOff(Trimmed(pair[1]));
    if (name.length && value) entries[name] = value;
  }
  return entries;
}

NSSet<NSString *> *AreaEntries(NSString *_Nullable text) {
  NSMutableSet<NSString *> *areas = [NSMutableSet set];
  for (NSString *piece in [text ?: @"" componentsSeparatedByString:@","]) {
    NSString *area = Trimmed(piece);
    if (!area.length) continue;
    if (![TraceAreas() containsObject:area]) Note([NSString stringWithFormat:@"%@: unknown area %@ ignored", kTraceVariable, area]);
    else [areas addObject:area];
  }
  return areas;
}

NSString *_Nullable StandardizedDirectory(NSString *_Nullable path) {
  if (!path.length) return nil;
  if (!path.absolutePath) path = [NSFileManager.defaultManager.currentDirectoryPath stringByAppendingPathComponent:path];
  return path.stringByStandardizingPath;
}

BOOL BackgroundValue(NSString *_Nullable value) {
  return value.length && ![value isEqualToString:@"0"];
}

NSString *Kebab(NSString *key) {
  NSMutableString *kebab = [NSMutableString string];
  for (NSUInteger i = 0; i < key.length; i++) {
    const unichar c = [key characterAtIndex:i];
    if (c >= 'A' && c <= 'Z') [kebab appendFormat:@"-%C", (unichar)(c - 'A' + 'a')];
    else [kebab appendFormat:@"%C", c];
  }
  return kebab;
}

NSString *Joined(NSDictionary<NSString *, NSString *> *entries, NSArray<NSString *> *keys) {
  NSMutableArray<NSString *> *parts = [NSMutableArray array];
  for (NSString *key in keys)
    if (NSString *value = entries[key]) [parts addObject:[value isEqualToString:@"1"] ? key : [NSString stringWithFormat:@"%@=%@", key, value]];
  return [parts componentsJoinedByString:@","];
}

#if DEBUG
BOOL WebUIShellRequested(NSString *_Nullable shell, NSArray<NSString *> *arguments) {
  if ([Trimmed(shell ?: @"").lowercaseString isEqualToString:kWebUIShell]) return YES;
  for (NSUInteger i = 1; i < arguments.count; i++)
    if ([arguments[i].lowercaseString isEqualToString:kShellArgument]) return YES;
  return NO;
}
#endif

NSString *RealPath(NSString *path) {
  char resolved[PATH_MAX];
  return realpath(path.fileSystemRepresentation, resolved) ? [NSString stringWithUTF8String:resolved] : nil;
}

const int kSymbolicLinkHopLimit = 40;

NSString *_Nullable LinkTarget(NSString *path) {
  struct stat link;
  if (lstat(path.fileSystemRepresentation, &link) != 0 || !S_ISLNK(link.st_mode)) return nil;
  char target[PATH_MAX];
  const ssize_t length = readlink(path.fileSystemRepresentation, target, sizeof(target) - 1);
  if (length <= 0 || length >= (ssize_t)sizeof(target) - 1) return @"";
  target[length] = '\0';
  return [NSFileManager.defaultManager stringWithFileSystemRepresentation:target length:(NSUInteger)length] ?: @"";
}

NSString *_Nullable CanonicalPath(NSString *path) {
  if (!path.absolutePath) path = [NSFileManager.defaultManager.currentDirectoryPath stringByAppendingPathComponent:path];
  NSMutableArray<NSString *> *pending = [path.pathComponents mutableCopy];
  NSString *resolved = @"/";
  int hops = 0;
  while (pending.count) {
    NSString *component = pending.firstObject;
    [pending removeObjectAtIndex:0];
    if (!component.length || [component isEqualToString:@"/"] || [component isEqualToString:@"."]) continue;
    if ([component isEqualToString:@".."]) {
      resolved = resolved.stringByDeletingLastPathComponent;
      continue;
    }
    NSString *next = [resolved stringByAppendingPathComponent:component];
    if (NSString *real = RealPath(next)) {
      resolved = real;
      continue;
    }
    NSString *target = LinkTarget(next);
    if (!target) {
      resolved = next;
      continue;
    }
    if (!target.length || ++hops > kSymbolicLinkHopLimit) return nil;
    if (target.absolutePath) resolved = @"/";
    [pending replaceObjectsInRange:NSMakeRange(0, 0) withObjectsFromArray:target.pathComponents];
  }
  return resolved;
}

BOOL SameFile(const struct stat &a, const struct stat &b) {
  return a.st_dev == b.st_dev && a.st_ino == b.st_ino;
}

BOOL IsSymbolicLink(NSString *path) {
  struct stat link;
  return lstat(path.fileSystemRepresentation, &link) == 0 && S_ISLNK(link.st_mode);
}

NSString *NearestExistingAncestor(NSString *path) {
  struct stat status;
  while (path.length > 1 && stat(path.fileSystemRepresentation, &status) != 0) path = path.stringByDeletingLastPathComponent;
  return path;
}

BOOL CaseInsensitiveVolume(NSString *path) {
  return pathconf(NearestExistingAncestor(path).fileSystemRepresentation, _PC_CASE_SENSITIVE) != 1;
}

NSString *Comparable(NSString *canonical, BOOL caseInsensitive) {
  NSString *normalized = canonical.precomposedStringWithCanonicalMapping;
  return caseInsensitive ? normalized.lowercaseString : normalized;
}

struct LiveRoot {
  NSString *canonical;
  NSString *comparable;
  BOOL caseInsensitive;
  BOOL exists;
  struct stat status;
};

NSString *AccountHomeDirectory() {
  const struct passwd *account = getpwuid(getuid());
  if (account && account->pw_dir && account->pw_dir[0] == '/') return [NSString stringWithUTF8String:account->pw_dir];
  return NSHomeDirectoryForUser(NSUserName()) ?: NSHomeDirectory();
}

NSArray<NSString *> *HomeDirectories(std::initializer_list<NSString *_Nullable> candidates) {
  NSMutableOrderedSet<NSString *> *homes = [NSMutableOrderedSet orderedSet];
  for (NSString *candidate : candidates)
    if ([candidate isKindOfClass:NSString.class] && candidate.absolutePath) [homes addObject:candidate.stringByStandardizingPath];
  return homes.array;
}

NSString *CanonicalRoot(NSString *path) {
  return CanonicalPath(path) ?: path.stringByStandardizingPath;
}

std::vector<LiveRoot> LiveProfileRoots(NSArray<NSString *> *homes) {
  NSMutableOrderedSet<NSString *> *names =
      [NSMutableOrderedSet orderedSetWithArray:@[ kInstalledBundleIdentifier, kLegacyProfileFolder, kLegacyBundleIdentifier ]];
  if (NSString *running = NSBundle.mainBundle.bundleIdentifier) [names addObject:running];
  NSMutableOrderedSet<NSString *> *canonicalRoots = [NSMutableOrderedSet orderedSet];
  for (NSString *home in homes) {
    NSString *support = [home stringByAppendingPathComponent:kApplicationSupportFolder];
    for (NSString *name in names) {
      NSString *root = [support stringByAppendingPathComponent:name];
      [canonicalRoots addObject:CanonicalRoot(root)];
      NSString *engineData = [root stringByAppendingPathComponent:kEngineDataFolder];
      if (IsSymbolicLink(engineData)) [canonicalRoots addObject:CanonicalRoot(engineData)];
    }
  }
  std::vector<LiveRoot> roots;
  for (NSString *canonical in canonicalRoots) {
    LiveRoot root{};
    root.canonical = canonical;
    root.caseInsensitive = CaseInsensitiveVolume(canonical);
    root.comparable = Comparable(canonical, root.caseInsensitive);
    root.exists = stat(canonical.fileSystemRepresentation, &root.status) == 0;
    roots.push_back(root);
  }
  return roots;
}

BOOL Within(NSString *canonical, const LiveRoot &root) {
  NSString *candidate = Comparable(canonical, root.caseInsensitive);
  if ([candidate isEqualToString:root.comparable] || [candidate hasPrefix:[root.comparable stringByAppendingString:@"/"]]) return YES;
  if (!root.exists) return NO;
  for (NSString *ancestor = canonical; ancestor.length > 1; ancestor = ancestor.stringByDeletingLastPathComponent) {
    struct stat status;
    if (stat(ancestor.fileSystemRepresentation, &status) == 0 && SameFile(status, root.status)) return YES;
  }
  return NO;
}

NSArray<NSString *> *ScratchPathsToCheck(NSString *path) {
  NSString *engineData = [path stringByAppendingPathComponent:kEngineDataFolder];
  NSMutableArray<NSString *> *paths = [NSMutableArray arrayWithObjects:path, engineData, nil];
  for (NSString *folder in @[ path, engineData ])
    for (NSString *name in [NSFileManager.defaultManager contentsOfDirectoryAtPath:folder error:nil]) {
      NSString *child = [folder stringByAppendingPathComponent:name];
      if (IsSymbolicLink(child)) [paths addObject:child];
    }
  return paths;
}

BOOL InsideLiveProfile(NSString *path, NSArray<NSString *> *homes) {
  const std::vector<LiveRoot> roots = LiveProfileRoots(homes);
  for (NSString *candidate in ScratchPathsToCheck(path)) {
    NSString *canonical = CanonicalPath(candidate);
    if (!canonical) return YES;
    for (const LiveRoot &root : roots)
      if (Within(canonical, root)) return YES;
  }
  return NO;
}

BOOL SignedForDistribution() {
  SecCodeRef code = nullptr;
  if (SecCodeCopySelf(kSecCSDefaultFlags, &code) != errSecSuccess) return YES;
  SecRequirementRef requirement = nullptr;
  const OSStatus made = SecRequirementCreateWithString(
      CFSTR("anchor apple generic and "
            "(certificate leaf[field.1.2.840.113635.100.6.1.9] exists or "
            "certificate 1[field.1.2.840.113635.100.6.2.6] exists and "
            "certificate leaf[field.1.2.840.113635.100.6.1.13] exists)"),
      kSecCSDefaultFlags, &requirement);
  if (made != errSecSuccess) {
    CFRelease(code);
    return YES;
  }
  const BOOL distribution = SecCodeCheckValidity(code, kSecCSDefaultFlags, requirement) == errSecSuccess;
  CFRelease(requirement);
  CFRelease(code);
  return distribution;
}

}

@implementation ArdiaLaunchConfig {
  NSDictionary<NSString *, NSString *> *_instance;
  NSDictionary<NSString *, NSNumber *> *_switches;
  NSDictionary<NSString *, NSNumber *> *_cachedSwitches;
  NSSet<NSString *> *_requestedAreas;
  NSDictionary<NSString *, NSString *> *_requestedTest;
  BOOL (^_signedForDistribution)(void);
  NSNumber *_testInstance;
  NSDictionary<NSString *, NSString *> *_environmentForChildProcesses;
  NSArray<NSString *> *_homeDirectories;
  NSString *_canonicalDataDirectory;
}

+ (ArdiaLaunchConfig *)shared {
  static ArdiaLaunchConfig *shared;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    shared = [[ArdiaLaunchConfig alloc] initWithEnvironment:NSProcessInfo.processInfo.environment
                                                  arguments:NSProcessInfo.processInfo.arguments
                                              homeDirectory:NSHomeDirectory()
                                       accountHomeDirectory:AccountHomeDirectory()
                                      signedForDistribution:^BOOL { return SignedForDistribution(); }];
  });
  return shared;
}

- (instancetype)initWithEnvironment:(NSDictionary<NSString *, NSString *> *)environment
                          arguments:(NSArray<NSString *> *)arguments
                      homeDirectory:(NSString *)homeDirectory
              signedForDistribution:(BOOL (^)(void))signedForDistribution {
  return [self initWithEnvironment:environment
                         arguments:arguments
                     homeDirectory:homeDirectory
              accountHomeDirectory:AccountHomeDirectory()
             signedForDistribution:signedForDistribution];
}

- (instancetype)initWithEnvironment:(NSDictionary<NSString *, NSString *> *)environment
                          arguments:(NSArray<NSString *> *)arguments
                      homeDirectory:(NSString *)homeDirectory
               accountHomeDirectory:(NSString *)accountHomeDirectory
              signedForDistribution:(BOOL (^)(void))signedForDistribution {
  if ((self = [super init])) {
    NSArray<NSString *> *homes = HomeDirectories({homeDirectory, accountHomeDirectory, environment[@"HOME"]});
    NSString *requested = Present(environment[kDataDirVariable]);
    _dataDirectory = StandardizedDirectory(requested);
    if (_dataDirectory && (InsideLiveProfile(_dataDirectory, homes) || InsideLiveProfile(requested, homes))) {
      Note([NSString stringWithFormat:@"%@ refused: it points into the installed app's profile; pass a copy", kDataDirVariable]);
      _dataDirectory = nil;
      _refusedDataDirectory = YES;
    }
#if DEBUG
    _webUIShell = WebUIShellRequested(environment[kShellVariable], arguments);
    if (_webUIShell) {
      _webUIHostApp = Present(environment[kWebUIHostAppVariable]);
      _webUIHandedOff = Present(environment[kWebUIHandedOffVariable]) != nil;
      NSString *devData = [homeDirectory stringByAppendingPathComponent:kWebUIDevDataFolder];
      if (!_dataDirectory && !_refusedDataDirectory) {
        if (InsideLiveProfile(devData, homes)) _refusedDataDirectory = YES;
        else {
          _dataDirectory = devData;
          _webUIDataDirectoryDefaulted = YES;
        }
      }
      if (_refusedDataDirectory) {
        Note([NSString stringWithFormat:@"%@=webui refused: its data dir points into the installed app's profile; pass a copy in %@", kShellVariable, kDataDirVariable]);
        _webUIShell = NO;
        _webUIHostApp = nil;
        _webUIHandedOff = NO;
        _webUIRefusedDataDirectory = YES;
      }
    }
#endif
    _homeDirectories = homes;
    _canonicalDataDirectory = _dataDirectory ? CanonicalPath(_dataDirectory) : nil;
    _configDirectory = _dataDirectory ? [_dataDirectory stringByAppendingPathComponent:@"config"]
                                      : [NSHomeDirectory() stringByAppendingPathComponent:@".config/ardia"];
    _background = BackgroundValue(environment[kBackgroundVariable]);
    const NSInteger port = Trimmed(environment[kRemoteDebuggingPortVariable] ?: @"").integerValue;
    _remoteDebuggingPort = port > 0 && port < 65536 ? @(port) : nil;
    _prewarm = Present(environment[kPrewarmVariable]) != nil;
    _feedbackURL = Present(environment[kFeedbackURLVariable]);
    _instance = KeyedEntries(environment[kInstanceVariable], InstanceKeys(), kInstanceVariable);
    _switches = SwitchEntries(environment[kSwitchesVariable]);
    _requestedAreas = AreaEntries(environment[kTraceVariable]);
    _requestedTest = KeyedEntries(environment[kTestVariable], [EngineTestKeys() arrayByAddingObjectsFromArray:AppTestKeys()], kTestVariable);
    _signedForDistribution = [signedForDistribution copy];
    NSMutableDictionary<NSString *, NSString *> *inherited = [NSMutableDictionary dictionary];
    [environment enumerateKeysAndObjectsUsingBlock:^(NSString *name, NSString *value, BOOL *) {
      if (![name hasPrefix:@"ARDIA_"]) inherited[name] = value;
    }];
    _environmentForChildProcesses = inherited;
    if ((_requestedAreas.count || _requestedTest.count) && !self.testInstance)
      Note([NSString stringWithFormat:@"%@ and %@ ignored: not a test instance (%@)", kTestVariable, kTraceVariable,
                                      _dataDirectory ? @"signed for distribution" : @"no scratch ARDIA_DATA_DIR"]);
  }
  return self;
}

- (BOOL)recheckDataDirectory {
  if (_refusedDataDirectory) return NO;
  if (!_dataDirectory) return YES;
  NSString *canonical = CanonicalPath(_dataDirectory);
  return canonical && _canonicalDataDirectory && !InsideLiveProfile(_dataDirectory, _homeDirectories) && [canonical isEqualToString:_canonicalDataDirectory];
}

- (BOOL)isolated {
  return _dataDirectory != nil;
}

- (BOOL)testInstance {
  @synchronized(self) {
    if (!_testInstance) _testInstance = @(_dataDirectory != nil && !_signedForDistribution());
    return _testInstance.boolValue;
  }
}

- (NSString *)instance:(NSString *)key {
  return Present(_instance[key]);
}

- (BOOL)instanceFlag:(NSString *)key {
  return Truthy([self instance:key]);
}

- (NSDictionary<NSString *, NSNumber *> *)cachedSwitches {
  @synchronized(self) {
    if (!_cachedSwitches) _cachedSwitches = [self readCachedSwitches];
    return _cachedSwitches;
  }
}

- (NSDictionary<NSString *, NSNumber *> *)readCachedSwitches {
  NSString *directory = _dataDirectory;
  if (!directory) {
    NSString *support = NSSearchPathForDirectoriesInDomains(NSApplicationSupportDirectory, NSUserDomainMask, YES).firstObject;
    directory = [support stringByAppendingPathComponent:NSBundle.mainBundle.bundleIdentifier ?: @"com.ardia.browser"];
  }
  NSData *data = [NSData dataWithContentsOfFile:[directory stringByAppendingPathComponent:kSwitchesCacheDocument]];
  NSDictionary *cache = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  NSDictionary *saved = [cache isKindOfClass:NSDictionary.class] && [cache[@"switches"] isKindOfClass:NSDictionary.class] ? cache[@"switches"] : @{};
  NSMutableDictionary<NSString *, NSNumber *> *switches = [NSMutableDictionary dictionary];
  [saved enumerateKeysAndObjectsUsingBlock:^(id name, id value, BOOL *) {
    if ([name isKindOfClass:NSString.class] && [value isKindOfClass:NSNumber.class] && CFGetTypeID((__bridge CFTypeRef)value) == CFBooleanGetTypeID())
      switches[name] = value;
  }];
  return [switches copy];
}

- (BOOL)switchOn:(NSString *)name {
  if (NSNumber *said = _switches[name]) return said.boolValue;
  if (NSNumber *cached = self.cachedSwitches[name]) return cached.boolValue;
  return YES;
}

- (BOOL)experimentOn:(NSString *)name {
  return _switches[name].boolValue;
}

- (BOOL)traced:(NSString *)area {
  return [_requestedAreas containsObject:area] && self.testInstance;
}

- (NSString *)testValue:(NSString *)key {
  NSString *value = _requestedTest[key];
  return value && self.testInstance ? value : nil;
}

- (BOOL)testFlag:(NSString *)key {
  return Truthy([self testValue:key]);
}

- (NSDictionary<NSString *, NSString *> *)honouredTest {
  return self.testInstance ? _requestedTest : @{};
}

- (NSSet<NSString *> *)honouredAreas {
  return self.testInstance ? _requestedAreas : [NSSet set];
}

- (NSArray<NSString *> *)engineSwitches {
  NSMutableArray<NSString *> *switches = [NSMutableArray array];
  if (_background) [switches addObject:@"--ardia-background"];
  if (_dataDirectory) [switches addObject:[@"--ardia-data-dir=" stringByAppendingString:_dataDirectory]];
  for (NSString *key in EngineInstanceKeys())
    if (NSString *value = [self instance:key]) [switches addObject:[NSString stringWithFormat:@"--ardia-%@=%@", Kebab(key), value]];
  if (_switches.count) {
    NSMutableArray<NSString *> *parts = [NSMutableArray array];
    for (NSString *name in [_switches.allKeys sortedArrayUsingSelector:@selector(compare:)])
      [parts addObject:[NSString stringWithFormat:@"%@=%@", name, _switches[name].boolValue ? @"on" : @"off"]];
    [switches addObject:[@"--ardia-switches=" stringByAppendingString:[parts componentsJoinedByString:@","]]];
  }
  NSString *test = Joined(self.honouredTest, EngineTestKeys());
  if (test.length) [switches addObject:[@"--ardia-test=" stringByAppendingString:test]];
  NSArray<NSString *> *areas = [self.honouredAreas.allObjects sortedArrayUsingSelector:@selector(compare:)];
  if (areas.count) [switches addObject:[@"--ardia-trace=" stringByAppendingString:[areas componentsJoinedByString:@","]]];
  return switches;
}

- (NSDictionary<NSString *, id> *)snapshot {
  NSMutableDictionary<NSString *, id> *switches = [NSMutableDictionary dictionary];
  [_switches enumerateKeysAndObjectsUsingBlock:^(NSString *name, NSNumber *on, BOOL *) { switches[name] = on; }];
  return @{
    @"dataDirectory" : _dataDirectory ?: NSNull.null,
    @"configDirectory" : _configDirectory,
    @"background" : @(_background),
    @"isolated" : @(self.isolated),
    @"testInstance" : @(self.testInstance),
    @"instance" : _instance,
    @"switches" : switches,
    @"trace" : [self.honouredAreas.allObjects sortedArrayUsingSelector:@selector(compare:)],
    @"test" : self.honouredTest,
    @"feedbackURL" : _feedbackURL ?: NSNull.null,
    @"webUIShell" : @(_webUIShell),
    @"refusedDataDirectory" : @(_refusedDataDirectory),
    @"webUIRefusedDataDirectory" : @(_webUIRefusedDataDirectory),
  };
}

@end
