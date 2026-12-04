import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import method

ROOT = Path(__file__).resolve().parents[1]


class PictureInPictureRequestLifetimeTests(unittest.TestCase):
    def test_navigation_cancellation_and_old_timer_cannot_ack_a_new_request(self):
        source = (ROOT / 'src/ardia/linux/ac_linux_page_media.cc').read_text()
        methods = '\n'.join(method(source, 'void LinuxPageMedia::' + name).replace('LinuxPageMedia::', '')
                            for name in ['CancelPendingPictureInPicture(', 'FinishPictureInPicture(',
                                         'EnterPictureInPictureFromBrowserUi('])
        fixture = r'''
#include <cassert>
#include <cstdint>
#include <functional>
#include <utility>
namespace base {
struct Value {
  bool boolean = false;
  Value(bool value) : boolean(value) {}
  Value(const char*) {}
};
struct ListValue {};
}
namespace content {
struct Page { bool primary = true; bool IsPrimary() const { return primary; } };
struct WebContents;
struct RenderFrameHost {
  Page page;
  WebContents* owner;
  bool activation = false;
  Page& GetPage() { return page; }
  bool ConsumeTransientUserActivation() { return std::exchange(activation, false); }
};
struct WeakDocumentPtr {
  RenderFrameHost* frame = nullptr;
  bool* valid = nullptr;
  RenderFrameHost* AsRenderFrameHostIfValid() const { return valid && *valid ? frame : nullptr; }
};
struct WebContents {
  RenderFrameHost* frame;
  RenderFrameHost* GetFocusedFrame() { return frame; }
  RenderFrameHost* GetPrimaryMainFrame() { return frame; }
  static WebContents* FromRenderFrameHost(RenderFrameHost* frame) { return frame->owner; }
};
}
enum class LinuxPictureInPictureRoute { kMediaSession };
struct Done {
  std::function<void(bool, base::Value)> callback;
  explicit operator bool() const { return bool(callback); }
  void Run(bool okay, base::Value value) { auto fn = std::exchange(callback, {}); fn(okay, value); }
};
struct Timer { int stops = 0; void Stop() { ++stops; } };
struct LinuxPageMedia {
  Timer picture_in_picture_timer_;
  uint64_t picture_in_picture_attempt_ = 0;
  content::WeakDocumentPtr pending_picture_in_picture_document_;
  Done pending_picture_in_picture_;
  content::WebContents* contents;
  struct Session { bool active = false; bool has_video = false; } session_;
  bool pip = false;
  bool asked_session = false;
  bool asked_with_activation = false;
  content::WebContents* web_contents() { return contents; }
  bool InPictureInPicture() { return pip; }
  void BeginPictureInPicture(LinuxPictureInPictureRoute, Done done) { asked_session = true; done.Run(true, false); }
  void RequestPictureInPicture(base::ListValue, bool activation, Done done) {
    asked_with_activation = activation;
    done.Run(true, false);
  }
  ARDIA_PIP_METHODS
};
int main() {
  content::WebContents contents{};
  content::RenderFrameHost frame{{}, &contents, false};
  contents.frame = &frame;
  LinuxPageMedia media{{}, 1, {}, {}, &contents, {}, false, false, false};
  bool valid = true;
  int calls = 0;
  bool okay = true, opened = false;
  const auto reply = [&](bool success, base::Value result) { ++calls; okay = success; opened = result.boolean; };
  media.pending_picture_in_picture_document_ = {&frame, &valid};
  media.pending_picture_in_picture_ = {reply};
  media.CancelPendingPictureInPicture();
  assert(calls == 1 && !okay);
  media.pending_picture_in_picture_document_ = {&frame, &valid};
  media.pending_picture_in_picture_ = {reply};
  const auto attempt = ++media.picture_in_picture_attempt_;
  media.pip = true;
  media.FinishPictureInPicture(attempt - 1);
  assert(calls == 1 && media.pending_picture_in_picture_);
  valid = false;
  media.FinishPictureInPicture(attempt);
  assert(calls == 2 && !okay);
  media.FinishPictureInPicture(attempt);
  assert(calls == 2);
  valid = true;
  media.pending_picture_in_picture_document_ = {&frame, &valid};
  media.pending_picture_in_picture_ = {reply};
  media.FinishPictureInPicture(++media.picture_in_picture_attempt_);
  assert(calls == 3 && okay && opened);
  media.pip = false;
  media.EnterPictureInPictureFromBrowserUi({reply});
  assert(!media.asked_with_activation && !media.asked_session);
  frame.activation = true;
  media.EnterPictureInPictureFromBrowserUi({reply});
  assert(media.asked_with_activation && !frame.activation);
  media.session_ = {true, true};
  media.EnterPictureInPictureFromBrowserUi({reply});
  assert(media.asked_session && !frame.activation);
}
'''.replace('ARDIA_PIP_METHODS', methods)
        with tempfile.TemporaryDirectory(prefix='ardia-pip-request-') as directory:
            scratch = Path(directory)
            unit = scratch / 'pip.cc'
            unit.write_text(fixture)
            binary = scratch / 'pip'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
