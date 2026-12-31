import assert from "node:assert/strict";
import { test } from "node:test";
import { quoted, read } from "../../../scripts/lib/gpui-source.mjs";

const SHARED = "test-features";
const FOCUSED = ["app", "ui", "state"];

const PLATFORMS = [
  { platform: "macOS", asks: [], facts: { target_os: "macos", target_family: "unix", target_vendor: "apple", target_arch: "aarch64" } },
  { platform: "Windows", asks: ["harnesses"], facts: { target_os: "windows", target_family: "windows", target_vendor: "pc", target_env: "msvc", target_arch: "x86_64" } },
];

const builtOn = (target, facts) => {
  let value = target.replace(/^'?cfg\(|\)'?$/g, "").replace(/(\w+)(?:\s*=\s*"([^"]*)")?(?!\s*\(|\w)/g, (_, key, wanted) => {
    return key === facts.target_family || (key in facts && facts[key] === wanted) ? "1" : "0";
  });
  for (let before; before !== value;) {
    before = value;
    value = value.replace(/(any|all|not)\(([01,\s]*)\)/g, (_, rule, args) => {
      const values = args.match(/[01]/g) ?? [];
      return Number(rule === "any" ? values.includes("1") : rule === "all" ? !values.includes("0") : values[0] === "0");
    });
  }
  assert.match(value, /^[01]$/, `cannot read the target ${target}`);
  return value === "1";
};

const entries = (manifest) => {
  let table = "";
  return manifest.replace(/\[\s*\n[^\]]*\]/g, (list) => list.replace(/\n/g, " ")).split("\n").flatMap((line) => {
    const header = line.match(/^\[+(.+?)\]+\s*$/);
    if (header) table = header[1];
    const [, name, inherited, value] = (!header && line.match(/^([\w-]+)(\.workspace)?\s*=\s*(.+)$/)) || [];
    return name ? [{ table, name, value: inherited ? "{ workspace = true }" : value }] : [];
  });
};

const request = ({ name, value }, inherited) => {
  const from = /\bworkspace\s*=\s*true/.test(value) ? inherited.get(name) ?? assert.fail(`${name} is not a workspace dependency`) : null;
  const version = (value.match(/\bversion\s*=\s*"[=^]?([^"]+)"/) ?? value.match(/^"[=^]?([^"]+)"/))?.[1].split(".") ?? ["git"];
  const defaults = /default-features\s*=\s*true/.test(value) || (from ? from.features.includes("default") : !/default-features\s*=\s*false/.test(value));
  const features = [...quoted(value.match(/\bfeatures\s*=\s*\[([^\]]*)\]/)?.[1] ?? ""), ...(from?.features ?? []).filter((feature) => feature !== "default"), ...(defaults ? ["default"] : [])];
  const line = version[0] === "0" ? version.slice(0, 2).join(".") : version[0];
  return { name, key: from?.key ?? `${name} ${line}`, features, optional: /\boptional\s*=\s*true/.test(value) };
};

const readWorkspace = (manifests, workspace, { facts, asks } = PLATFORMS[0]) => {
  const inherited = new Map(entries(workspace).filter(({ table }) => table === "workspace.dependencies").map((entry) => [entry.name, request(entry, new Map())]));
  return new Map(manifests.map((manifest) => {
    const all = entries(manifest);
    const name = quoted(all.find((entry) => entry.table === "package" && entry.name === "name").value)[0];
    const features = new Map(all.filter(({ table }) => table === "features").map((entry) => [entry.name, quoted(entry.value)]));
    const turnedOn = name === SHARED ? asks.flatMap((feature) => features.get(feature) ?? assert.fail(`${SHARED} has no ${feature} feature`)) : [];
    const uses = all.flatMap((entry) => {
      const [, target, kind] = entry.table.match(/^(?:target\.(.+)\.)?((?:dev-)?dependencies)$/) ?? [];
      if (!kind || (target && !builtOn(target, facts))) return [];
      const use = request(entry, inherited);
      return [{ ...use, dev: kind === "dev-dependencies", optional: use.optional && !turnedOn.includes(`dep:${use.name}`) }];
    });
    return [name, { uses, hasDefault: features.has("default") }];
  }));
};

const unmatched = (crates, focused, checked = [...crates.keys()]) => {
  const roots = [focused, SHARED];
  const selected = new Set();
  const built = (crate) => crates.get(crate).uses.filter(({ dev, optional }) => !optional && (!dev || roots.includes(crate)));
  for (const left = [...roots]; left.length;) {
    const crate = left.pop();
    if (selected.has(crate)) continue;
    selected.add(crate);
    left.push(...built(crate).map(({ name }) => name).filter((name) => crates.has(name)));
  }
  const asked = new Map();
  const defaults = new Set(roots);
  for (const { name, key, features } of [...selected].flatMap(built)) {
    asked.set(key, new Set([...(asked.get(key) ?? []), ...features]));
    if (features.includes("default")) defaults.add(name);
  }
  const ours = checked.filter((crate) => selected.has(crate) && crates.get(crate).hasDefault && !defaults.has(crate))
    .map((crate) => `${focused}: the workspace also builds ${crate} with default`);
  return [...ours, ...checked.flatMap((crate) => crates.get(crate).uses
    .filter(({ name, key, optional }) => !optional && !crates.has(name) && asked.has(key))
    .map(({ key, features }) => ({ key, more: features.filter((feature) => !asked.get(key).has(feature)) }))
    .filter(({ more }) => more.length)
    .map(({ key, more }) => `${focused}: ${crate} also builds ${key} with ${more.join(", ")}`))];
};

const inThisWorkspace = (readManifest = read) => {
  const workspace = read("Cargo.toml");
  const members = quoted(workspace.match(/^members = \[([^\]]*)\]/m)[1]);
  const manifests = members.map((path) => readManifest(`${path}/Cargo.toml`));
  return PLATFORMS.flatMap((platform) => {
    const crates = readWorkspace(manifests, workspace, platform);
    const ours = [...crates.keys()].filter((_, index) => members[index].startsWith("crates/"));
    for (const crate of [...FOCUSED, SHARED]) assert.ok(crates.get(crate)?.uses.length, `${crate} moved: point this check at it`);
    return FOCUSED.flatMap((crate) => unmatched(crates, crate, ours)).map((problem) => `${platform.platform}: ${problem}`);
  });
};

const changing = (file, from, to) => (path) => {
  if (path !== file) return read(path);
  const manifest = read(path).replace(from, to);
  assert.notEqual(manifest, read(path), `${file} still has ${from}`);
  return manifest;
};
const reported = (problem, platforms = PLATFORMS.map(({ platform }) => platform)) => platforms.flatMap((platform) => FOCUSED.map((crate) => `${platform}: ${crate}: ${problem}`));

test("test-features asks for every feature an unselected crate turns on, so a focused build on macOS or Windows reuses the workspace build (#20214, #20352)", () => {
  assert.deepEqual(inThisWorkspace(), [], "add the features to the crate's entry in the dev-dependencies of crates/test-features/Cargo.toml, with every other feature `cargo tree --workspace` shows for it");
});

test("a feature hotpatch adds to syn is found although test-features already names syn", () => {
  const changed = changing("crates/hotpatch/Cargo.toml", /^(syn = .*features = \[)/m, '$1"visit-mut", ');
  assert.deepEqual(inThisWorkspace(changed), reported("hotpatch also builds syn 2 with visit-mut", ["macOS"]));
});

test("a tokio feature only the phone's sync turns on is found on both platforms", () => {
  const changed = changing("crates/mobile-sync/Cargo.toml", /^(tokio = .*features = \[)("rt", "sync"\])/m, '$1"signal", $2');
  assert.deepEqual(inThisWorkspace(changed), reported("mobile-sync also builds tokio 1 with signal"));
});

test("a crate of ours that only the workspace builds with its default features is found on both platforms", () => {
  const changed = changing("crates/test-features/Cargo.toml", /^crypto = .*\n/m, "");
  assert.deepEqual(inThisWorkspace(changed), reported("the workspace also builds crypto with default"));
});

test("the focused build check finds a feature only an unselected crate turns on, and accepts one test-features asks for", () => {
  const workspace = '[workspace.dependencies]\nserde = { version = "1", features = ["derive"] }\n';
  const manifest = (name, body = "") => `[package]\nname = "${name}"\n${body}`;
  const found = (app, other, shared = "", platform = PLATFORMS[0]) => unmatched(readWorkspace([manifest("app", app), manifest("other", other), manifest(SHARED, shared)], workspace, platform), "app");
  const slim = '[dev-dependencies]\nsyn = { version = "2", default-features = false, features = ["full"] }\n';
  const printing = '[dependencies]\nsyn = { version = "2.0.4", default-features = false, features = [\n  "full",\n  "printing",\n] }\n';
  const problem = ["app: other also builds syn 2 with printing"];
  assert.deepEqual(found(slim, printing), problem);
  assert.deepEqual(found(slim, printing.replace("[dependencies]", "[target.'cfg(all(unix, not(target_os = \"linux\")))'.dependencies]")), problem);
  assert.deepEqual(found(slim, '[dependencies]\nsyn = "2"\n'), ["app: other also builds syn 2 with default"]);
  assert.deepEqual(found('[dependencies]\nserde = "1"\n', "[dependencies]\nserde.workspace = true\n"), ["app: other also builds serde 1 with derive"]);
  assert.deepEqual(found(slim, printing, '[dev-dependencies]\nsyn = { version = "2", features = ["printing"] }\n'), []);
  assert.deepEqual(found(slim, printing, '[dev-dependencies]\nsyn = { version = "2", features = ["visit"] }\n'), problem, "naming the crate without the feature is not enough");
  assert.deepEqual(found(`${slim}\n[dependencies]\nother = { path = "../other" }\n`, printing), [], "a crate the build selects adds its own features");
  assert.deepEqual(found(slim, printing.replace("[dependencies]", "[target.'cfg(windows)'.dependencies]")), []);
  const harnesses = (feature) => `[features]\nharnesses = [${feature}]\n[target.'cfg(windows)'.dependencies]\nsyn = { optional = true, version = "2", features = ["printing"] }\n`;
  assert.deepEqual(found(slim, printing.replace("[dependencies]", "[target.'cfg(windows)'.dependencies]"), harnesses(""), PLATFORMS[1]), problem);
  assert.deepEqual(found(slim, printing, harnesses('"dep:syn"'), PLATFORMS[1]), [], "Windows builds turn harnesses on, and with it the crates it names");
  assert.deepEqual(found(slim, printing.replace('"2.0.4"', '"3"')), [], "another major version is another crate");
  assert.deepEqual(found("", printing), [], "a crate the focused build never compiles");
});
