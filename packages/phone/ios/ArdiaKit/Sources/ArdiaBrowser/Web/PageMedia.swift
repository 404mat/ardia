import Foundation

public struct PageMediaReport: Equatable, Sendable {
  public enum State: String, Sendable {
    case playing
    case paused
    case none
  }

  public var token: String
  public var state: State
  public var hasVideo: Bool
  public var title: String
  public var artist: String
  public var artworkURL: String?
  public var duration: Double?
  public var position: Double
  public var rate: Double
  public var canPrevious: Bool
  public var canNext: Bool
  public var canPictureInPicture: Bool
  public var inPictureInPicture: Bool
  public var isFullscreen: Bool
  public var plays: Int
  public var keepsPlaying: Bool?

  public static let longestText = 200
  public static let longestArtworkURL = 2048
  public static let longestDuration: Double = 7 * 24 * 3600
  public static let fastestRate: Double = 16
  public static let mostPlays = 1_000_000

  public init(token: String, state: State, hasVideo: Bool = false, title: String = "", artist: String = "", artworkURL: String? = nil, duration: Double? = nil, position: Double = 0, rate: Double = 1, canPrevious: Bool = false, canNext: Bool = false, canPictureInPicture: Bool = false, inPictureInPicture: Bool = false, isFullscreen: Bool = false, plays: Int = 0, keepsPlaying: Bool? = nil) {
    self.token = token
    self.state = state
    self.hasVideo = hasVideo
    self.title = title
    self.artist = artist
    self.artworkURL = artworkURL
    self.duration = duration
    self.position = position
    self.rate = rate
    self.canPrevious = canPrevious
    self.canNext = canNext
    self.canPictureInPicture = canPictureInPicture
    self.inPictureInPicture = inPictureInPicture
    self.isFullscreen = isFullscreen
    self.plays = plays
    self.keepsPlaying = keepsPlaying
  }

  public static func parse(_ body: Any?) -> PageMediaReport? {
    guard let fields = body as? [String: Any], fields["type"] as? String == "media",
          let token = PageMediaMessage.token(fields["token"]),
          let state = (fields["state"] as? String).flatMap(State.init(rawValue:)) else { return nil }
    let duration = finite(fields["duration"]).flatMap { $0 > 0 && $0 <= longestDuration ? $0 : nil }
    let position = min(max(finite(fields["position"]) ?? 0, 0), duration ?? longestDuration)
    return PageMediaReport(
      token: token,
      state: state,
      hasVideo: flag(fields["hasVideo"]),
      title: cleanText(fields["title"]),
      artist: cleanText(fields["artist"]),
      artworkURL: artwork(fields["artwork"]),
      duration: duration,
      position: position,
      rate: min(max(finite(fields["rate"]) ?? 1, 0), fastestRate),
      canPrevious: flag(fields["canPrevious"]),
      canNext: flag(fields["canNext"]),
      canPictureInPicture: flag(fields["canPictureInPicture"]),
      inPictureInPicture: flag(fields["inPictureInPicture"]),
      isFullscreen: flag(fields["isFullscreen"]),
      plays: Int(min(max(finite(fields["plays"]) ?? 0, 0), Double(mostPlays))),
      keepsPlaying: setting(fields["keepsPlaying"])
    )
  }

  public static func cleanText(_ value: Any?) -> String {
    guard let text = value as? String else { return "" }
    var kept = String.UnicodeScalarView()
    var lastWasSpace = true
    for scalar in text.unicodeScalars.prefix(longestText * 4) {
      let category = scalar.properties.generalCategory
      let joins = scalar.value == 0x200D && !lastWasSpace
      let isSpace = !joins && (scalar.properties.isWhitespace || category == .control || category == .format || category == .lineSeparator || category == .paragraphSeparator || category == .surrogate || category == .privateUse || category == .unassigned)
      if isSpace {
        if !lastWasSpace { kept.append(" ") }
        lastWasSpace = true
      } else {
        kept.append(scalar)
        lastWasSpace = false
      }
    }
    let trimmed = String(kept).trimmingCharacters(in: .whitespaces)
    return trimmed.count > longestText ? String(trimmed.prefix(longestText)) : trimmed
  }

  static func artwork(_ value: Any?) -> String? {
    guard let text = value as? String, !text.isEmpty, text.utf8.count <= longestArtworkURL,
          !text.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.properties.generalCategory == .control || $0.properties.generalCategory == .format || $0.value > 0x7E }),
          let components = URLComponents(string: text), components.scheme?.lowercased() == "https",
          let host = components.host, !host.isEmpty, components.user == nil, components.password == nil,
          let url = components.url else { return nil }
    return url.absoluteString
  }

  static func finite(_ value: Any?) -> Double? {
    guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
    let double = number.doubleValue
    return double.isFinite ? double : nil
  }

  static func setting(_ value: Any?) -> Bool? {
    guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
    return number.boolValue
  }

  static func flag(_ value: Any?) -> Bool {
    guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return false }
    return number.boolValue
  }
}

public enum PageMediaLeaveOutcome: String, Sendable {
  case held
  case resumed
  case refused
}

public enum PageMediaMessage: Sendable, Equatable {
  case report(PageMediaReport)
  case left(token: String, outcome: PageMediaLeaveOutcome)
  case hello(token: String, keepsPlaying: Bool?)
  case gone(token: String)

  public static func parse(_ body: Any?) -> PageMediaMessage? {
    if let report = PageMediaReport.parse(body) { return .report(report) }
    if let fields = body as? [String: Any], let kind = fields["type"] as? String, kind == "hello" || kind == "gone", let token = token(fields["token"]) {
      return kind == "hello" ? .hello(token: token, keepsPlaying: PageMediaReport.setting(fields["keepsPlaying"])) : .gone(token: token)
    }
    guard let fields = body as? [String: Any], fields["type"] as? String == "left", let token = token(fields["token"]),
          let outcome = (fields["outcome"] as? String).flatMap(PageMediaLeaveOutcome.init(rawValue:)) else { return nil }
    return .left(token: token, outcome: outcome)
  }

  static func token(_ value: Any?) -> String? {
    guard let text = value as? String, (6...16).contains(text.utf8.count), text.utf8.allSatisfy({ (0x30...0x39).contains($0) || (0x61...0x7A).contains($0) }) else { return nil }
    return text
  }
}

public enum PageMediaCommand: String, CaseIterable, Sendable {
  case play
  case pause
  case skip
  case previous
  case next
  case pictureInPicture
  case leavePictureInPicture
  case leave
  case returned
  case keepPlaying
  case depart

  public static let skipChoices: [Int] = [10, 15, 30]
  public static let standardSkip = 15

  public static func skipSeconds(_ value: Double?) -> Int? {
    guard let value, let choice = skipChoices.first(where: { Double($0) == value.magnitude }) else { return nil }
    return value < 0 ? -choice : choice
  }

  public func script(token: String, seconds: Int?, stamp: Int = 0, until: Int = 0) -> String? {
    guard PageMediaMessage.token(token) != nil else { return nil }
    if self == .skip, seconds == nil { return nil }
    let argument = self == .skip || self == .keepPlaying || self == .depart ? String(seconds ?? 0) : "0"
    let extra = self == .depart ? ", \(max(stamp, 0)), \(max(until, 0))" : self == .returned ? ", \(max(stamp, 0))" : ""
    let call = "window.\(PageMediaScript.commandName)(\"\(token)\", \"\(rawValue)\", \(argument)\(extra))"
    if self == .depart { return "typeof window.\(PageMediaScript.commandName) === \"function\" ? (Number(\(call)) || 0) : 0" }
    return "typeof window.\(PageMediaScript.commandName) === \"function\" && \(call) === true"
  }
}

public struct PictureInPictureReturn: Sendable {
  public static let window: TimeInterval = 1.5

  private var ended: (pageID: String, at: TimeInterval)?
  private var activeSince: TimeInterval?
  private var inFront = true

  public init() {}

  public mutating func resignedActive() {
    inFront = false
    activeSince = nil
  }

  public mutating func becameActive(at now: TimeInterval) -> String? {
    inFront = true
    activeSince = now
    guard let ended, now - ended.at <= Self.window else { return nil }
    self.ended = nil
    return ended.pageID
  }

  public mutating func pictureInPictureEnded(_ pageID: String, at now: TimeInterval) -> String? {
    if inFront, let activeSince, now - activeSince <= Self.window {
      ended = nil
      return pageID
    }
    ended = (pageID, now)
    return nil
  }

  public mutating func playedOnAfterEnding(_ pageID: String, at now: TimeInterval) -> String? {
    guard inFront, let ended, ended.pageID == pageID, now - ended.at <= Self.window else { return nil }
    self.ended = nil
    return pageID
  }

  public mutating func forget(_ pageID: String) {
    if ended?.pageID == pageID { ended = nil }
  }
}

public struct PageMediaSettings: Equatable, Sendable {
  public var automaticPictureInPicture = true
  public var keepsPlaying = true
  public var skipSeconds = PageMediaCommand.standardSkip

  public init(automaticPictureInPicture: Bool = true, keepsPlaying: Bool = true, skipSeconds: Int = PageMediaCommand.standardSkip) {
    self.automaticPictureInPicture = automaticPictureInPicture
    self.keepsPlaying = keepsPlaying
    self.skipSeconds = PageMediaCommand.skipChoices.contains(skipSeconds) ? skipSeconds : PageMediaCommand.standardSkip
  }
}

public enum PageMediaScript {
  public static let handlerName = "ardiaMedia"
  public static let commandName = "__ardiaMediaCommand"
  static let keepsPlayingPlaceholder = "__ARDIA_MEDIA_KEEPS_PLAYING__"
  static let pausedHoldPlaceholder = "__ARDIA_MEDIA_PAUSED_HOLD_MS__"
  public static let pausedHold: TimeInterval = 600

  public static func source(keepsPlaying: Bool, pausedHold: TimeInterval = pausedHold) -> String {
    body
      .replacingOccurrences(of: keepsPlayingPlaceholder, with: keepsPlaying ? "true" : "false")
      .replacingOccurrences(of: pausedHoldPlaceholder, with: String(Int((max(0, pausedHold) * 1000).rounded())))
  }

  static let body = #"""
  (() => {
    const COMMAND = "__ardiaMediaCommand";
    if (Object.prototype.hasOwnProperty.call(window, COMMAND)) return;
    const handlers = window.webkit && window.webkit.messageHandlers;
    const channel = handlers && handlers.ardiaMedia;
    if (!channel) return;
    const postMessage = channel.postMessage.bind(channel);
    const stringify = JSON.stringify;
    const send = (body) => { try { postMessage(body); } catch (_) {} };
    const token = (Math.random().toString(36) + "0000000000").slice(2, 12);
    const Media = window.HTMLMediaElement;
    if (!Media) return;
    const own = (proto, name) => { try { return Object.getOwnPropertyDescriptor(proto, name); } catch (_) { return undefined; } };
    const docProto = Document.prototype;
    const visibility = own(docProto, "visibilityState");
    const hiddenDesc = own(docProto, "hidden");
    const webkitVisibility = own(docProto, "webkitVisibilityState");
    const webkitHidden = own(docProto, "webkitHidden");
    const reallyHidden = () => { try { return hiddenDesc ? hiddenDesc.get.call(document) === true : false; } catch (_) { return false; } };
    const elementPaused = own(Media.prototype, "paused");
    const elementEnded = own(Media.prototype, "ended");
    const elementMuted = own(Media.prototype, "muted");
    const elementVolume = own(Media.prototype, "volume");
    const elementTime = own(Media.prototype, "currentTime");
    const elementDuration = own(Media.prototype, "duration");
    const elementRate = own(Media.prototype, "playbackRate");
    const originalPlay = Media.prototype.play;
    const originalPause = Media.prototype.pause;
    const read = (descriptor, element, fallback) => { try { return descriptor ? descriptor.get.call(element) : fallback; } catch (_) { return fallback; } };
    const isPaused = (element) => read(elementPaused, element, true) !== false;
    const isEnded = (element) => read(elementEnded, element, false) === true;
    const isPlaying = (element) => !!element && !isPaused(element) && !isEnded(element);
    let keepsPlaying = __ARDIA_MEDIA_KEEPS_PLAYING__;
    const PAUSED_HOLD_MS = __ARDIA_MEDIA_PAUSED_HOLD_MS__;
    const ENDED_HOLD_MS = 1000;
    const RECENT_LIMIT = 8;
    let held = false;
    let holdVersion = 0;
    let holdWhy = "";
    let leaving = null;
    let departed = null;
    let plays = 0;
    let current = null;
    const recent = [];
    const playingNow = new Set();
    const wired = new WeakMap();
    const heard = new WeakSet();
    const fresh = new WeakSet();
    const recovering = new WeakSet();
    const actions = new Map();
    let lastSent = "";
    let scheduled = false;

    const hasAudio = (element) => {
      if (read(elementMuted, element, true) || Number(read(elementVolume, element, 0)) <= 0) return false;
      if (typeof element.webkitAudioDecodedByteCount === "number" && element.webkitAudioDecodedByteCount > 0) return true;
      if (element.audioTracks && element.audioTracks.length > 0) return true;
      return !(element instanceof HTMLVideoElement);
    };
    const sessionSaysPlaying = () => { try { return navigator.mediaSession && navigator.mediaSession.playbackState !== "none"; } catch (_) { return false; } };
    const longEnough = (element) => {
      const duration = Number(read(elementDuration, element, 0));
      if (duration === Infinity || duration > 5) return true;
      return !(duration > 0) && sessionSaysPlaying();
    };
    const attached = (element) => !(element instanceof HTMLVideoElement) || element.isConnected !== false;
    const controllable = (element) => !!element && attached(element) && heard.has(element) && longEnough(element);

    const pick = () => {
      let chosen = null;
      for (let at = recent.length - 1; at >= 0; at -= 1) {
        if (controllable(recent[at]) && isPlaying(recent[at])) { chosen = recent[at]; break; }
      }
      if (!chosen && current && controllable(current)) chosen = current;
      if (chosen && fresh.has(chosen)) { fresh.delete(chosen); plays += 1; }
      current = chosen;
      return chosen;
    };
    const forgetElement = (element) => {
      const at = recent.indexOf(element);
      if (at >= 0) recent.splice(at, 1);
      if (current === element) current = null;
    };

    const metadata = () => {
      try {
        const data = navigator.mediaSession && navigator.mediaSession.metadata;
        if (!data) return { title: "", artist: "", artwork: "" };
        const art = Array.prototype.slice.call(data.artwork || [], 0, 12).map((item) => {
          const size = String(item && item.sizes || "").split(/\s+/).map((one) => parseInt(one, 10) || 0).reduce((a, b) => Math.max(a, b), 0);
          let src = "";
          try { src = new URL(String(item && item.src || ""), document.baseURI).href; } catch (_) {}
          return { src, size };
        }).filter((item) => item.src.startsWith("https:"));
        art.sort((a, b) => Math.abs(a.size - 192) - Math.abs(b.size - 192));
        return { title: String(data.title || "").slice(0, 400), artist: String(data.artist || "").slice(0, 400), artwork: art.length ? art[0].src.slice(0, 2048) : "" };
      } catch (_) {
        return { title: "", artist: "", artwork: "" };
      }
    };

    const inPictureInPicture = (element) => {
      try {
        if (element.webkitPresentationMode === "picture-in-picture") return true;
        return document.pictureInPictureElement === element;
      } catch (_) { return false; }
    };
    const canPictureInPicture = (element) => {
      if (!(element instanceof HTMLVideoElement) || !(element.videoWidth > 0)) return false;
      try {
        if (typeof element.webkitSupportsPresentationMode === "function") return element.webkitSupportsPresentationMode("picture-in-picture");
        return document.pictureInPictureEnabled === true;
      } catch (_) { return false; }
    };

    const report = () => {
      scheduled = false;
      const element = pick();
      settleHold(element);
      const body = { type: "media", token, state: "none", plays, keepsPlaying };
      if (element) {
        const meta = metadata();
        const duration = Number(read(elementDuration, element, 0));
        body.state = isPlaying(element) ? "playing" : "paused";
        body.hasVideo = element instanceof HTMLVideoElement && element.videoWidth > 0;
        body.title = meta.title;
        body.artist = meta.artist;
        body.artwork = meta.artwork;
        body.duration = isFinite(duration) && duration > 0 ? duration : 0;
        body.position = Number(read(elementTime, element, 0)) || 0;
        body.rate = Number(read(elementRate, element, 1)) || 0;
        body.canPrevious = actions.has("previoustrack");
        body.canNext = actions.has("nexttrack");
        body.canPictureInPicture = canPictureInPicture(element);
        body.inPictureInPicture = inPictureInPicture(element);
        body.isFullscreen = element.webkitDisplayingFullscreen === true;
      }
      const rounded = body.position;
      body.position = Math.round(rounded || 0);
      const key = stringify(body);
      body.position = rounded || 0;
      if (key === lastSent) return;
      lastSent = key;
      send(body);
    };
    const schedule = () => {
      if (scheduled) return;
      scheduled = true;
      setTimeout(report, 0);
    };

    const unhold = () => {
      held = false;
      holdVersion += 1;
      holdWhy = "";
    };
    const release = () => {
      if (!held) return;
      unhold();
      leaving = null;
      if (reallyHidden()) document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    };
    function settleHold(element) {
      const why = !held || isPlaying(element) ? "" : element && !isEnded(element) ? "paused" : "ended";
      if (why === holdWhy) return;
      holdWhy = why;
      holdVersion += 1;
      if (!why) return;
      const version = holdVersion;
      setTimeout(() => {
        if (version !== holdVersion || isPlaying(pick())) return;
        release();
      }, why === "paused" ? PAUSED_HOLD_MS : ENDED_HOLD_MS);
    }

    const RESUME_RETRIES_MS = [60, 150, 400];
    const resume = (element, attempt) => {
      const trip = leaving;
      if (!element || !trip || trip.element !== element || trip.resumed || trip.resuming || !isPaused(element)) return;
      trip.resuming = true;
      recovering.add(element);
      const failed = () => {
        trip.resuming = false;
        recovering.delete(element);
        const wait = RESUME_RETRIES_MS[attempt];
        if (wait !== undefined && leaving === trip && Date.now() < trip.until) setTimeout(() => resume(element, attempt + 1), wait);
        else send({ type: "left", token, outcome: "refused" });
      };
      let answer;
      try { answer = originalPlay.call(element); } catch (_) { answer = null; }
      if (answer && typeof answer.then === "function") {
        answer.then(() => { trip.resuming = false; trip.resumed = true; send({ type: "left", token, outcome: "resumed" }); }, failed);
      } else if (answer === null) {
        failed();
      } else {
        trip.resuming = false;
        trip.resumed = true;
      }
    };

    function trimRecent() {
      while (recent.length > RECENT_LIMIT) {
        const idle = recent.findIndex((one) => !(isPlaying(one) && controllable(one)));
        if (idle < 0) break;
        recent.splice(idle, 1);
      }
    }
    const started = (element) => {
      const at = recent.indexOf(element);
      if (at >= 0) recent.splice(at, 1);
      recent.push(element);
      trimRecent();
      if (recovering.has(element)) { recovering.delete(element); return; }
      if (current !== element || lastSent.indexOf('"state":"paused"') >= 0) fresh.add(element);
    };
    const listenForSound = (element) => {
      [600, 1500, 3500].forEach((delay) => setTimeout(() => {
        if (heard.has(element) || !isPlaying(element) || !hasAudio(element)) return;
        heard.add(element);
        started(element);
        schedule();
      }, delay));
    };
    const listen = (element) => {
      const known = wired.get(element);
      if (known) return known;
      const changed = (event) => {
        const kind = event.type;
        if (isPlaying(element)) playingNow.add(element);
        else playingNow.delete(element);
        trimRecent();
        if (kind === "play" && departed) departed.elements.delete(element);
        if (kind === "playing" || kind === "play") {
          if (hasAudio(element)) heard.add(element);
          else if (kind === "playing") listenForSound(element);
          if (kind === "playing" && heard.has(element)) started(element);
        } else if (kind === "volumechange" && isPlaying(element) && hasAudio(element) && !heard.has(element)) {
          heard.add(element);
          started(element);
        } else if (kind === "pause" && leaving && leaving.element === element && !leaving.resumed && Date.now() < leaving.until) {
          queueMicrotask(() => resume(element, 0));
        } else if (kind === "emptied" && !element.currentSrc) {
          forgetElement(element);
        }
        schedule();
      };
      wired.set(element, changed);
      ["play", "playing", "pause", "ended", "emptied", "durationchange", "loadedmetadata", "volumechange", "ratechange", "seeked", "resize", "enterpictureinpicture", "leavepictureinpicture", "webkitpresentationmodechanged", "webkitbeginfullscreen", "webkitendfullscreen"].forEach((name) => element.addEventListener(name, changed, { passive: true }));
      return null;
    };
    ["play", "playing", "volumechange", "loadedmetadata"].forEach((name) => document.addEventListener(name, (event) => {
      const target = event.target;
      if (!(target instanceof Media) || wired.has(target)) return;
      listen(target);
      const changed = wired.get(target);
      if (changed) changed({ type: name });
    }, { capture: true, passive: true }));
    Media.prototype.play = function () {
      if (this instanceof Media) listen(this);
      return originalPlay.apply(this, arguments);
    };

    const session = window.MediaSession && window.MediaSession.prototype;
    if (session) {
      const setAction = session.setActionHandler;
      if (typeof setAction === "function") {
        session.setActionHandler = function (action, handler) {
          const answer = setAction.apply(this, arguments);
          if (this === navigator.mediaSession) {
            if (typeof handler === "function") actions.set(String(action), handler);
            else actions.delete(String(action));
            schedule();
          }
          return answer;
        };
      }
      ["metadata", "playbackState"].forEach((name) => {
        const descriptor = own(session, name);
        if (!descriptor || !descriptor.set || !descriptor.configurable) return;
        Object.defineProperty(session, name, {
          configurable: true,
          enumerable: descriptor.enumerable,
          get() { return descriptor.get.call(this); },
          set(value) { descriptor.set.call(this, value); schedule(); },
        });
      });
    }

    const shownAs = (descriptor, visible) => descriptor && descriptor.get && descriptor.configurable && {
      configurable: true,
      enumerable: descriptor.enumerable,
      get() { return held && this === document ? visible : descriptor.get.call(this); },
    };
    [["visibilityState", visibility, "visible"], ["hidden", hiddenDesc, false], ["webkitVisibilityState", webkitVisibility, "visible"], ["webkitHidden", webkitHidden, false]].forEach(([name, descriptor, visible]) => {
      const replacement = shownAs(descriptor, visible);
      if (replacement) Object.defineProperty(docProto, name, replacement);
    });
    const playingOrLeaving = () => {
      const element = pick();
      if (isPlaying(element)) return true;
      return !!(leaving && leaving.element === element && !leaving.resumed && Date.now() < leaving.until);
    };
    const onVisibility = (event) => {
      if (event.target !== document) return;
      if (reallyHidden()) {
        if (!held && keepsPlaying && playingOrLeaving()) {
          held = true;
          event.stopImmediatePropagation();
          send({ type: "left", token, outcome: "held" });
          if (leaving && isPaused(leaving.element)) resume(leaving.element, 0);
          settleHold(pick());
        } else if (held) {
          event.stopImmediatePropagation();
        }
      } else if (held) {
        unhold();
        event.stopImmediatePropagation();
      }
    };
    window.addEventListener("visibilitychange", onVisibility, true);
    window.addEventListener("pagehide", () => { unhold(); leaving = null; departed = null; lastSent = ""; send({ type: "media", token, state: "none", plays, keepsPlaying }); send({ type: "gone", token }); }, true);
    window.addEventListener("pageshow", (event) => { if (event.persisted) { send({ type: "hello", token, keepsPlaying }); schedule(); } }, true);
    window.addEventListener("webkitvisibilitychange", (event) => { if (held) event.stopImmediatePropagation(); }, true);

    const command = (from, name, seconds, stamp, until) => {
      if (from !== token) return false;
      const element = pick();
      switch (name) {
        case "leave": {
          const playing = isPlaying(element);
          leaving = playing && keepsPlaying ? { element, until: Date.now() + 4000, resumed: false } : null;
          lastSent = "";
          schedule();
          return playing;
        }
        case "returned": {
          const undo = Number(stamp);
          const undoing = departed && undo > 0 && departed.generation === undo ? departed.elements : null;
          departed = null;
          leaving = null;
          if (held && !reallyHidden()) unhold();
          if (undoing) undoing.forEach((one) => {
            if (!isPaused(one) || isEnded(one)) return;
            try {
              const answer = originalPlay.call(one);
              if (answer && typeof answer.catch === "function") answer.catch(() => {});
            } catch (_) {}
          });
          lastSent = "";
          schedule();
          return true;
        }
        case "keepPlaying":
          keepsPlaying = Number(seconds) === 1;
          if (!keepsPlaying) { leaving = null; release(); }
          return true;
        case "depart": {
          if (!(Number(until) >= Date.now())) return 0;
          const generation = Number.isSafeInteger(Number(stamp)) && Number(stamp) > 0 ? Number(stamp) : 0;
          if (!departed || departed.generation !== generation) departed = { generation, elements: new Set() };
          const flags = Number(seconds) || 0;
          const spared = flags & 1 ? element : null;
          const everyOne = new Set(playingNow);
          try { document.querySelectorAll("audio, video").forEach((one) => everyOne.add(one)); } catch (_) {}
          let paused = 0;
          everyOne.forEach((one) => {
            if (!isPlaying(one)) { playingNow.delete(one); return; }
            if (one === spared || inPictureInPicture(one) || (flags & 2 && one.webkitDisplayingFullscreen === true)) return;
            try { originalPause.call(one); paused += 1; departed.elements.add(one); } catch (_) {}
          });
          leaving = null;
          return paused;
        }
        case "previous":
        case "next": {
          const handler = actions.get(name === "previous" ? "previoustrack" : "nexttrack");
          if (!handler) return false;
          try { handler.call(navigator.mediaSession, { action: name === "previous" ? "previoustrack" : "nexttrack" }); } catch (_) {}
          return true;
        }
      }
      if (!element) { lastSent = ""; schedule(); return false; }
      switch (name) {
        case "play": {
          const refused = () => { lastSent = ""; schedule(); };
          let answer;
          try { answer = originalPlay.call(element); } catch (_) { refused(); return false; }
          if (answer && typeof answer.catch === "function") answer.catch(refused);
          return true;
        }
        case "pause":
          leaving = null;
          if (departed) departed.elements.delete(element);
          try { originalPause.call(element); } catch (_) {}
          return true;
        case "skip": {
          const step = Number(seconds);
          if (!isFinite(step) || Math.abs(step) > 30) return false;
          const duration = Number(read(elementDuration, element, 0));
          const now = Number(read(elementTime, element, 0)) || 0;
          const target = Math.max(0, isFinite(duration) && duration > 0 ? Math.min(duration - 0.25, now + step) : now + step);
          try { elementTime.set.call(element, target); } catch (_) {}
          schedule();
          return true;
        }
        case "pictureInPicture":
          try {
            if (typeof element.webkitSetPresentationMode === "function" && element.webkitSupportsPresentationMode("picture-in-picture")) element.webkitSetPresentationMode("picture-in-picture");
            else if (typeof element.requestPictureInPicture === "function") element.requestPictureInPicture().catch(() => schedule());
            else return false;
          } catch (_) { return false; }
          return true;
        case "leavePictureInPicture":
          try {
            if (element.webkitPresentationMode === "picture-in-picture") element.webkitSetPresentationMode("inline");
            else if (document.pictureInPictureElement && typeof document.exitPictureInPicture === "function") document.exitPictureInPicture().catch(() => {});
          } catch (_) {}
          return true;
      }
      return false;
    };
    Object.defineProperty(window, COMMAND, { value: command, configurable: false, enumerable: false, writable: false });
    send({ type: "hello", token, keepsPlaying });
  })();
  """#
}

public enum PageMediaDeparture {
  public struct Frame: Hashable, Sendable {
    public var pageID: String
    public var token: String

    public init(pageID: String, token: String) {
      self.pageID = pageID
      self.token = token
    }
  }

  public struct Order: Equatable, Sendable {
    public var frame: Frame
    public var sparesPicked: Bool
    public var sparesFullscreen: Bool

    public var argument: Int { (sparesPicked ? 1 : 0) | (sparesFullscreen ? 2 : 0) }
  }

  public static func orders(_ frames: [Frame], keepsPlaying: Bool, pictureInPictureSupported: Bool, floating: Frame?, floatAccepted: Bool) -> [Order] {
    guard !keepsPlaying else { return [] }
    var seen = Set<Frame>()
    return frames.filter { seen.insert($0).inserted }.map { frame in
      Order(frame: frame, sparesPicked: frame == floating && floatAccepted, sparesFullscreen: pictureInPictureSupported)
    }
  }

  public static let mostPausedPerFrame = 1000

  public static let pageExpiry: TimeInterval = 10

  public static func until(now: Date) -> Int {
    let milliseconds = (now.timeIntervalSince1970 + pageExpiry) * 1000
    return milliseconds.isFinite && milliseconds > 0 ? Int(min(milliseconds, 9_000_000_000_000)) : 0
  }

  public static func returns(reporting: [Frame], unconfirmed: Set<Frame>, departure: Int) -> [(frame: Frame, undo: Int)] {
    var seen = Set<Frame>()
    let undo = max(departure, 0)
    let all = reporting + unconfirmed.sorted { ($0.pageID, $0.token) < ($1.pageID, $1.token) }
    return all.filter { seen.insert($0).inserted }.map { ($0, unconfirmed.contains($0) ? undo : 0) }
  }

  public static func pausedCount(_ answer: Any?) -> Int {
    guard let number = answer as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return 0 }
    let value = number.doubleValue
    guard value.isFinite, value >= 1 else { return 0 }
    return Int(min(value.rounded(.down), Double(mostPausedPerFrame)))
  }

  public static func followUp(_ frames: [Frame], keepsPlaying: Bool, spared: Bool) -> [Order] {
    guard !keepsPlaying, spared else { return [] }
    var seen = Set<Frame>()
    return frames.filter { seen.insert($0).inserted }.map { Order(frame: $0, sparesPicked: false, sparesFullscreen: false) }
  }
}

@MainActor
public final class PageMediaDepartureRun {
  public struct Hooks {
    public var stillAway: @MainActor () -> Bool
    public var knows: @MainActor (PageMediaDeparture.Frame) -> Bool
    public var depart: @MainActor (PageMediaDeparture.Order) async -> Int
    public var counted: @MainActor (_ pageID: String, _ isPrivate: Bool) -> Void
    public var late: @MainActor (_ pageID: String, _ isPrivate: Bool) -> Void

    public init(stillAway: @escaping @MainActor () -> Bool, knows: @escaping @MainActor (PageMediaDeparture.Frame) -> Bool, depart: @escaping @MainActor (PageMediaDeparture.Order) async -> Int, counted: @escaping @MainActor (_ pageID: String, _ isPrivate: Bool) -> Void, late: @escaping @MainActor (_ pageID: String, _ isPrivate: Bool) -> Void = { _, _ in }) {
      self.stillAway = stillAway
      self.knows = knows
      self.depart = depart
      self.counted = counted
      self.late = late
    }
  }

  public static let answerLimit: Duration = .milliseconds(500)

  public typealias Timer = @MainActor (Duration) async -> Void

  public static let sleeping: Timer = { limit in try? await Task.sleep(for: limit) }

  private enum Answer: Sendable {
    case paused(Int)
    case unsent
    case late
  }

  private let hooks: Hooks
  private let privacy: [String: Bool]
  private let answerLimit: Duration
  private let timer: Timer
  private var countedPages = Set<String>()
  private var latePages = Set<String>()
  public private(set) var unconfirmed = Set<PageMediaDeparture.Frame>()

  public init(privacy: [String: Bool], answerLimit: Duration = PageMediaDepartureRun.answerLimit, timer: @escaping Timer = PageMediaDepartureRun.sleeping, hooks: Hooks) {
    self.privacy = privacy
    self.answerLimit = answerLimit
    self.timer = timer
    self.hooks = hooks
  }

  public var isCurrent: Bool { hooks.stillAway() }

  @discardableResult
  public func firstPass(_ frames: [PageMediaDeparture.Frame], floating: PageMediaDeparture.Frame?, pictureInPictureSupported: Bool, float: @escaping @MainActor (PageMediaDeparture.Frame) async -> Bool) async -> Int {
    guard let floating else {
      return await run(PageMediaDeparture.orders(frames, keepsPlaying: false, pictureInPictureSupported: pictureInPictureSupported, floating: nil, floatAccepted: false))
    }
    let others = start(PageMediaDeparture.orders(frames.filter { $0 != floating }, keepsPlaying: false, pictureInPictureSupported: pictureInPictureSupported, floating: nil, floatAccepted: false))
    let accepted = isCurrent ? await first(otherwise: false) { self.isCurrent ? await float(floating) : false } : false
    let own = frames.contains(floating) ? start(PageMediaDeparture.orders([floating], keepsPlaying: false, pictureInPictureSupported: pictureInPictureSupported, floating: floating, floatAccepted: accepted)) : []
    return await Self.sum(others + own)
  }

  @discardableResult
  public func run(_ orders: [PageMediaDeparture.Order]) async -> Int {
    await Self.sum(start(orders))
  }

  private func start(_ orders: [PageMediaDeparture.Order]) -> [Task<Int, Never>] {
    guard hooks.stillAway() else { return [] }
    return orders.filter { hooks.knows($0.frame) }.map { order in Task { @MainActor in await self.depart(order) } }
  }

  private func depart(_ order: PageMediaDeparture.Order) async -> Int {
    guard hooks.stillAway(), hooks.knows(order.frame) else { return 0 }
    let answer: Answer = await first(otherwise: .late) { await self.submit(order) }
    guard hooks.stillAway(), hooks.knows(order.frame) else { return 0 }
    let reply: Int
    switch answer {
    case .unsent:
      return 0
    case .late:
      if latePages.insert(order.frame.pageID).inserted { hooks.late(order.frame.pageID, privacy[order.frame.pageID] ?? true) }
      return 0
    case .paused(let count):
      reply = count
    }
    let paused = min(max(reply, 0), PageMediaDeparture.mostPausedPerFrame)
    guard paused > 0 else { return 0 }
    if countedPages.insert(order.frame.pageID).inserted {
      hooks.counted(order.frame.pageID, privacy[order.frame.pageID] ?? true)
    }
    return paused
  }

  private static func sum(_ pending: [Task<Int, Never>]) async -> Int {
    var total = 0
    for task in pending {
      let (sum, overflowed) = total.addingReportingOverflow(await task.value)
      total = overflowed ? .max : sum
    }
    return total
  }

  private func submit(_ order: PageMediaDeparture.Order) async -> Answer {
    guard hooks.stillAway(), hooks.knows(order.frame) else { return .unsent }
    unconfirmed.insert(order.frame)
    let paused = await hooks.depart(order)
    if hooks.stillAway() { unconfirmed.remove(order.frame) }
    return .paused(paused)
  }

  private func first<Reply: Sendable>(otherwise: Reply, _ work: @escaping @MainActor () async -> Reply) async -> Reply {
    let limit = answerLimit
    let timer = timer
    return await withCheckedContinuation { (continuation: CheckedContinuation<Reply, Never>) in
      let first = FirstAnswer(continuation)
      let deadline = Task { @MainActor in
        await timer(limit)
        if !Task.isCancelled { first.give(otherwise) }
      }
      Task { @MainActor in
        let answer = await work()
        deadline.cancel()
        first.give(answer)
      }
    }
  }
}

@MainActor
private final class FirstAnswer<Answer: Sendable> {
  private var waiting: CheckedContinuation<Answer, Never>?

  init(_ waiting: CheckedContinuation<Answer, Never>) {
    self.waiting = waiting
  }

  func give(_ answer: Answer) {
    waiting?.resume(returning: answer)
    waiting = nil
  }
}

public enum PageMediaRetention {
  public struct Candidate: Sendable, Equatable {
    public var id: String
    public var audible: Bool
    public var startedAt: TimeInterval
    public var pausedAt: TimeInterval?

    public init(id: String, audible: Bool, startedAt: TimeInterval, pausedAt: TimeInterval?) {
      self.id = id
      self.audible = audible
      self.startedAt = startedAt
      self.pausedAt = pausedAt
    }
  }

  public struct Kept: Sendable, Equatable {
    public var audible: [String]
    public var paused: [String]
    public var nextExpiry: TimeInterval?
  }

  public static let pausedSlots = 2
  public static let pausedFor: TimeInterval = 600

  public static func kept(_ candidates: [Candidate], now: TimeInterval) -> Kept {
    let audible = candidates.filter(\.audible).sorted { $0.startedAt > $1.startedAt }.map(\.id)
    let fresh = candidates.filter { !$0.audible && now - ($0.pausedAt ?? now) < pausedFor }.sorted { ($0.pausedAt ?? 0) > ($1.pausedAt ?? 0) }
    let paused = fresh.prefix(pausedSlots)
    let nextExpiry = paused.compactMap(\.pausedAt).map { $0 + pausedFor }.min()
    return Kept(audible: Array(audible), paused: paused.map(\.id), nextExpiry: nextExpiry)
  }
}
