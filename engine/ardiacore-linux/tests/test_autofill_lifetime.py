import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import method

ROOT = Path(__file__).resolve().parents[1]
SOURCE = Path(os.environ.get('ARDIA_AUTOFILL_SOURCE', ROOT / 'src/ardia/linux/ac_linux_autofill_prompts.cc'))


class AutofillLifetimeTests(unittest.TestCase):
    def test_submission_continuation_rotates_ownership_and_rejects_stale_offers(self):
        source = SOURCE.read_text()
        functions = method(source, 'class Prompt :') + ';\n' + method(source, 'Prompt* PendingPrompt(')
        functions += '\n' + method(source, 'std::string ResolveAutofillPrompt(')
        header = (ROOT / 'tests/fixtures/page_state.h').read_text()
        header = header.replace('  bool is_int() const', '  int GetInt() const { return static_cast<int>(GetDouble()); }\n  bool is_int() const', 1)
        header = header.replace('class DictValue;', 'class SupportsUserData { public: struct Data { virtual ~Data() = default; }; };\nclass DictValue;', 1)
        header = header.replace('  bool live=true;', '  GURL origin_url{"https://forms.test"}; url::Origin GetLastCommittedOrigin() const { return url::Origin::Create(origin_url); }\n  bool live=true;', 1)
        header = header.replace('  explicit WebContents(Profile* p):profile(p) {}', '''  std::map<const void*, std::unique_ptr<base::SupportsUserData::Data>> user_data;
  base::SupportsUserData::Data* GetUserData(const void* key) { auto found=user_data.find(key); return found==user_data.end()?nullptr:found->second.get(); }
  void SetUserData(const void* key, std::unique_ptr<base::SupportsUserData::Data> value) { user_data[key]=std::move(value); }
  void RemoveUserData(const void* key) { user_data.erase(key); }
  explicit WebContents(Profile* p):profile(p) {}''', 1)
        header = header.replace('std::string Serialize() const {', 'bool opaque() const { return false; } bool IsSameOriginWith(const Origin& other) const { return Serialize()==other.Serialize(); } std::string Serialize() const {', 1)
        header = header.replace('namespace content {\nclass WebContents;', 'namespace content {\nusing GlobalRenderFrameHostId = int;\nclass WebContents;', 1)
        header = header.replace('struct RenderFrameHost {', '''struct RenderFrameHost {
  static inline RenderFrameHost* initiator = nullptr;
  static RenderFrameHost* FromFrameToken(std::pair<int,int> token) { return token==std::pair<int,int>(7,42)?initiator:nullptr; }
  int GetGlobalId() const { return 11; }''', 1)
        header = header.replace('struct NavigationHandle {', '''struct NavigationHandle {
  bool renderer=true, form=true, error=false;
  int process=7, previous=11;
  std::optional<int> token=42;
  std::optional<int> submission_token=123;
  GURL target{"https://forms.test/saved"};
  std::optional<int> GetArdiaFormSubmissionToken() const { return submission_token; }
  bool IsRendererInitiated() const { return renderer; }
  bool IsFormSubmission() const { return form; }
  bool IsErrorPage() const { return error; }
  const GURL& GetURL() const { return target; }
  const std::optional<int>& GetInitiatorFrameToken() const { return token; }
  int GetInitiatorProcessId() const { return process; }
  int GetPreviousRenderFrameHostId() const { return previous; }''', 1)
        header = header.replace('  virtual void DidStartNavigation(NavigationHandle*) {}', '  virtual void ReadyToCommitNavigation(NavigationHandle*) {}\n  virtual void DidStartNavigation(NavigationHandle*) {}', 1)
        fixture = (ROOT / 'tests/fixtures/autofill_lifetime.cc').read_text().replace('ARDIA_PROMPT_METHODS', functions)
        with tempfile.TemporaryDirectory(prefix='ardia-autofill-lifetime-') as directory:
            scratch = Path(directory)
            (scratch / 'page_state.h').write_text(header)
            unit = scratch / 'autofill.cc'
            unit.write_text(fixture)
            binary = scratch / 'autofill'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                '-I', str(scratch), '-I', str(ROOT / 'src'), str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
