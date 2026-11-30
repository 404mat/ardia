// Copyright 2026 Ardia. Apache-2.0.

#include <array>
#include <cstdint>
#include <memory>
#include <utility>

#include "base/functional/bind.h"
#include "base/memory/scoped_refptr.h"
#include "base/metrics/histogram_base.h"
#include "base/metrics/histogram_samples.h"
#include "base/metrics/statistics_recorder.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "content/public/browser/browser_thread.h"
#include "content/public/browser/histogram_fetcher.h"

namespace ardia {
namespace {

constexpr std::array<const char*, 4> kScrollHistograms = {
    "Graphics.Smoothness.PercentDroppedFrames3.CompositorThread.WheelScroll",
    "Graphics.Smoothness.PercentDroppedFrames3.MainThread.WheelScroll",
    "Graphics.Smoothness.PercentDroppedFrames3.CompositorThread.TouchScroll",
    "Graphics.Smoothness.PercentDroppedFrames3.MainThread.TouchScroll",
};

constexpr int kJankyFromPercent = 11;
constexpr int kMaxPercent = 100;

constexpr base::TimeDelta kFetchWait = base::Seconds(2);

struct Totals {
  int64_t sequences = 0;
  int64_t janky = 0;
};

Totals& LastRead() {
  static Totals last;
  return last;
}

Totals Recorded() {
  Totals now;
  for (const char* name : kScrollHistograms) {
    base::HistogramBase* histogram =
        base::StatisticsRecorder::FindHistogram(name);
    if (!histogram) {
      continue;
    }
    std::unique_ptr<base::HistogramSamples> samples =
        histogram->SnapshotSamples();
    if (!samples) {
      continue;
    }
    now.sequences += samples->TotalCount();
    for (int percent = kJankyFromPercent; percent <= kMaxPercent; ++percent) {
      now.janky += samples->GetCount(percent);
    }
  }
  return now;
}

base::DictValue TakeDelta() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  const Totals now = Recorded();
  Totals& last = LastRead();
  const int64_t sequences =
      now.sequences >= last.sequences ? now.sequences - last.sequences
                                      : now.sequences;
  const int64_t janky =
      now.janky >= last.janky ? now.janky - last.janky : now.janky;
  last = now;
  return base::DictValue()
      .Set("sequences", static_cast<double>(sequences))
      .Set("janky", static_cast<double>(janky));
}

}
}

AC_ARGS_CALL(ac_scroll_smoothness) {
  ardia::Reply out = call.TakeReply();
  content::FetchHistogramsAsynchronously(
      base::SingleThreadTaskRunner::GetCurrentDefault(),
      base::BindOnce(
          [](ardia::Reply out) { out.Send(ardia::TakeDelta()); },
          std::move(out)),
      ardia::kFetchWait);
}
