import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'src'
DESKTOP_SOURCE = ROOT.parent / 'ardiacore-desktop/src'
LINUX = SOURCE / 'ardia/linux'
REPO = ROOT.parents[1]

PLUGIN_SOURCE = r'''
#include "ardia/linux/public/ardia_engine_api.h"

static const char* g_failure = "";
static int g_stopped = 0;

extern "C" {

uint32_t ARDIA_CALL ArdiaAppAbiVersion(void) {
  return ARDIA_APP_ABI_VERSION;
}

int32_t ARDIA_CALL ArdiaAppStart(const ArdiaEngineApi* engine) {
  if (!engine || engine->version < 2 || engine->size < sizeof(ArdiaEngineApi)) {
    g_failure = "v2 required";
    return 1;
  }
  g_failure = "";
  return ARDIA_APP_START_OK;
}

void ARDIA_CALL ArdiaAppStop(void) {
  g_stopped = 1;
}

const char* ARDIA_CALL ArdiaAppStartFailureText(void) {
  return g_failure;
}

}
'''


APP_POINTER_TYPES = r'(?:ArdiaEngine(?:Reply|EventSink|Task|FdReady|Ask)|ArdiaApp\w+Function)'
APP_ENTRY_POINTS = {'abi_version_fn', 'start_fn', 'stop_fn_', 'failure_text_fn_', 'event_sink_'}
NON_TYPE_KEYWORDS = {'return', 'else', 'co_return', 'co_await', 'co_yield', 'throw', 'case', 'default', 'delete', 'new',
                     'do', 'not', 'and', 'or', 'bitand', 'bitor', 'xor', 'compl', 'and_eq', 'or_eq', 'xor_eq', 'not_eq',
                     'sizeof', 'alignof', 'typeid', 'noexcept', 'decltype', 'if', 'while', 'for', 'switch', 'goto',
                     'this', 'true', 'false', 'nullptr', 'operator', 'using', 'namespace', 'static_assert'}
CONSTRUCTOR_PREFIX = re.compile(r'(?:^|[;{}]|(?<!:):|template\s*<[^;{}]*>|\b(?:explicit|constexpr|inline))\s*$')
DECLARATION_SCOPE = re.compile(r'(?:\b(?:struct|class|union|namespace)\b[^;{}()]*|extern\s*"C"\s*)$')
FUNCTION_BODY_HEAD = re.compile(r'\b(?:const|noexcept|override|final|mutable|try)$')
APP_POINTER_VARIABLE = re.compile(r'\s*(?:const\s+)?' + APP_POINTER_TYPES + r'\s+')


def matching_open(source, close):
    depth = 0
    for index in range(close, -1, -1):
        if source[index] in ')]}':
            depth += 1
        elif source[index] in '([{':
            depth -= 1
            if depth == 0:
                return index
    return -1


def skip_space_back(source, index):
    while index >= 0 and source[index].isspace():
        index -= 1
    return index


def statement_start(source, position):
    index = position - 1
    while index >= 0:
        char = source[index]
        if char in ')]':
            index = matching_open(source, index)
            if index < 0:
                return 0
        elif char in '([{};':
            return index + 1
        elif char == ':' and source[index - 1:index] == ':':
            index -= 1
        elif char == ':' and source[index + 1:index + 2] != ':':
            return index + 1
        index -= 1
    return 0


def in_declaration_scope(source, position):
    index = position - 1
    while index >= 0:
        char = source[index]
        if char in ')]}':
            index = matching_open(source, index)
            if index < 0:
                return True
        elif char == '{':
            return DECLARATION_SCOPE.search(source[:index].rstrip()) is not None
        index -= 1
    return True


def constructor_initializer_colon(source, colon):
    if source[colon - 1:colon] == ':' or source[colon + 1:colon + 2] == ':':
        return False
    close = skip_space_back(source, colon - 1)
    if source[close:close + 1] == ')':
        specifier_open = matching_open(source, close)
        noexcept = re.search(r'\bnoexcept\s*$', source[:max(specifier_open, 0)])
        if specifier_open >= 0 and noexcept:
            close = skip_space_back(source, noexcept.start() - 1)
    noexcept = re.search(r'\bnoexcept\s*$', source[:close + 1])
    if noexcept:
        close = skip_space_back(source, noexcept.start() - 1)
    if source[close:close + 1] != ')':
        return False
    open_paren = matching_open(source, close)
    if open_paren < 0:
        return False
    head = source[:open_paren].rstrip()
    name = re.search(r'~?[\w:<>]*\w$', head)
    if name is None or name.group().lstrip('~').split('::')[-1] in NON_TYPE_KEYWORDS:
        return False
    return CONSTRUCTOR_PREFIX.search(head[:name.start()].rstrip()) is not None


def is_member_initializer_name(source, position):
    index = skip_space_back(source, position - 1)
    if index < 0 or source[index] not in ':,':
        return False
    while index >= 0:
        char = source[index]
        if char in ')]}':
            index = matching_open(source, index)
            if index < 0:
                return False
        elif char in '([{;?':
            return False
        elif char == ':' and source[index - 1:index] == ':':
            index -= 1
        elif char == ':':
            return constructor_initializer_colon(source, index)
        index -= 1
    return False


def without_template_arguments(text):
    while True:
        stripped = re.sub(r'<[^<>;{}()]*>', '', text)
        if stripped == text:
            return text
        text = stripped


def is_scope_declaration(source, position):
    prefix = without_template_arguments(source[statement_start(source, position):position])
    tokens = re.findall(r'[\w:]+|&&|[*&]|\S', prefix)
    words = [token for token in tokens if re.fullmatch(r'[\w:]+', token)]
    declarators = tokens[len(words):]
    if not words or tokens[:len(words)] != words or any(token not in ('*', '&', '&&') for token in declarators):
        return False
    return not any(word in NON_TYPE_KEYWORDS for word in words)


def is_app_pointer_variable(source, position):
    return APP_POINTER_VARIABLE.fullmatch(source[statement_start(source, position):position]) is not None


def is_exempt(source, position):
    if source[:position].rstrip().endswith(('->', '.')):
        return False
    if in_declaration_scope(source, position):
        return is_member_initializer_name(source, position) or is_scope_declaration(source, position)
    return is_app_pointer_variable(source, position)


def matching_close(source, open_bracket):
    depth = 0
    for index in range(open_bracket, len(source)):
        if source[index] in '([{':
            depth += 1
        elif source[index] in ')]}':
            depth -= 1
            if depth == 0:
                return index
    return len(source)


def enclosing_bracket(source, position):
    index = position - 1
    while index >= 0:
        char = source[index]
        if char in ')]}':
            index = matching_open(source, index)
            if index < 0:
                return -1
        elif char in '([{':
            return index
        index -= 1
    return -1


def body_after_parameters(source, close):
    index = close + 1
    while index < len(source):
        char = source[index]
        if char in '([':
            index = matching_close(source, index)
        elif char in ';)]}':
            return None
        elif char == '{':
            head = source[close + 1:index].rstrip()
            if not head or head[-1] in ')}' or '->' in head or FUNCTION_BODY_HEAD.search(head):
                return index, matching_close(source, index)
            index = matching_close(source, index)
        index += 1
    return None


def declaration_region(source, position):
    opener = enclosing_bracket(source, position)
    if opener < 0 or source[opener] == '[':
        return 0, len(source)
    if source[opener] == '(':
        return body_after_parameters(source, matching_close(source, opener))
    if in_declaration_scope(source, position):
        return 0, len(source)
    return position, matching_close(source, opener)


def app_pointer_regions(source):
    regions = {name: [(0, len(source))] for name in APP_ENTRY_POINTS}
    declarations = (APP_POINTER_TYPES + r'\s+(\w+)\s*[=;,)]',
                    r'auto\s+(\w+)\s*=\s*reinterpret_cast<' + APP_POINTER_TYPES + '>')
    for pattern in declarations:
        for match in re.finditer(pattern, source):
            region = declaration_region(source, match.start(1))
            if region:
                regions.setdefault(match.group(1), []).append(region)
    return regions


def direct_app_calls(source):
    lines = set()
    for pointer, regions in app_pointer_regions(source).items():
        for match in re.finditer(r'(?<![\w:])' + re.escape(pointer) + r'\s*\(', source):
            in_scope = any(start <= match.start() <= end for start, end in regions)
            if in_scope and not is_exempt(source, match.start()):
                lines.add(source.count('\n', 0, match.start()) + 1)
    return sorted(lines)


class LinuxAppHostTests(unittest.TestCase):
    def test_copied_engine_api_header_matches_canonical_crate_header(self):
        canonical = (REPO / 'crates/ardia-engine/include/ardia_engine_api.h').read_bytes()
        copied = (LINUX / 'public/ardia_engine_api.h').read_bytes()
        self.assertEqual(copied, canonical)

    def test_core_state_machines_abi_layout_and_dlopen_lifecycle(self):
        compiler = os.environ.get('CXX', 'c++')
        shared_flag = '-dynamiclib' if platform.system() == 'Darwin' else '-shared'
        plugin_name = 'libardia_app_test.dylib' if platform.system() == 'Darwin' else 'libardia_app_test.so'
        link_dl = [] if platform.system() == 'Darwin' else ['-ldl', '-lpthread']
        with tempfile.TemporaryDirectory(prefix='ardia-linux-app-host-') as directory:
            root = Path(directory)
            plugin_cc = root / 'plugin.cc'
            plugin_cc.write_text(PLUGIN_SOURCE)
            plugin_lib = root / plugin_name
            subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-fPIC', shared_flag,
                 '-I', str(SOURCE), str(plugin_cc), '-o', str(plugin_lib)],
                check=True, text=True, timeout=120,
            )
            binary = root / 'app-host-core'
            subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                 '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                 '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                 str(ROOT / 'tests/app_host_core_test.cc'),
                 str(LINUX / 'ac_linux_app_core.cc'),
                 *link_dl, '-o', str(binary)],
                check=True, text=True, timeout=180,
            )
            result = subprocess.run(
                [str(binary), str(plugin_lib)],
                text=True, timeout=60, capture_output=True,
                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, 'ok\n')

    def test_glib_fd_watcher_readiness_unwatch_and_stop_all(self):
        pkg_config = shutil.which('pkg-config')
        if not pkg_config:
            if platform.system() == 'Linux':
                self.fail('pkg-config is required on Linux')
            self.skipTest('pkg-config is unavailable')
        glib = subprocess.run(
            [pkg_config, '--cflags', '--libs', 'glib-2.0'],
            capture_output=True, text=True, timeout=30,
        )
        if glib.returncode != 0:
            if platform.system() == 'Linux':
                self.fail(f'glib-2.0 is required on Linux: {glib.stderr}')
            self.skipTest('glib-2.0 is unavailable')
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-linux-fd-watch-') as directory:
            binary = Path(directory) / 'fd-watch-test'
            subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                 '-DUSE_GLIB', '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                 '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                 str(ROOT / 'tests/fd_watch_test.cc'),
                 str(LINUX / 'ac_linux_fd_watch.cc'),
                 str(LINUX / 'ac_linux_app_core.cc'),
                 *glib.stdout.split(), '-o', str(binary)],
                check=True, text=True, timeout=180,
            )
            result = subprocess.run(
                [str(binary)],
                text=True, timeout=60, capture_output=True,
                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, 'ok\n')

    def test_every_call_into_the_app_library_skips_cfi(self):
        helper = (LINUX / 'ac_linux_app_call.h').read_text()
        self.assertIn('clang::no_sanitize("cfi-icall")', helper)
        self.assertIn('gnu::noinline', helper)
        self.assertIn('CallIntoApp(Function function', helper)
        for name in ('ac_linux_app_host.cc', 'ac_linux_app_core.cc', 'ac_linux_fd_watch.cc'):
            calls = direct_app_calls((LINUX / name).read_text())
            self.assertEqual(calls, [], f'{name} calls app pointers directly at lines {calls}; '
                             'call them through CallIntoApp so cfi-icall does not trap on a pointer from dlsym')

    def test_the_cfi_guard_finds_bare_and_member_calls_and_accepts_call_into_app(self):
        source = """
struct Host {
  ArdiaEngineEventSink event_sink_ = nullptr;
  ArdiaEngineFdReady ready;
  Host(ArdiaEngineFdReady r) : ready(r) {}
  void Bare(void* context) { event_sink_(context, "t", "{}"); }
  void Member(Host* source) { source->ready(nullptr, 1, 2); }
  void This() { this->event_sink_(nullptr, "t", "{}"); }
  void Wrapped(void* context) { CallIntoApp(event_sink_, context, "t", "{}"); }
  void Field(Host* source) { CallIntoApp(source->ready, nullptr, 1, 2); }
  void Ternary(bool quiet) { quiet ? Skip() : event_sink_(nullptr, "t", "{}"); }
  void Argument(void* context) { Note(context, event_sink_(context, "t", "{}")); }
  Host(ArdiaEngineFdReady r, int) : ready(r), other(ready) {}
};
"""
        self.assertEqual(direct_app_calls(source), [6, 7, 8, 11, 12])

    def test_the_cfi_guard_finds_calls_after_case_labels_inside_initializers_and_after_logical_and(self):
        source = """
struct Host {
  ArdiaAppStopFunction stop_fn_ = nullptr;
  ArdiaAppAbiVersionFunction abi_version_fn = nullptr;
  uint32_t version;
  explicit Host(ArdiaAppStopFunction stop_fn) : stop_fn_(stop_fn), version{0} {}
  void Switch(int code) { switch (code) { case Code(): stop_fn_(); } }
  Host(ArdiaAppStopFunction stop_fn, int)
      : stop_fn_(stop_fn),
        version(abi_version_fn()) {}
  void Ready(bool ready) { ready && stop_fn_(); }
  void Ok(bool ok) { ok && abi_version_fn(); }
  Host() noexcept : stop_fn_(nullptr), version(Clamp(1, abi_version_fn())) {}
};
"""
        self.assertEqual(direct_app_calls(source), [7, 10, 11, 12, 13])

    def test_the_cfi_guard_fails_closed_inside_function_bodies(self):
        source = """
struct Host {
  ArdiaAppStopFunction stop_fn_ = nullptr;
  ArdiaAppAbiVersionFunction abi_version_fn = nullptr;
  void TrueTemplate() { low<true> abi_version_fn(); }
  void FalseTemplate() { low<false> abi_version_fn(); }
  void And(bool ok) { ok and abi_version_fn(); }
  void Or(bool ok) { ok or abi_version_fn(); }
  void Logical(bool ok) { ok&& abi_version_fn(); }
  void Bitwise(int ok) { ok& abi_version_fn(); }
  void Product(int ok) { ok * abi_version_fn(); }
  void Case(int code) { switch (code) { case (Code()): stop_fn_(); } }
  void Default(int code) { switch (code) { default: stop_fn_(); } }
  void Mask(int mask) { abi_version_fn() & mask; }
  void Both(bool ok) { abi_version_fn() && ok; }
  void Ternary(int low, int high) { low < high and high > abi_version_fn() ? Yes() : No(); }
  void Chained(int low, int high) { low < high > abi_version_fn(); }
  void Declared() { unsigned& abi_version_fn(); }
  void Templated() { const Foo<int, Bar<char>>* abi_version_fn(); }
  void Local() { ArdiaEngineTask stop_fn_(nullptr); }
  void ConstLocal() { const ArdiaAppStopFunction stop_fn_(nullptr); }
};
"""
        self.assertEqual(direct_app_calls(source), list(range(5, 20)))

    def test_the_cfi_guard_exempts_only_declarations_at_namespace_and_class_scope(self):
        source = """
struct Host {
  ArdiaAppAbiVersionFunction abi_version_fn = nullptr;
  Foo<Bar &&>* abi_version_fn();
  Foo<Bar&&>* abi_version_fn();
  std::bool_constant<true> abi_version_fn();
  unsigned & abi_version_fn();
  int abi_version_fn() &;
  int abi_version_fn() &&;
  std::unique_ptr<Foo<int>> const& abi_version_fn(char);
  virtual Foo<Bar&>* abi_version_fn(long) const override;
  bool flag = ok && abi_version_fn();
  int braced{low < high > abi_version_fn()};
  static_assert(abi_version_fn());
};
int&& abi_version_fn();
extern "C" {
uint32_t abi_version_fn(void);
}
"""
        self.assertEqual(direct_app_calls(source), [12, 13, 14])

    def test_the_cfi_guard_exempts_only_member_initializer_names(self):
        source = """
struct Host {
  ArdiaAppStopFunction stop_fn_ = nullptr;
  ArdiaAppAbiVersionFunction abi_version_fn = nullptr;
  uint32_t version;
  Host() noexcept(true) : stop_fn_(nullptr) {}
  Host(int) noexcept(noexcept(Make())) : stop_fn_(nullptr), version{0} {}
  Host(char) : version(abi_version_fn()) {}
  Host(long) : stop_fn_(nullptr), version(Clamp(1, abi_version_fn())) {}
};
Host::Host(short) : stop_fn_(nullptr), version(abi_version_fn()) {}
"""
        self.assertEqual(direct_app_calls(source), [8, 9, 11])

    def test_the_cfi_guard_scopes_parameter_and_local_pointer_names(self):
        source = """
void Api(ArdiaEngineReply reply, void* context) { reply(context, "{}"); }
void Other(void* context) { AppReply reply(Callback, context); }
void Lambda() { Post([](ArdiaEngineTask task, uintptr_t context) { task(context); }); }
void Unrelated() { Task task(1); }
void Local() {
  ArdiaEngineFdReady ready = Lookup();
  ready(nullptr, 1, 2);
}
void Later() { Ready ready(1); }
struct Holder {
  Holder(ArdiaEngineReply callback) : callback_{callback} { callback(nullptr, "{}"); }
  ArdiaEngineReply callback_ = nullptr;
};
void Typedef() { using Fn = void (*)(ArdiaEngineAsk ask); Ask ask(1); }
"""
        self.assertEqual(direct_app_calls(source), [2, 4, 8, 12])

    def test_app_host_wires_v2_api_never_dlcloses_and_hooks_lifecycle(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.assertIn('dlopen(library_path.value().c_str(), RTLD_NOW | RTLD_LOCAL)', host)
        self.assertNotIn('dlclose(', host)
        for symbol in (
            'ARDIA_APP_START_SYMBOL',
            'ARDIA_APP_ABI_VERSION_SYMBOL',
            'ARDIA_APP_STOP_SYMBOL',
            'ARDIA_APP_START_FAILURE_TEXT_SYMBOL',
        ):
            self.assertIn(symbol, host)
        for slot in (
            '&ApiSetEventSink',
            '&ApiHostCall',
            '&ApiEngineCall',
            '&ApiTestGateRefusal',
            '&ApiPostTask',
            '&ApiWatchFd',
            '&ApiUnwatchFd',
            '&ApiDisplay',
            '&ApiAttachWindow',
            '&ApiDetachWindow',
            '&ApiSetQuestionHandler',
            '&ApiSetDisplayDispatch',
        ):
            self.assertIn(slot, host)
        self.assertIn('CallIntoApp(stop_fn_)', host)
        self.assertIn('blocked_content::UrlListManager::Observer', host)
        self.assertNotIn('PopupBlockerTabHelper::Observer', host)
        self.assertIn('#include "chrome/browser/lifetime/application_lifetime.h"', host)
        self.assertIn('#include "components/find_in_page/find_types.h"', host)
        self.assertIn('TabStripModelChange::kReplaced', host)
        self.assertIn('g_ardia_linux_hosts_normal_windows = true;', host)
        self.assertIn('g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;', host)
        self.assertIn('g_ardia_linux_before_shutdown = &StopLinuxAppHost;', host)
        self.assertIn('g_ardia_linux_defer_quit =', host)
        self.assertIn('SendSecretJson(ardia::Secret(', host)
        self.assertIn('ReleaseProfile(', host)
        self.assertIn('ResolveDesktopProfile(\n        profile_name, false,', host)

        x11_host = (LINUX / 'ac_linux_x11_host.cc').read_text()
        self.assertIn('ReparentWindow', x11_host)
        self.assertIn('.Sync()', x11_host)
        self.assertIn('X11WindowIsDescendantOf', x11_host)
        self.assertIn('ConfigureWindow', x11_host)
        self.assertIn('ARDIA_ENGINE_SURFACE_X11', x11_host)
        self.assertIn('ARDIA_ENGINE_SURFACE_WAYLAND', x11_host)

        fd_watch = (LINUX / 'ac_linux_fd_watch.cc').read_text()
        self.assertIn('g_source_new', fd_watch)
        self.assertIn('G_IO_HUP | G_IO_ERR | G_IO_NVAL', fd_watch)
        self.assertIn('ReadyBitsFromPollEvents', fd_watch)
        self.assertIn('PollReadyBits', fd_watch)

        linux_host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('ardiacore::PrepareLinuxAppHost();', linux_host)
        self.assertIn('if (ardiacore::StartLinuxAppHost()) return;', linux_host)
        self.assertIn('ardiacore::StopLinuxAppHost();', linux_host)
        self.assertLess(
            linux_host.index('g_ardia_linux_unhandled_key ='),
            linux_host.index('if (ardiacore::StartLinuxAppHost()) return;'),
        )
        self.assertLess(
            linux_host.index('ardia::SetLinuxOpenUrlsSink('),
            linux_host.index('if (ardiacore::StartLinuxAppHost()) return;'),
        )

        patch = (REPO / 'engine/patches/chromium-ardia-linux-layer.patch').read_text()
        self.assertIn('ardia::PrepareLinuxHost();', patch)
        self.assertIn('ardia::StartLinuxHost();', patch)
        self.assertIn('ardia::StopLinuxHost();', patch)
        self.assertIn('g_ardia_linux_before_shutdown', patch)
        self.assertIn('g_ardia_linux_defer_quit', patch)

        hosted_patch = (REPO / 'engine/patches/chromium-linux-hosted-browser-windows.patch').read_text()
        self.assertIn('g_ardia_linux_hosts_normal_windows', hosted_patch)
        self.assertIn('g_ardia_linux_frame_view', hosted_patch)
        self.assertIn('chromium-linux-hosted-browser-windows.patch linux', (REPO / 'engine/patches/series').read_text())

        build = (LINUX / 'BUILD.gn').read_text()
        for entry in (
            '"ac_linux_app_core.cc"',
            '"ac_linux_app_host.cc"',
            '"ac_linux_fd_watch.cc"',
            '"ac_linux_hosted_frame_view.cc"',
            '"ac_linux_hosted_frame_view.h"',
            '"ac_linux_x11_host.cc"',
            '"public/ardia_engine_api.h"',
            '"//chrome/browser/ui/views/frame:browser_frame_view"',
            '"//components/keep_alive_registry"',
            '"//ui/base:ozone_buildflags"',
            '"//ui/gfx/x"',
            '"//build/config/linux:glib"',
        ):
            self.assertIn(entry, build)


if __name__ == '__main__':
    unittest.main()
