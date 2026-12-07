#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#define CHECK(cond)                                                          \
  do {                                                                       \
    if (!(cond)) {                                                           \
      std::fprintf(stderr, "CHECK failed at %s:%d: %s\n", __FILE__, __LINE__, \
                   #cond);                                                   \
      std::abort();                                                          \
    }                                                                        \
  } while (0)

#include "base/functional/bind.h"
#include "base/task/sequenced_task_runner.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_screenshot.h"
#include "chrome/browser/ardia/ac_cli_screenshot_som.h"
#include "chrome/browser/ardia/ac_cli_visible_tabs.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/codec/png_codec.h"

namespace ardia {

EngineCliCounts& CliCounts() {
  static EngineCliCounts c;
  return c;
}
base::DictValue EngineCliTotals() { return base::DictValue(); }
int RegisterCliOp(std::string_view, base::OnceClosure) { return 1; }
void FinishCliOp(int) {}
int CancelCliOps(std::string_view) { return 0; }
int CancelAllCliOps() { return 0; }
std::optional<std::string> CliTabRefusal(content::WebContents*) { return std::nullopt; }
bool CliFrameRefused(content::RenderFrameHost*) { return false; }
bool CliAnyFrameRefused(content::WebContents*) { return false; }
bool CliShowsLocalFile(content::WebContents*) { return false; }
bool CliRefusedUrl(const GURL&) { return false; }
bool CliPluginRefusedUrl(const GURL&) { return false; }
bool CliShowsPluginRefusedUrl(content::WebContents*) { return false; }
bool CliRemoteDebuggingAllowed() { return true; }
bool ValidCliOwner(std::string_view) { return true; }
CliPolicyWatch::CliPolicyWatch(content::WebContents*, base::RepeatingClosure changed)
    : changed_(std::move(changed)) {}
CliPolicyWatch::~CliPolicyWatch() = default;
void CliPolicyWatch::Changed() {}
void CliPolicyWatch::MatcherInstalled() {}
void CliPolicyWatch::Settled() {}
base::ScopedClosureRunner KeepTabVisible(content::WebContents*) {
  return base::ScopedClosureRunner();
}

}

namespace {

void FillBitmap(SkBitmap& bm, int w, int h, uint32_t color) {
  bm.allocN32Pixels(w, h);
  for (uint32_t& px : bm.pixels) px = color;
}

void TestArgsAndValidation() {
  CHECK(ardia::ValidScreenshotRef("e1"));
  CHECK(ardia::ValidScreenshotRef("@e42"));
  CHECK(!ardia::ValidScreenshotRef(""));
  CHECK(!ardia::ValidScreenshotRef("e0"));
  CHECK(!ardia::ValidScreenshotRef("bad"));
  CHECK(ardia::ValidScreenshotHash("0123456789abcdef0123456789abcdef"));
  CHECK(!ardia::ValidScreenshotHash("zzzz"));
  CHECK(!ardia::ValidScreenshotHash(""));

  std::string err;
  auto ok_args = ardia::ScreenshotOptionsFromArgs(
      base::DictValue()
          .Set("ref", "@e3")
          .Set("marks", true)
          .Set("ifHashMatches", "0123456789abcdef0123456789abcdef"),
      &err);
  CHECK(ok_args.has_value());
  CHECK(ok_args->ref == "e3");
  CHECK(ok_args->marks);
  CHECK(ok_args->if_hash_matches == "0123456789abcdef0123456789abcdef");

  err.clear();
  auto conflict = ardia::ScreenshotOptionsFromArgs(
      base::DictValue()
          .Set("ref", "e1")
          .Set("clip", base::DictValue()
                           .Set("x", 0)
                           .Set("y", 0)
                           .Set("width", 100)
                           .Set("height", 100)),
      &err);
  CHECK(!conflict.has_value());
  CHECK(!err.empty());

  auto bad_hash = ardia::ScreenshotOptionsFromCdp(
      base::DictValue().Set("ifHashMatches", "not-hex!"));
  CHECK(!bad_hash.has_value());
}

void TestHashDeterminismAndStrideIndependence() {
  SkBitmap a;
  FillBitmap(a, 16, 12, 0xFF112233u);
  const std::string h1 = ardia::ComputeBitmapHash(a);
  CHECK(h1.size() == 32);
  CHECK(ardia::ValidScreenshotHash(h1));
  CHECK(ardia::ComputeBitmapHash(a) == h1);

  SkBitmap padded;
  padded.w = 16;
  padded.h = 12;
  padded.stride_bytes = 24 * 4;
  padded.pixels.assign(24 * 12, 0xDEADBEEFu);
  for (int y = 0; y < 12; ++y) {
    for (int x = 0; x < 16; ++x) {
      padded.pixels[static_cast<size_t>(y) * 24 + x] = 0xFF112233u;
    }
  }
  CHECK(ardia::ComputeBitmapHash(padded) == h1);

  a.pixels[5] = 0xFF445566u;
  CHECK(ardia::ComputeBitmapHash(a) != h1);
}

void TestSomOverlayCropAndIfHashMatches() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F1";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  wc.view.dsf = 2.0;

  ardia::RefStore::CreateForWebContents(&wc);
  ardia::PageDeltaCache::CreateForWebContents(&wc);
  auto* refs = ardia::RefStore::FromWebContents(&wc);

  ardia::PageModel model;
  model.viewport = gfx::SizeF(800.0f, 600.0f);
  ardia::AxFrame f0;
  f0.token = "F1";
  f0.parent = -1;
  f0.reachable = true;
  model.frames.push_back(f0);
  ardia::AxItem btn;
  btn.dom = 101;
  btn.frame = 0;
  btn.role = "button";
  btn.name = "Submit";
  btn.box = gfx::RectF(100.0f, 50.0f, 160.0f, 40.0f);
  btn.visible = btn.box;
  btn.interactive = true;
  model.items.push_back(btn);
  model.by_dom[{0, 101}] = 0;

  const std::string ref = refs->RefFor(model, 0);
  CHECK(ref == "e1");
  ardia::PageSnapshotRecord rec;
  rec.url = "https://som.example/";
  rec.title = "SoM";
  rec.frame_id = "F1";
  rec.main_nav_seq = 1;
  rec.viewport = gfx::SizeF(800.0f, 600.0f);
  ardia::PageSnapshotItem snap_item;
  snap_item.ref = "e1";
  snap_item.role = "button";
  snap_item.name = "Submit";
  snap_item.box = btn.box;
  snap_item.visible = gfx::RectF(100.0f, 50.0f, 80.0f, 40.0f);
  snap_item.interactive = true;
  snap_item.frame = 0;
  snap_item.frame_token = "F1";
  rec.items.push_back(std::move(snap_item));
  ardia::PageDeltaCache::FromWebContents(&wc)->Record(rec);

  ardia::ScreenshotOptions crop_opts;
  crop_opts.ref = "e1";
  std::string err;
  auto src_rect = ardia::ResolveScreenshotSourceRect(
      &wc, crop_opts, gfx::Size(800, 600), 1.0, &err);
  CHECK(src_rect.has_value());
  CHECK(src_rect->x() == 100 && src_rect->y() == 50);
  CHECK(src_rect->width() == 160 && src_rect->height() == 40);

  err.clear();
  auto stale_rect = ardia::ResolveScreenshotSourceRect(
      &wc, crop_opts, gfx::Size(640, 480), 1.0, &err);
  CHECK(!stale_rect.has_value());
  CHECK(!err.empty());

  bool marks_stale = false;
  auto marks = ardia::CollectTabSomMarks(&wc, gfx::Rect(0, 0, 800, 600),
                                         gfx::Size(800, 600), 1.0,
                                         gfx::Size(1600, 1200), &marks_stale);
  CHECK(!marks_stale);
  CHECK(marks.size() == 1);
  CHECK(marks[0].ref == "e1");
  CHECK(marks[0].box.x() == 200.0f && marks[0].box.y() == 100.0f);
  CHECK(marks[0].box.width() == 160.0f && marks[0].box.height() == 80.0f);

  bool resized_stale = false;
  auto empty_stale = ardia::CollectTabSomMarks(&wc, gfx::Rect(0, 0, 640, 480),
                                               gfx::Size(640, 480), 1.0,
                                               gfx::Size(1280, 960), &resized_stale);
  CHECK(resized_stale);
  CHECK(empty_stale.empty());

  CHECK(ardia::CopyErrorText(content::CopyFromSurfaceError::kTimeout) == "timeout");
  CHECK(ardia::CopyErrorText(content::CopyFromSurfaceError::kFrameGone) == "frame-gone");

  SkBitmap base_bm;
  FillBitmap(base_bm, 400, 300, 0xFFFFFFFFu);
  const std::string clean_hash = ardia::ComputeBitmapHash(base_bm);
  std::vector<ardia::SomMark> local_marks = {
      {.ref = "e123456789", .label = "123456789", .box = gfx::RectF(20.0f, 20.0f, 100.0f, 40.0f)}};
  auto marked_res = ardia::ApplySomOverlay(base_bm, local_marks);
  CHECK(marked_res.has_value());
  SkBitmap marked = std::move(*marked_res);
  CHECK(ardia::ComputeBitmapHash(base_bm) == clean_hash);
  CHECK(ardia::ComputeBitmapHash(marked) != clean_hash);
  CHECK(marked.getColor(20, 20) != 0xFFFFFFFFu);

  auto first_pass = ardia::ProcessScreenshotBitmap(
      base_bm, ardia::ScreenshotFormat::kPng, 90, 1024 * 1024, true, local_marks,
      "");
  CHECK(first_pass.has_value());
  CHECK(!first_pass->unchanged);
  CHECK(!first_pass->data.empty());
  const std::string marked_hash = first_pass->bitmap_hash;
  CHECK(ardia::ValidScreenshotHash(marked_hash));

  const int encodes_before = gfx::PNGCodec::encode_calls;
  auto hit = ardia::ProcessScreenshotBitmap(
      base_bm, ardia::ScreenshotFormat::kPng, 90, 1024 * 1024, true, local_marks,
      marked_hash);
  CHECK(hit.has_value());
  CHECK(hit->unchanged);
  CHECK(hit->data.empty());
  CHECK(hit->bitmap_hash == marked_hash);
  CHECK(gfx::PNGCodec::encode_calls == encodes_before);

  ardia::ScreenshotOptions reply_opts;
  reply_opts.marks = true;
  base::DictValue reply = ardia::BuildScreenshotReply(
      *hit, reply_opts, local_marks, 400, 300,
      false, true);
  CHECK(reply.FindBool("unchanged").value_or(false));
  CHECK(*reply.FindString("bitmapHash") == marked_hash);
  CHECK(*reply.FindString("hash") == marked_hash);
  CHECK(reply.FindInt("width").value_or(0) == 400);
  CHECK(reply.FindInt("height").value_or(0) == 300);
  const auto* boxes = reply.FindList("boxes");
  CHECK(boxes && boxes->size() == 1);
  CHECK(*(*boxes)[0].GetDict().FindString("ref") == "e123456789");
}

}

int main() {
  TestArgsAndValidation();
  TestHashDeterminismAndStrideIndependence();
  TestSomOverlayCropAndIfHashMatches();
  std::puts("track b screenshot som scenarios passed");
  return 0;
}
