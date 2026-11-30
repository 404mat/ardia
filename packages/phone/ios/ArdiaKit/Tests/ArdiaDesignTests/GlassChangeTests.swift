import ArdiaDesign
import CoreGraphics
import Testing

struct GlassChangeTests {
  @Test func `a still page's picture is asked for less often while it keeps coming back the same`() {
    #expect(GlassFlowRules.documentRefresh(unchanged: 0) == 2)
    #expect(GlassFlowRules.documentRefresh(unchanged: 1) == 8)
    #expect(GlassFlowRules.documentRefresh(unchanged: 2) == 16, "capped, so a change that nothing announces still shows within 16 s")
    #expect(GlassFlowRules.documentRefresh(unchanged: 40) == 16)
    #expect(GlassFlowRules.documentRefresh(unchanged: -1) == 2)
    let needed = CGRect(x: 0, y: 736, width: 402, height: 96)
    let placed = CGRect(x: 0, y: -1200, width: 402, height: 4000)
    let document = CGRect(x: 0, y: -5000, width: 402, height: 20000)
    #expect(!GlassFlowRules.documentWanted(hasImage: true, still: true, age: 3, needed: needed, placed: placed, document: document, velocity: 0, refresh: GlassFlowRules.documentRefresh(unchanged: 1)))
    #expect(GlassFlowRules.documentWanted(hasImage: true, still: true, age: 3, needed: needed, placed: placed, document: document, velocity: 0, refresh: GlassFlowRules.documentRefresh(unchanged: 0)))
    #expect(GlassFlowRules.documentWanted(hasImage: true, still: true, age: 1, needed: needed, placed: placed.offsetBy(dx: 0, dy: 3000), document: document, velocity: 0, refresh: 16), "a picture that no longer covers the glass is asked for at once")
  }

  @Test func `the glass dozes after half a second of frames with nothing to draw and wakes on the first change`() {
    var doze = GlassDoze()
    for _ in 0..<(GlassDoze.quietFrames) { #expect(!doze.frame(signature: 7, busy: false)) }
    #expect(doze.frame(signature: 7, busy: false), "the first frame is a reference, then thirty the same")
    #expect(!doze.frame(signature: 8, busy: false), "something moved")
    for _ in 0..<(GlassDoze.quietFrames - 1) { _ = doze.frame(signature: 8, busy: false) }
    #expect(doze.frame(signature: 8, busy: false))
    #expect(!doze.frame(signature: 8, busy: true), "work in flight keeps it awake")
    doze.wake()
    #expect(!doze.frame(signature: 8, busy: false), "after a wake it counts again from nothing")
    #expect(doze.quiet == 0)
  }

  @Test func `a zoom change throws away the page picture and the capture made from it`() {
    var watch = GlassZoomWatch()
    let seen = [1, 1, 2.5, 2.5, 2.4].map { watch.observe($0) }
    #expect(seen == [false, false, true, false, true], "the first look is not a change; every step of a pinch is")
  }

  @Test func `a same-document route is a new page for the glass, so the old route's picture is never used`() {
    var gate = GlassSnapshotGate()
    gate.observe(GlassPageKey(page: 1, committed: 3, route: 0))
    let asked = gate.begin(now: 0)
    let routed = gate.observe(GlassPageKey(page: 1, committed: 3, route: 1))
    #expect(routed, "pushState or a hash route, with no commit")
    #expect(!gate.accepts(token: asked, key: GlassPageKey(page: 1, committed: 3, route: 0)), "a picture asked for on the old route is refused")
    let again = gate.observe(GlassPageKey(page: 1, committed: 3, route: 1))
    #expect(!again)
  }

  @Test func `a masked view is never an opaque floor, however solid its fill`() {
    #expect(GlassStacking.coversOpaquely(isPage: false, alpha: 1, fillAlpha: 1, masked: false))
    #expect(!GlassStacking.coversOpaquely(isPage: false, alpha: 1, fillAlpha: 1, masked: true), "a mask can show only part of it")
    #expect(!GlassStacking.coversOpaquely(isPage: true, alpha: 1, fillAlpha: 1, masked: false))
    #expect(!GlassStacking.coversOpaquely(isPage: false, alpha: 0.9, fillAlpha: 1, masked: false))
  }

  @Test func `a container that doesn't clip reaches as far as its children`() {
    let container = CGRect(x: 0, y: 0, width: 400, height: 100)
    let page = CGRect(x: 0, y: 100, width: 400, height: 200)
    #expect(GlassStacking.reach(bounds: container, clips: false, children: [page]) == CGRect(x: 0, y: 0, width: 400, height: 300))
    #expect(GlassStacking.reach(bounds: container, clips: true, children: [page]) == container, "a clipping container ends at its bounds")
    #expect(GlassStacking.reach(bounds: .zero, clips: false, children: [page]) == page, "a zero-size container still holds its children")
    #expect(GlassStacking.reach(bounds: .zero, clips: false, children: []).isNull)
  }

  @Test func `a page-following capture is dropped once when shifting stops, and the copy that replaces it can land`() {
    var follow = GlassPageFollow()
    follow.installed(following: true)
    let firstStill = follow.dropsCapture(shiftable: false)
    #expect(firstStill, "the page's frame no longer allows shifting: its capture goes")
    let whileCopying = (0..<10).map { _ in follow.dropsCapture(shiftable: false) }
    #expect(!whileCopying.contains(true), "the copy started for the still strip is never cancelled while it renders")
    follow.installed(following: false)
    let afterLanding = follow.dropsCapture(shiftable: false)
    #expect(!afterLanding, "a copy that doesn't follow the page stays")
    follow.installed(following: true)
    let shifting = follow.dropsCapture(shiftable: true)
    #expect(!shifting, "a page-following capture stays while shifting is allowed")
    follow.dropped()
    let afterDrop = follow.dropsCapture(shiftable: false)
    #expect(!afterDrop, "a capture already dropped for a new document isn't dropped again")
  }
}
