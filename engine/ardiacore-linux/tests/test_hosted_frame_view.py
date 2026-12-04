import os
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LINUX = ROOT / 'src/ardia/linux'
HEADER = LINUX / 'ac_linux_hosted_frame_view.h'
SOURCE = LINUX / 'ac_linux_hosted_frame_view.cc'
BASE = 'chrome/browser/ui/views/frame/browser_frame_view.cc'
REQUIRE_TREE = 'ARDIA_REQUIRE_CHROMIUM_SRC'

TRAPS_THE_LINUX_HOST_REACHES = (
    'RestoredMirroredFrameBorderInsets',
    'GetInputInsets',
    'GetRestoredClipRegion',
)

TRAP = re.compile(r'(?<![A-Za-z0-9_])NOTREACHED\s*\(')
RAW_STRING = re.compile(r'(?<![A-Za-z0-9_])(?:u8|u|U|L)?R"([^\s()\\]{0,16})\(')
NUMBER_CHARS = set('0123456789abcdefABCDEFxXbBpP._\'')
HEX_DIGITS = set('0123456789abcdefABCDEF')


def digit_separator(text, i):
    if i == 0 or i + 1 >= len(text) or text[i - 1] not in HEX_DIGITS or text[i + 1] not in HEX_DIGITS:
        return False
    j = i - 1
    while j >= 0 and text[j] in NUMBER_CHARS:
        j -= 1
    token = text[j + 1:i]
    return bool(token) and token[0].isdigit() and (j < 0 or not (text[j].isalnum() or text[j] == '_'))


def code_only(text):
    kept = []
    i = 0
    length = len(text)
    while i < length:
        char = text[i]
        pair = text[i:i + 2]
        if pair == '//':
            end = text.find('\n', i)
            end = length if end == -1 else end
            kept.append(' ' * (end - i))
            i = end
        elif pair == '/*':
            end = text.find('*/', i + 2)
            end = length if end == -1 else end + 2
            kept.append(re.sub(r'[^\n]', ' ', text[i:end]))
            i = end
        elif RAW_STRING.match(text, i):
            raw = RAW_STRING.match(text, i)
            delimiter = raw.group(1)
            end = text.find(')' + delimiter + '"', raw.end())
            end = length if end == -1 else end + len(delimiter) + 2
            kept.append(re.sub(r'[^\n]', ' ', text[i:end]))
            i = end
        elif char == "'" and digit_separator(text, i):
            kept.append(char)
            i += 1
        elif char in '"\'':
            j = i + 1
            while j < length and text[j] != char:
                j += 2 if text[j] == '\\' else 1
            end = min(j + 1, length)
            kept.append(char + ' ' * (end - i - 2) + char if end - i >= 2 else text[i:end])
            i = end
        else:
            kept.append(char)
            i += 1
    return ''.join(kept)


def matching(text, start, opening, closing):
    depth = 0
    for i in range(start, len(text)):
        if text[i] == opening:
            depth += 1
        elif text[i] == closing:
            depth -= 1
            if depth == 0:
                return i
    return -1


def definitions(text, owner):
    code = code_only(text)
    found = {}
    for header in re.finditer(rf'(?<![A-Za-z0-9_:~])(?:{re.escape(owner)}::)(~?\w+)\s*\(', code):
        name = header.group(1)
        if name in (owner, f'~{owner}'):
            continue
        close = matching(code, header.end() - 1, '(', ')')
        if close == -1:
            continue
        rest = re.match(r'\s*(?:const\s*)?(?:noexcept\s*)?(?:override\s*)?(?:final\s*)?\{', code[close + 1:])
        if not rest:
            continue
        opening = close + 1 + rest.end() - 1
        end = matching(code, opening, '{', '}')
        if end != -1:
            found.setdefault(name, []).append(code[opening + 1:end])
    return found


def traps(text, owner='BrowserFrameView'):
    return sorted(name for name, bodies in definitions(text, owner).items() if any(TRAP.search(body) for body in bodies))


def overridden(name):
    header = code_only(HEADER.read_text())
    declared = re.search(rf'\b{name}\([^)]*\)\s*(?:const\s*)?override;', header)
    bodies = definitions(SOURCE.read_text(), 'LinuxHostedFrameView').get(name, [])
    return declared is not None and bool(bodies) and not any(TRAP.search(body) for body in bodies)


class TrapParserTest(unittest.TestCase):
    def test_a_bare_trap_is_found(self):
        self.assertEqual(traps('gfx::Insets BrowserFrameView::GetInputInsets() const {\n  NOTREACHED();\n}\n'), ['GetInputInsets'])

    def test_a_trap_with_streamed_diagnostics_is_found(self):
        text = 'int BrowserFrameView::Streamed(int a) const {\n  NOTREACHED() << "unexpected " << a;\n}\n'
        self.assertEqual(traps(text), ['Streamed'])

    def test_a_trap_inside_a_conditional_body_is_found(self):
        text = (
            'SkRRect BrowserFrameView::Conditional() const {\n'
            '  if (frame_ && frame_->IsMaximized()) {\n'
            '    return SkRRect();\n'
            '  } else {\n'
            '    NOTREACHED();\n'
            '  }\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Conditional'])

    def test_comments_before_and_inside_a_definition_neither_hide_nor_fake_a_trap(self):
        text = (
            '// gfx::Insets BrowserFrameView::Fake() const { NOTREACHED(); }\n'
            '/* An old note } { */\n'
            'gfx::Insets BrowserFrameView::Commented() const {\n'
            '  // } closing brace in a comment\n'
            '  /* { */ NOTREACHED();\n'
            '}\n'
            '/* int BrowserFrameView::AlsoFake() { NOTREACHED(); } */\n'
            'int BrowserFrameView::Quiet() const {\n'
            '  // NOTREACHED() only in a comment\n'
            '  return 0;\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Commented'])

    def test_strings_calls_declarations_and_non_fatal_macros_are_not_traps(self):
        text = (
            'void BrowserFrameView::Logs() {\n'
            '  LOG(ERROR) << "NOTREACHED() { // not code";\n'
            '  const char* raw = R"x(NOTREACHED() })x";\n'
            '  DUMP_WILL_BE_NOTREACHED();\n'
            '  BrowserFrameView::GetInputInsets();\n'
            '}\n'
            'gfx::Insets BrowserFrameView::Declared() const;\n'
            'BrowserFrameView::BrowserFrameView(BrowserWidget* widget) : widget_(widget) {\n'
            '  NOTREACHED();\n'
            '}\n'
            'void BrowserFrameView::Nested(base::OnceCallback<void(int)> done) {\n'
            '  NOTREACHED();\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Nested'])


    def test_prefixed_raw_strings_are_not_code(self):
        for prefix in ('', 'u8', 'u', 'U', 'L'):
            text = (
                'void BrowserFrameView::Docs() {\n'
                f'  auto note = {prefix}R"doc( a"b }} int BrowserFrameView::Fake() {{ NOTREACHED(); }} )doc";\n'
                '}\n'
                'int BrowserFrameView::Real() const {\n'
                '  NOTREACHED();\n'
                '}\n'
            )
            with self.subTest(prefix=prefix):
                self.assertEqual(traps(text), ['Real'])

    def test_digit_separators_are_not_character_literals(self):
        text = (
            "int BrowserFrameView::Counted() const {\n"
            "  int limit = 1'000;\n"
            "  if (limit > 0x1'F'00 && limit < 2'000'000) {\n"
            "    NOTREACHED();\n"
            "  }\n"
            "  return limit;\n"
            "}\n"
            "int BrowserFrameView::After() const {\n"
            "  char quote = '\\'';\n"
            "  return quote + 0b1'0;\n"
            "}\n"
        )
        self.assertEqual(traps(text), ['Counted'])
        self.assertEqual(sorted(definitions(text, 'BrowserFrameView')), ['After', 'Counted'])

    def test_every_overload_counts_not_only_the_last(self):
        text = (
            'gfx::Size BrowserFrameView::Measure() const {\n'
            '  NOTREACHED();\n'
            '}\n'
            'gfx::Size BrowserFrameView::Measure(int width) const {\n'
            '  return gfx::Size(width, 0);\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Measure'])
        self.assertEqual(len(definitions(text, 'BrowserFrameView')['Measure']), 2)


class HostedFrameViewTest(unittest.TestCase):
    def test_the_frame_hints_a_compositing_desktop_asks_for_are_answered(self):
        for name in TRAPS_THE_LINUX_HOST_REACHES:
            with self.subTest(name=name):
                self.assertTrue(overridden(name), f'LinuxHostedFrameView must override {name}: BrowserFrameView traps it')

    def test_the_hosted_page_window_is_an_unrounded_opaque_rectangle(self):
        source = SOURCE.read_text()
        self.assertIn('SkRRect::MakeRect(SkRect::MakeWH(width(), height()))', source)
        self.assertEqual(traps(source, 'LinuxHostedFrameView'), [])

    def test_every_trap_in_the_real_base_class_is_overridden_when_a_tree_is_at_hand(self):
        tree = Path(os.environ.get('CHROMIUM_SRC', ''))
        if not os.environ.get('CHROMIUM_SRC') or not (tree / BASE).exists():
            if os.environ.get(REQUIRE_TREE) == '1':
                self.fail(f'{REQUIRE_TREE}=1 but CHROMIUM_SRC holds no {BASE}')
            self.skipTest('set CHROMIUM_SRC to a Chromium tree to check every NOTREACHED in BrowserFrameView')
        found = traps((tree / BASE).read_text())
        self.assertTrue(found, f'no NOTREACHED virtuals found in {BASE}; the parser needs updating')
        for name in found:
            with self.subTest(name=name):
                self.assertTrue(overridden(name), f'LinuxHostedFrameView must override {name}: BrowserFrameView traps it')


if __name__ == '__main__':
    unittest.main()
