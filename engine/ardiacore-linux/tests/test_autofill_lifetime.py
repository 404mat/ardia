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
    def test_replaced_closed_or_navigated_forms_never_show_or_accept_a_stale_offer(self):
        source = SOURCE.read_text()
        functions = method(source, 'class Prompt :') + ';\n' + method(source, 'Prompt* PendingPrompt(')
        functions += '\n' + method(source, 'std::string ResolveAutofillPrompt(')
        header = (ROOT / 'tests/fixtures/page_state.h').read_text()
        header = header.replace('  bool is_int() const', '  int GetInt() const { return static_cast<int>(GetDouble()); }\n  bool is_int() const', 1)
        header = header.replace('class DictValue;', 'class SupportsUserData { public: struct Data { virtual ~Data() = default; }; };\nclass DictValue;', 1)
        header = header.replace('  bool live=true;', '  url::Origin GetLastCommittedOrigin() const { return url::Origin::Create(GURL("https://forms.test")); }\n  bool live=true;', 1)
        header = header.replace('  explicit WebContents(Profile* p):profile(p) {}', '''  std::map<const void*, std::unique_ptr<base::SupportsUserData::Data>> user_data;
  base::SupportsUserData::Data* GetUserData(const void* key) { auto found=user_data.find(key); return found==user_data.end()?nullptr:found->second.get(); }
  void SetUserData(const void* key, std::unique_ptr<base::SupportsUserData::Data> value) { user_data[key]=std::move(value); }
  void RemoveUserData(const void* key) { user_data.erase(key); }
  explicit WebContents(Profile* p):profile(p) {}''', 1)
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
