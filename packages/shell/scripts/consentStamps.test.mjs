import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

const IOS = new URL("../ios/", import.meta.url);
const read = (name) => readFileSync(new URL(name, IOS), "utf8");
const COUNTED = ["centeredResize", "windowTitleRead", "windowDragLoop", "fileDropRefused"];

test("every app event JS telemetry counts is sent through a consent stamp", () => {
  for (const name of readdirSync(IOS).filter((n) => n.endsWith(".swift"))) {
    for (const line of read(name).split("\n")) {
      const event = COUNTED.find((e) => line.includes(`"type": "${e}"`) && line.includes("ShellEvents.send"));
      if (event) assert.match(line, /\.onto\(\["type": /, `${name}: ${event} is sent without a consent stamp: ${line.trim()}`);
    }
  }
});

test("an Option resize is stamped when its live resize starts, and the count sends that stamp", () => {
  const resize = read("CenteredResize.swift");
  assert.match(resize, /willStartLiveResizeNotification[^}]*CenteredResize\.stamp = ArdiaConsentStamp\.begin\(\)/s);
  assert.match(resize, /ShellEvents\.send\(\.app, \(stamp \?\? ArdiaConsentStamp\.begin\(\)\)\.onto\(\["type": "centeredResize"\]\)\)/);
});

test("a window drag is stamped as the press begins, before the loop runs, and every drag event carries that stamp", () => {
  const move = read("WindowMove.swift");
  const begin = move.indexOf("let stamp = ArdiaConsentStamp.begin()");
  assert.ok(begin > 0 && begin < move.indexOf("let start = screenPoint(event)"), "the drag is reported with the epoch from its press");
  for (const type of ["windowDragLoop", "windowDragNative", "windowDragTakeover"]) {
    assert.ok(move.includes(`ShellEvents.send(.app, stamp.onto(["type": "${type}"]))`), `${type} is sent with the press's stamp`);
  }
  assert.ok(!/ArdiaConsentStamp\.begin\(\)\.onto\(\["type": "windowDrag/.test(move), "no drag event takes a fresh stamp mid-drag");
});

const block = (source, head) => {
  const from = source.indexOf(head);
  assert.ok(from >= 0, `${head} exists`);
  const open = source.indexOf("{", from + head.length - 1);
  let depth = 0;
  for (let i = open; i < source.length; i++) {
    if (source[i] === "{") depth++;
    else if (source[i] === "}" && --depth === 0) return source.slice(open + 1, i);
  }
  assert.fail(`${head} is never closed`);
};

test("a file drag the window-wide drop area refuses is reported with the page state under the pointer only, and only when the drag holds files", () => {
  const drop = read("FileDropView.swift");
  const entered = block(drop, "override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {");
  const refusedBranch = block(entered, "guard count > 0 else {");
  const gate = block(refusedBranch, 'if accepts == "extensionPackages", FileDropRefusal.holdsFiles(sender.draggingPasteboard) {');
  assert.match(gate, /refusal = tracker/, "the drag is tracked from where it is refused");
  assert.match(gate, /tracker\.next\(at: sender\.draggingLocation, in: window\)/);
  assert.equal((gate.match(/reportRefusal\(/g) ?? []).length, 1, "the area reports once where it first refuses the drag");
  assert.equal((refusedBranch.match(/reportRefusal\(/g) ?? []).length, 1, "nothing outside the file-holding gate reports");
  assert.ok(refusedBranch.trimEnd().endsWith("return []"), "the refusal still returns no operation");
  assert.ok(!/\breturn\b(?! \[\])/.test(refusedBranch), "the read adds no early return and changes no answer");
  assert.ok(!entered.slice(entered.indexOf("guard count > 0 else {") + refusedBranch.length).includes("reportRefusal("), "an accepted drag reports nothing");
  const reports = drop.split("\n").filter((line) => line.includes("fileDropRefused"));
  assert.equal(reports.length, 1);
  assert.match(reports[0], /ShellEvents\.send\(\.app, ArdiaConsentStamp\.begin\(\)\.onto\(\["type": "fileDropRefused", "phase": "refused", "page": page\]\)\)$/, "the body is the page state and nothing about the files");
  assert.match(block(drop, "private func reportRefusal(_ page: String) {"), /fileDropRefused/, "the one report is where the page word is sent");
});

test("a refused drag is reported again when the pointer moves onto another page, and only while the drag is still refused", () => {
  const drop = read("FileDropView.swift");
  const updated = block(drop, "override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {");
  const refusedBranch = block(updated, "guard count > 0, enabled else {");
  assert.match(refusedBranch, /if let page = refusal\?\.next\(at: sender\.draggingLocation, in: window\) \{ reportRefusal\(page\) \}/);
  assert.ok(refusedBranch.trimEnd().endsWith("return []"), "the refused update still returns no operation");
  assert.equal((updated.match(/reportRefusal\(/g) ?? []).length, 1, "an accepted update reports nothing");
  for (const head of ["override func draggingExited(_ sender: NSDraggingInfo?) {", "override func draggingEnded(_ sender: NSDraggingInfo) {"]) {
    assert.ok(block(drop, head).trimStart().startsWith("refusal = nil"), `${head} ends the tracking before anything else`);
  }
  assert.ok(block(drop, "override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {").includes("refusal = nil\n    guard count > 0 else {"), "each drag starts untracked");
  assert.ok(!/\.page\(at:/.test(drop), "no sample of the page is taken outside the tracker");
});

test("a refused drag is counted once for its first sample and again only for a different page under the pointer", () => {
  const refusal = read("FileDropRefusal.swift");
  const next = block(refusal, "func next(at point: NSPoint, in window: NSWindow?) -> String? {");
  assert.match(next, /guard sampled else \{\s*sampled = true\s*last = under\s*return under\?\.dropRefusalPage \?\? FileDropRefusal\.noPage\s*\}/, "the first sample is always reported, as no_page when no page is there");
  assert.match(next, /guard let under, under !== last else \{ return nil \}\s*last = under\s*return under\.dropRefusalPage/, "later samples report only a page other than the last one, never a return to no page");
  assert.match(refusal, /private weak var last: ArdiaWebView\?/, "the tracker holds no page alive");
});

test("the page under a refused file drag is classified as one of five words, from state it only reads", () => {
  const refusal = read("FileDropRefusal.swift");
  assert.match(refusal, /static let noPage = "no_page"/);
  assert.match(refusal, /\.fileURL/);
  assert.match(refusal, /NSFilePromiseReceiver\.readableDraggedTypes/);
  assert.match(refusal, /NSImage\.imageTypes/);
  assert.match(refusal, /!page\.isHiddenOrHasHiddenAncestor, page\.convert\(page\.bounds, to: nil\)\.contains\(point\)/, "a page counts when it is not hidden and its frame in window coordinates holds the pointer");
  assert.match(refusal, /under\?\.dropRefusalPage \?\? FileDropRefusal\.noPage/);
  for (const forbidden of ["registerForDraggedTypes", "unregisterDraggedTypes", "AcceptDrops", "acceptDropsIfShown", "ShellEvents"]) {
    assert.ok(!refusal.includes(forbidden), `the classifier only reads: ${forbidden}`);
  }
});

test("a refused paste carries a consent stamp: the gate's epoch for input held in a hand-off, taken before any hop to the main thread", () => {
  const refusal = read("PasteRefusal.swift");
  assert.match(refusal, /static func report\(_ reason: Refusal, _ details: \[String: Any\] = \[:\], stamp: ArdiaConsentStamp = ArdiaConsentStamp\.begin\(\)\)/);
  assert.match(refusal, /DispatchQueue\.main\.async \{ report\(reason, details, stamp: stamp\) \}/);
  assert.match(refusal, /ShellEvents\.send\(\.app, stamp\.onto\(body\)\)/);
  const handoff = read("FocusHandoff.swift");
  assert.match(handoff, /return refuse\(\.focusLost, held\[index\.\.\.\]\.map\(\\\.input\), since: epoch\)/);
  assert.match(handoff, /refuse\(reason, gone\.map\(\\\.input\), since: gate\.epoch\)/);
  assert.match(handoff, /PasteRefusal\.report\(reason, \["dropped": inputs\.count\], stamp: epoch\.map\(ArdiaConsentStamp\.init\(epoch:\)\) \?\? ArdiaConsentStamp\.begin\(\)\)/);
});

test("a refused edit key and a late acknowledgement report the consent epoch the key arrived in, never the one current at the refusal", () => {
  const handoff = read("FocusHandoff.swift");
  assert.match(handoff, /private let editKeyConsent = NSMapTable<NSEvent, NSString>\(keyOptions: \.weakMemory, valueOptions: \.strongMemory\)/);
  const tagged = handoff.indexOf("self.editKeys.setObject(");
  const stamped = handoff.indexOf("self.editKeyConsent.setObject(ArdiaConsentStamp.begin().epoch as NSString, forKey: event)");
  assert.ok(tagged > 0 && stamped > tagged && stamped - tagged < 300, "the epoch is recorded where the key is tagged on arrival");
  assert.match(handoff, /refuse\(\.lateAcknowledgement, \[\.action\(action\)\], since: consentAtArrival\(of: event\)\)/);
  assert.match(handoff, /refuse\(\.staleEpoch, \[\.key\(event, up: nil\)\], since: consentAtArrival\(of: event\)\)/);
  assert.match(handoff, /private func consentAtArrival\(of event: NSEvent\) -> String \{\s*editKeyConsent\.object\(forKey: event\) as String\? \?\? ""\s*\}/);
});

test("every command is stamped where it is dispatched, from a key, a menu click or a mouse button, so its telemetry has the press's consent", () => {
  const target = read("MenuTarget.swift");
  assert.match(target, /ShellEvents\.send\(\.command, ArdiaConsentStamp\.begin\(\)\.onto\(/);
  assert.equal((target.match(/ShellEvents\.send\(\.command,/g) ?? []).length, 1, "no command leaves unstamped");
});
