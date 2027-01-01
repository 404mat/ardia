import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None

MOBILE_ROOT_CRATES = (
    "mobile",
    "flight-recorder",
    "browsing",
    "content-rules",
    "mobile-store",
    "mobile-sync",
    "mobile-ux",
    "omnibox",
    "sync-merge",
    "sync-protocol",
    "theme",
    "uniffi-bindgen",
    "engine-ffi",
    "import-ffi",
    "import-core",
    "sync-core",
    "crypto",
)

ANDROID_CORE_FILES = (
    "rust-toolchain.toml",
    "scripts/mobile/build-android-core.sh",
    "scripts/lib/cargo-path.sh",
    "mobile/core/android/uniffi.toml",
    "mobile/core/android/core.properties",
    "spec/data/tlds.ts",
    "spec/data/bangList.json",
)

IOS_CORE_FILES = (
    "rust-toolchain.toml",
    "scripts/mobile/build-core.sh",
    "scripts/lib/cargo-path.sh",
    "spec/data/tlds.ts",
    "spec/data/bangList.json",
)

MOBILE_PROFILES = ("mobile", "mobile-ci", "release", "dev", "test")


class TomlParser:
    def __init__(self, text):
        self.text = text
        self.pos = 0
        self.length = len(text)

    def skip_ws(self, allow_newlines=False):
        while self.pos < self.length:
            ch = self.text[self.pos]
            if ch in " \t\r" or (allow_newlines and ch == "\n"):
                self.pos += 1
            elif ch == "#":
                while self.pos < self.length and self.text[self.pos] != "\n":
                    self.pos += 1
            else:
                break

    def parse_basic_string(self):
        self.pos += 1
        out = []
        escapes = {"b": "\b", "t": "\t", "n": "\n", "f": "\f", "r": "\r", '"': '"', "\\": "\\"}
        while self.pos < self.length:
            ch = self.text[self.pos]
            if ch == '"':
                self.pos += 1
                return "".join(out)
            if ch == "\\":
                self.pos += 1
                esc = self.text[self.pos]
                self.pos += 1
                if esc in escapes:
                    out.append(escapes[esc])
                elif esc == "u":
                    out.append(chr(int(self.text[self.pos:self.pos + 4], 16)))
                    self.pos += 4
                elif esc == "U":
                    out.append(chr(int(self.text[self.pos:self.pos + 8], 16)))
                    self.pos += 8
                else:
                    raise ValueError(f"unsupported escape \\{esc}")
            else:
                out.append(ch)
                self.pos += 1
        raise ValueError("unterminated basic string")

    def parse_literal_string(self):
        self.pos += 1
        start = self.pos
        end = self.text.find("'", start)
        if end < 0:
            raise ValueError("unterminated literal string")
        self.pos = end + 1
        return self.text[start:end]

    def parse_key_part(self):
        self.skip_ws()
        ch = self.text[self.pos]
        if ch == '"':
            return self.parse_basic_string()
        if ch == "'":
            return self.parse_literal_string()
        start = self.pos
        while self.pos < self.length and (self.text[self.pos].isalnum() or self.text[self.pos] in "_-"):
            self.pos += 1
        if self.pos == start:
            raise ValueError(f"expected key at offset {self.pos}")
        return self.text[start:self.pos]

    def parse_key_path(self):
        parts = [self.parse_key_part()]
        while True:
            self.skip_ws()
            if self.pos < self.length and self.text[self.pos] == ".":
                self.pos += 1
                parts.append(self.parse_key_part())
            else:
                break
        return parts

    def parse_array(self):
        self.pos += 1
        items = []
        while True:
            self.skip_ws(allow_newlines=True)
            if self.pos >= self.length:
                raise ValueError("unterminated array")
            if self.text[self.pos] == "]":
                self.pos += 1
                return items
            items.append(self.parse_value())
            self.skip_ws(allow_newlines=True)
            if self.pos < self.length and self.text[self.pos] == ",":
                self.pos += 1
            elif self.pos < self.length and self.text[self.pos] == "]":
                self.pos += 1
                return items
            else:
                raise ValueError(f"expected ',' or ']' at offset {self.pos}")

    def parse_inline_table(self):
        self.pos += 1
        table = {}
        while True:
            self.skip_ws()
            if self.pos >= self.length:
                raise ValueError("unterminated inline table")
            if self.text[self.pos] == "}":
                self.pos += 1
                return table
            path = self.parse_key_path()
            self.skip_ws()
            if self.pos >= self.length or self.text[self.pos] != "=":
                raise ValueError(f"expected '=' at offset {self.pos}")
            self.pos += 1
            self.skip_ws()
            value = self.parse_value()
            assign_path(table, path, value)
            self.skip_ws()
            if self.pos < self.length and self.text[self.pos] == ",":
                self.pos += 1
            elif self.pos < self.length and self.text[self.pos] == "}":
                self.pos += 1
                return table
            else:
                raise ValueError(f"expected ',' or '}}' at offset {self.pos}")

    def parse_value(self):
        self.skip_ws()
        ch = self.text[self.pos]
        if ch == '"':
            return self.parse_basic_string()
        if ch == "'":
            return self.parse_literal_string()
        if ch == "[":
            return self.parse_array()
        if ch == "{":
            return self.parse_inline_table()
        start = self.pos
        while self.pos < self.length and self.text[self.pos] not in " \t\r\n,]}#":
            self.pos += 1
        token = self.text[start:self.pos]
        if token == "true":
            return True
        if token == "false":
            return False
        cleaned = token.replace("_", "")
        try:
            return int(cleaned, 0)
        except ValueError:
            pass
        try:
            return float(cleaned)
        except ValueError:
            raise ValueError(f"unsupported TOML token {token!r}")

    def parse(self):
        root = {}
        current = root
        while True:
            self.skip_ws(allow_newlines=True)
            if self.pos >= self.length:
                return root
            if self.text[self.pos] == "[":
                is_array = self.pos + 1 < self.length and self.text[self.pos + 1] == "["
                self.pos += 2 if is_array else 1
                path = self.parse_key_path()
                self.skip_ws()
                closing = "]]" if is_array else "]"
                if not self.text.startswith(closing, self.pos):
                    raise ValueError(f"expected {closing!r} at offset {self.pos}")
                self.pos += len(closing)
                current = descend_table(root, path, is_array)
            else:
                path = self.parse_key_path()
                self.skip_ws()
                if self.pos >= self.length or self.text[self.pos] != "=":
                    raise ValueError(f"expected '=' at offset {self.pos}")
                self.pos += 1
                value = self.parse_value()
                assign_path(current, path, value)


def assign_path(target, path, value):
    node = target
    for key in path[:-1]:
        nxt = node.get(key)
        if nxt is None:
            nxt = {}
            node[key] = nxt
        node = nxt
    node[path[-1]] = value


def descend_table(root, path, is_array):
    node = root
    for key in path[:-1]:
        nxt = node.get(key)
        if nxt is None:
            nxt = {}
            node[key] = nxt
        elif isinstance(nxt, list):
            nxt = nxt[-1]
        node = nxt
    last = path[-1]
    if is_array:
        arr = node.setdefault(last, [])
        entry = {}
        arr.append(entry)
        return entry
    nxt = node.get(last)
    if nxt is None:
        nxt = {}
        node[last] = nxt
    elif isinstance(nxt, list):
        nxt = nxt[-1]
    return nxt


def parse_toml(text, use_fallback=False):
    if tomllib is not None and not use_fallback:
        return tomllib.loads(text)
    return TomlParser(text).parse()


def package_identity(pkg):
    return (pkg["name"], pkg.get("version", ""), pkg.get("source", ""))


def format_identity(identity):
    return " ".join(part for part in identity if part)


def resolve_dep(spec, by_name):
    parts = spec.split()
    name = parts[0]
    version = parts[1] if len(parts) >= 2 else None
    source = parts[2][1:-1] if len(parts) >= 3 and parts[2].startswith("(") and parts[2].endswith(")") else None
    matches = []
    for candidate in by_name.get(name, ()):
        if version is not None and candidate.get("version") != version:
            continue
        if source is not None and candidate.get("source") != source:
            continue
        matches.append(candidate)
    if not matches:
        raise ValueError(f"unresolved Cargo.lock dependency {spec!r}")
    return matches


def closure_packages(lock_data, roots=MOBILE_ROOT_CRATES):
    packages = lock_data.get("package")
    if not isinstance(packages, list):
        raise ValueError("Cargo.lock has no [[package]] entries")
    by_name = {}
    for pkg in packages:
        by_name.setdefault(pkg["name"], []).append(pkg)
    missing = [name for name in roots if name not in by_name]
    if missing:
        raise ValueError(f"missing root crates in Cargo.lock: {', '.join(missing)}")
    seen = {}
    pending = [pkg for name in roots for pkg in by_name[name]]
    while pending:
        pkg = pending.pop()
        identity = package_identity(pkg)
        if identity in seen:
            continue
        resolved = []
        for spec in pkg.get("dependencies", ()):
            for dep in resolve_dep(spec, by_name):
                resolved.append(format_identity(package_identity(dep)))
                pending.append(dep)
        seen[identity] = {
            "name": pkg["name"],
            "version": pkg.get("version", ""),
            "source": pkg.get("source", ""),
            "checksum": pkg.get("checksum", ""),
            "dependencies": sorted(set(resolved)),
        }
    ordered = [seen[key] for key in sorted(seen)]
    closure_names = {entry["name"] for entry in ordered}
    return ordered, closure_names


def dep_entry_matches(dep_key, spec, closure_names):
    if dep_key in closure_names:
        return True
    return isinstance(spec, dict) and spec.get("package") in closure_names


def package_selector_matches(selector, packages):
    if selector == "*":
        return True
    url, _, fragment = selector.partition("#")
    if "://" in url:
        folder = url.partition("?")[0].rstrip("/").rpartition("/")[2]
        folder = folder[:-4] if folder.endswith(".git") else folder
        selector = f"{folder}@{fragment}" if fragment[:1].isdigit() else fragment or folder
    name, _, version = selector.replace(":", "@").partition("@")
    return any(
        pkg["name"] == name and (not version or re.match(re.escape(version) + r"(?![^.+-])", pkg["version"]))
        for pkg in packages
    )


def inherited_profiles(profile):
    names = []
    pending = list(MOBILE_PROFILES)
    while pending:
        name = pending.pop()
        section = profile.get(name)
        if name in names or not isinstance(section, dict):
            continue
        names.append(name)
        if "inherits" in section:
            pending.append(section["inherits"])
    return names


def mobile_manifest_section(manifest_data, packages):
    closure_names = {pkg["name"] for pkg in packages}
    out = {}
    workspace = manifest_data.get("workspace")
    if isinstance(workspace, dict):
        ws_out = {}
        for field in ("resolver", "package", "lints"):
            if field in workspace:
                ws_out[field] = workspace[field]
        deps = workspace.get("dependencies")
        if isinstance(deps, dict):
            kept = {
                key: spec
                for key, spec in deps.items()
                if dep_entry_matches(key, spec, closure_names)
            }
            if kept:
                ws_out["dependencies"] = kept
        if ws_out:
            out["workspace"] = ws_out
    patch = manifest_data.get("patch")
    if isinstance(patch, dict):
        patch_out = {}
        for registry, entries in patch.items():
            if not isinstance(entries, dict):
                continue
            kept = {
                key: spec
                for key, spec in entries.items()
                if dep_entry_matches(key, spec, closure_names)
            }
            if kept:
                patch_out[registry] = kept
        if patch_out:
            out["patch"] = patch_out
    profile = manifest_data.get("profile")
    if isinstance(profile, dict):
        profile_out = {}
        for name in inherited_profiles(profile):
            section = profile[name]
            cleaned = {key: value for key, value in section.items() if key != "package"}
            pkg_overrides = section.get("package")
            if isinstance(pkg_overrides, dict):
                kept = {
                    pkg_name: cfg
                    for pkg_name, cfg in pkg_overrides.items()
                    if package_selector_matches(pkg_name, packages)
                }
                if kept:
                    cleaned["package"] = kept
            if cleaned:
                profile_out[name] = cleaned
        if profile_out:
            out["profile"] = profile_out
    return out


def compute_mobile_lock_hash(lock_text, manifest_text=None, toolchain_text=None, roots=MOBILE_ROOT_CRATES, use_fallback=False):
    packages, _ = closure_packages(parse_toml(lock_text, use_fallback=use_fallback), roots=roots)
    payload = {"packages": packages}
    if manifest_text is not None:
        payload["manifest"] = mobile_manifest_section(parse_toml(manifest_text, use_fallback=use_fallback), packages)
    if toolchain_text is not None:
        payload["toolchain"] = parse_toml(toolchain_text, use_fallback=use_fallback)
    encoded = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


def closure_crate_dirs(root, roots=MOBILE_ROOT_CRATES, use_fallback=False):
    root = Path(root)
    lock = parse_toml((root / "Cargo.lock").read_text(encoding="utf-8"), use_fallback=use_fallback)
    manifest = parse_toml((root / "Cargo.toml").read_text(encoding="utf-8"), use_fallback=use_fallback)
    packages, _ = closure_packages(lock, roots=roots)
    local = {pkg["name"] for pkg in packages if not pkg["source"]}
    dirs = {}
    for pattern in manifest.get("workspace", {}).get("members", ()):
        for member in sorted(root.glob(pattern)):
            crate_manifest = member / "Cargo.toml"
            if crate_manifest.is_file():
                crate = parse_toml(crate_manifest.read_text(encoding="utf-8"), use_fallback=use_fallback)
                dirs[crate["package"]["name"]] = member
    missing = sorted(local - dirs.keys())
    if missing:
        raise ValueError(f"mobile crates outside the workspace members: {', '.join(missing)}")
    return [dirs[name] for name in sorted(local)]


def compute_sources_hash(root, core_files, roots=MOBILE_ROOT_CRATES, use_fallback=False):
    root = Path(root)
    files = {name: root / name for name in core_files}
    for crate in closure_crate_dirs(root, roots=roots, use_fallback=use_fallback):
        for path in crate.rglob("*"):
            if path.is_file() and path.name != ".DS_Store" and path.relative_to(crate).parts[0] != "target":
                files[path.relative_to(root).as_posix()] = path
    digests = {
        name: hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else ""
        for name, path in files.items()
    }
    encoded = json.dumps(digests, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


def read_text_source(path_str, rev):
    if not path_str:
        return None
    if rev:
        return subprocess.check_output(["git", "show", f"{rev}:{path_str}"], stderr=subprocess.PIPE).decode("utf-8")
    return Path(path_str).read_text(encoding="utf-8")


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--lock", default="Cargo.lock")
    parser.add_argument("--manifest", default="Cargo.toml")
    parser.add_argument("--toolchain", default="rust-toolchain.toml")
    parser.add_argument("--rev", default="")
    parser.add_argument("--roots", default="")
    sources = parser.add_mutually_exclusive_group()
    sources.add_argument("--android-sources", action="store_const", dest="core_files", const=ANDROID_CORE_FILES)
    sources.add_argument("--ios-sources", action="store_const", dest="core_files", const=IOS_CORE_FILES)
    args = parser.parse_args(argv)
    roots = tuple(name.strip() for name in args.roots.split(",") if name.strip()) if args.roots else MOBILE_ROOT_CRATES
    if args.core_files:
        if args.rev:
            parser.error("--android-sources and --ios-sources hash the working tree, so they can't take --rev")
        print(compute_sources_hash(Path.cwd(), args.core_files, roots=roots))
        return 0
    lock_text = read_text_source(args.lock, args.rev)
    manifest_text = read_text_source(args.manifest, args.rev) if args.manifest else None
    toolchain_text = read_text_source(args.toolchain, args.rev) if args.toolchain else None
    print(compute_mobile_lock_hash(lock_text, manifest_text=manifest_text, toolchain_text=toolchain_text, roots=roots))
    return 0


if __name__ == "__main__":
    sys.exit(main())
