#import "ArdiaWebViewInternal.h"
#import "ArdiaRuntime.h"

using namespace ardia_web_view;
using namespace ardia_runtime;

@implementation ArdiaWebView (PageCommands)

- (void)emitMedia {
  const BOOL playing = _tab.audible;
  const BOOL muted = _tab ? _tab.muted : _muted;
  [self emit:@"media" payload:@{@"playing" : @(playing), @"muted" : @(muted)}];
}

- (void)emitZoom {
  [self emitZoomByUser:NO];
}

- (void)emitZoomByUser:(BOOL)user {
  [self emitZoomByUser:user scroll:nil];
}

- (void)emitZoomByUser:(BOOL)user scroll:(NSString *)scroll {
  const double zoom = _tab ? _tab.zoomFactor : 1;
  [self emit:@"zoom"
      payload:@{
        @"zoom" : @(round(zoom * 100) / 100),
        @"host" : [NSURL URLWithString:_tab.url ?: @""].host.lowercaseString ?: @"",
        @"isDefault" : @(fabs(zoom - 1) < 0.001),
        @"pinchScale" : @(_reports.pinchScale ?: 1),
        @"user" : @(user),
        @"scroll" : scroll ?: @"",
      }];
}

- (void)tabDidChangeZoom:(ArdiaCoreTab *)tab {
  [self emitZoom];
}

- (void)tabDidChangeAudio:(ArdiaCoreTab *)tab {
  if (_muted && !tab.muted) tab.muted = YES;
  [self emitMedia];
}

- (void)tab:(ArdiaCoreTab *)tab didFindMatches:(int)count active:(int)active final:(BOOL)final {
  [self emit:@"find" payload:@{@"count" : @(count), @"active" : @(active), @"final" : @(final)}];
}

- (void)setMuted:(BOOL)muted {
  _muted = muted;
  _tab.muted = muted;
}

- (void)setZoomFactor:(double)factor {
  _tab.zoomFactor = factor;
}

- (void)zoomStep:(NSInteger)direction {
  [self zoomStep:direction scroll:nil];
}

- (void)zoomStep:(NSInteger)direction scroll:(NSString *)scroll {
  if (!_tab) return;
  const double before = _tab.zoomFactor;
  [_tab zoomStep:(int)direction];
  if (fabs(_tab.zoomFactor - before) > 1e-6) [self emitZoomByUser:YES scroll:scroll];
}

- (void)find:(NSString *)text forward:(BOOL)forward findNext:(BOOL)findNext {
  [_tab find:text forward:forward];
}

- (void)stopFinding:(BOOL)clearSelection {
  [_tab stopFinding];
}

- (void)print {
  [self runChromeCommand:35003];
}

- (void)runChromeCommand:(int)command {
  [_tab executeChromeCommand:command];
}

- (void)showDevTools {
  [_tab showDevTools];
}

- (void)showDevToolsPanel:(NSString *)panel {
  const int command = [panel isEqualToString:@"console"]   ? 40005
                      : [panel isEqualToString:@"inspect"] ? 40023
                      : [panel isEqualToString:@"toggle"]  ? 40237
                                                           : 0;
  if (command && _tab) [self runChromeCommand:command];
  else if ([panel isEqualToString:@"network"]) [_tab showDevToolsPanel:panel];
  else [_tab showDevTools];
}

- (void)runPageCommand:(NSString *)name {
  const int command = [name isEqualToString:@"savePage"]        ? 35004
                      : [name isEqualToString:@"systemPrint"]   ? 35007
                      : [name isEqualToString:@"caretBrowsing"] ? 40260
                                                                : 0;
  if (command) [self runChromeCommand:command];
}

- (BOOL)awaitsFirstDocument {
  return _tab.loading && _tab.committedInitial && !_tab.initialDocumentAccessed;
}

- (void)executeJavaScript:(NSString *)code {
  if (self.awaitsFirstDocument) return;
  [_tab executeJavaScript:code frame:nil];
}

- (void)thawHiddenPage {
  if (!_visible && !_frozen) _tab.frozen = NO;
}

- (void)evaluate:(NSString *)code completion:(void (^)(NSString *))completion {
  if (!_tab || self.awaitsFirstDocument) return completion(nil);
  [self thawHiddenPage];
  [_tab evaluate:code completion:completion];
}

- (void)capturePicture:(double)scale completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  NSWindow *window = self.window;
  if (!_tab || !window || self.hidden || self.awaitsFirstDocument) return completion(nil);
  const NSRect inRoot = RootRectFromWindow(window, [self convertRect:self.bounds toView:nil]);
  NSArray *frame = @[ @(NSMinX(inRoot)), @(NSMinY(inRoot)), @(NSWidth(inRoot)), @(NSHeight(inRoot)) ];
  __block BOOL answered = NO;
  void (^answer)(NSDictionary *) = ^(NSDictionary *result) {
    if (answered) return;
    answered = YES;
    completion(result);
  };
  NSDictionary *params = @{@"format" : @"jpeg", @"quality" : @(scale < 0.5 ? 55 : 75), @"optimizeForSpeed" : @YES};
  void (^done)(NSDictionary *, NSString *) = ^(NSDictionary *shot, NSString *error) {
    NSString *data = shot[@"data"];
    answer([data isKindOfClass:NSString.class] ? @{@"data" : data, @"frame" : frame} : nil);
  };
  [_tab devToolsCall:@"Page.captureScreenshot" params:params timeout:1.0 completion:done];
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{ answer(nil); });
}

- (void)navigationEntries:(void (^)(NSArray<NSDictionary<NSString *, id> *> *))completion {
  completion(_tab ? _tab.navigationEntries : @[]);
}

- (void)downloadFavicon:(NSString *)url name:(NSString *)name completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  [ArdiaFavicons fetch:url profile:_profile name:name completion:completion];
}

static ArdiaCoreImageCompletion ImageReply(void (^completion)(NSDictionary<NSString *, id> *)) {
  __block BOOL answered = NO;
  return ^(NSData *png, NSInteger width, NSInteger height) {
    if (answered) return;
    answered = YES;
    if (!png.length || width <= 0 || height <= 0) return completion(nil);
    completion(@{
      @"uri" : [@"data:image/png;base64," stringByAppendingString:[png base64EncodedStringWithOptions:0]],
      @"width" : @(width),
      @"height" : @(height),
    });
  };
}

- (void)downloadImage:(NSString *)url
            maxPixels:(NSInteger)maxPixels
         notification:(NSString *)notificationId
           completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  if (!_tab || !url.length || maxPixels < 1 || maxPixels > 512) return completion(nil);
  ArdiaCoreFrameDocument *document = nil;
  if (notificationId) {
    ArdiaNotificationIcon *icon = notificationId.length ? _reports.notificationIcons[notificationId] : nil;
    if (![icon.url isEqualToString:url]) return completion(nil);
    document = icon.document;
  } else {
    document = [_tab documentOfFrame:nil];
  }
  if (!document) return completion(nil);
  [_tab downloadImage:url document:document maxPixels:maxPixels completion:ImageReply(completion)];
}

- (void)fetchMediaArtwork:(NSString *)url maxPixels:(NSInteger)maxPixels completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  if (!_tab || !url.length || maxPixels < 1 || maxPixels > 512) return completion(nil);
  [_tab fetchMediaArtwork:url maxPixels:maxPixels completion:ImageReply(completion)];
}

- (void)mediaCommand:(NSString *)action seconds:(double)seconds {
  [self thawHiddenPage];
  if ([action isEqualToString:@"play"] || [action isEqualToString:@"toggle"]) [_tab grantUserActivationToFrame:_reports.nowPlaying.frame ?: @""];
  [self callFrame:_reports.nowPlaying.frame ?: @"" kind:@"media" json:JSONText(@{@"action" : action ?: @"", @"seconds" : @(seconds)})];
}

- (void)seekPictureInPictureBy:(double)seconds {
  [self thawHiddenPage];
  NSString *json = JSONText(@{@"action" : @"seekPictureInPictureBy", @"seconds" : @(seconds)});
  NSArray<NSString *> *frames = ScriptFramesOf(_tab).array;
  if (!frames.count) return [self callFrame:@"" kind:@"media" json:json];
  for (NSString *frameId in frames) [self callFrame:frameId kind:@"media" json:json];
}

@end
