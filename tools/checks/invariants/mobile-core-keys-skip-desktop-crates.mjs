import assert from "node:assert/strict";
import { globSync } from "node:fs";
import { test } from "node:test";
import { requirePackage } from "../../../scripts/lib/packages.cjs";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";

const { parse } = requirePackage("yaml");
const CORE = /mobile-core-(?:xcframework|android-prebuilt)|ArdiaMobileFFI\.xcframework|mobile\/core\/android\/core(?![\w.])/;
const EVERY_CRATE = /hashFiles\([^)]*'(?:\.\/)?(?:crates(?:\/?'|\/\*)|\*)/;

const stepLists = (source) => {
  const { jobs, runs } = parse(source, { merge: true });
  return [...Object.values(jobs ?? {}), ...(runs ? [runs] : [])].map(({ steps }) => steps ?? []);
};
const coreCaches = (steps) => steps.filter((step) => step.uses?.startsWith("actions/cache") && CORE.test(JSON.stringify(step.with)));
const offenders = (source) => stepLists(source).flatMap((steps) => coreCaches(steps).filter((cache) => {
  const named = new Set([cache]);
  for (const step of named) for (const [, id] of JSON.stringify(step).matchAll(/steps\.([\w-]+)\.outputs/g)) for (const other of steps) if (other.id === id) named.add(other);
  return [...named].some((step) => EVERY_CRATE.test(JSON.stringify(step)));
}).map((cache) => cache.with.key));

test("no mobile core cache key hashes every crate, which rebuilds the core after a desktop-only edit (#20362, #20364)", () => {
  const files = globSync([".github/workflows/*.yml", ".github/actions/**/*.yml"], { cwd: root });
  const caches = files.flatMap((file) => stepLists(read(file)).flatMap(coreCaches));
  for (const prefix of ["xcframework-sim-", "xcframework-ios-", "android-prebuilt-arm64-mobile-", "android-prebuilt-arm64-x86_64-"])
    assert.ok(caches.some(({ with: { key } }) => key.startsWith(`mobile-core-${prefix}`)), `the ${prefix} cache moved: point this check at it`);
  assert.deepEqual(files.flatMap((file) => offenders(read(file)).map((key) => `${file}: ${key}`)), [], "hash the core's sources with scripts/ci/mobile-lock-hash.py --ios-sources or --android-sources");
});

test("the mobile core key rule finds every crate hashed in the key or in a step it reads, and leaves other caches alone", () => {
  const job = (key, { path = "mobile/core/android/core", env = "" } = {}) =>
    `jobs:\n  a:\n    steps:\n      - id: sources\n        run: echo\n        env:\n          ALL: "${env}"\n      - uses: actions/cache/restore@abc\n        with:\n          path: ${path}\n          key: ${key}\n`;
  for (const pattern of ["crates/**", "crates/*/src/**", "crates", "**/*.rs", "./crates/**"]) {
    const hash = `\${{ hashFiles('Cargo.toml', '${pattern}') }}`;
    assert.equal(offenders(job(`core-${hash}`)).length, 1, pattern);
    assert.equal(offenders(job(`mobile-core-xcframework-ios-${hash}`, { path: "out" })).length, 1, pattern);
    assert.equal(offenders(job("core-${{ steps.sources.outputs.hash }}", { env: hash })).length, 1, pattern);
    assert.equal(offenders(job("core-v1", { env: hash })).length, 0, "a step the key doesn't read");
    assert.equal(offenders(job(`desktop-${hash}`, { path: "target" })).length, 0, "another cache");
  }
  for (const pattern of ["crates/mobile/**", "crates/app/resources/ubo.sh", "Cargo.lock"]) assert.equal(offenders(job(`core-\${{ hashFiles('${pattern}') }}`)).length, 0, pattern);
  assert.equal(offenders(`runs:\n  steps:\n    - uses: actions/cache/save@abc\n      with:\n        path: mobile/core/ArdiaMobileFFI.xcframework\n        key: core-\${{ hashFiles('crates/**') }}\n`).length, 1, "a composite action");
});
