import assert from "node:assert/strict";
import { test } from "node:test";
import { quoted, read } from "../../../scripts/lib/gpui-source.mjs";

const SHARED = "test-features";
const FOCUSED = ["app", "ui", "state"];

const onMac = (target) => {
  let value = target.replace(/^'?cfg\(|\)'?$/g, "").replace(/(\w+)(?:\s*=\s*"([^"]*)")?(?!\s*\(|\w)/g, (_, key, wanted) => {
    const mac = { target_os: "macos", target_family: "unix", target_vendor: "apple", target_arch: "aarch64" };
    return key === "unix" || (key in mac && mac[key] === wanted) ? "1" : "0";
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

const readWorkspace = (manifests, workspace) => {
  const inherited = new Map(entries(workspace).filter(({ table }) => table === "workspace.dependencies").map((entry) => [entry.name, request(entry, new Map())]));
  return new Map(manifests.map((manifest) => {
    const all = entries(manifest);
    const name = quoted(all.find((entry) => entry.table === "package" && entry.name === "name").value)[0];
    return [name, all.flatMap((entry) => {
      const [, target, kind] = entry.table.match(/^(?:target\.(.+)\.)?((?:dev-)?dependencies)$/) ?? [];
      return kind && (!target || onMac(target)) ? [{ dev: kind === "dev-dependencies", ...request(entry, inherited) }] : [];
    })];
  }));
};

const unmatched = (crates, focused, checked = [...crates.keys()]) => {
  const roots = [focused, SHARED];
  const selected = new Set();
  const built = (crate) => crates.get(crate).filter(({ dev, optional }) => !optional && (!dev || roots.includes(crate)));
  for (const left = [...roots]; left.length;) {
    const crate = left.pop();
    if (selected.has(crate)) continue;
    selected.add(crate);
    left.push(...built(crate).map(({ name }) => name).filter((name) => crates.has(name)));
  }
  const asked = new Map();
  for (const { key, features } of [...selected].flatMap(built)) asked.set(key, new Set([...(asked.get(key) ?? []), ...features]));
  return checked.flatMap((crate) => crates.get(crate)
    .filter(({ name, key, optional }) => !optional && !crates.has(name) && asked.has(key))
    .map(({ key, features }) => ({ key, more: features.filter((feature) => !asked.get(key).has(feature)) }))
    .filter(({ more }) => more.length)
    .map(({ key, more }) => `${focused}: ${crate} also builds ${key} with ${more.join(", ")}`));
};

const inThisWorkspace = (readManifest = read) => {
  const workspace = read("Cargo.toml");
  const members = quoted(workspace.match(/^members = \[([^\]]*)\]/m)[1]);
  const crates = readWorkspace(members.map((path) => readManifest(`${path}/Cargo.toml`)), workspace);
  const ours = [...crates.keys()].filter((_, index) => members[index].startsWith("crates/"));
  for (const crate of [...FOCUSED, SHARED]) assert.ok(crates.get(crate)?.length, `${crate} moved: point this check at it`);
  return FOCUSED.flatMap((crate) => unmatched(crates, crate, ours));
};

test("test-features asks for every feature an unselected crate turns on in an outside crate, so a focused build reuses the warm snapshot (#20214)", () => {
  assert.deepEqual(inThisWorkspace(), [], "add the features to the crate's entry in the dev-dependencies of crates/test-features/Cargo.toml, with every other feature `cargo tree --workspace` shows for it");
});

test("a feature hotpatch adds to syn is found although test-features already names syn", () => {
  const changed = (path) => {
    if (path !== "crates/hotpatch/Cargo.toml") return read(path);
    const manifest = read(path).replace(/^(syn = .*features = \[)/m, '$1"visit-mut", ');
    assert.notEqual(manifest, read(path), "hotpatch still asks for syn");
    return manifest;
  };
  assert.deepEqual(inThisWorkspace(changed), FOCUSED.map((crate) => `${crate}: hotpatch also builds syn 2 with visit-mut`));
});

test("the focused build check finds a feature only an unselected crate turns on, and accepts one test-features asks for", () => {
  const workspace = '[workspace.dependencies]\nserde = { version = "1", features = ["derive"] }\n';
  const manifest = (name, body = "") => `[package]\nname = "${name}"\n${body}`;
  const found = (app, other, shared = "") => unmatched(readWorkspace([manifest("app", app), manifest("other", other), manifest(SHARED, shared)], workspace), "app");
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
  assert.deepEqual(found(slim, printing.replace('"2.0.4"', '"3"')), [], "another major version is another crate");
  assert.deepEqual(found("", printing), [], "a crate the focused build never compiles");
});
