import assert from "node:assert/strict";
import { spawnSync, spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const portOf = (server) =>
  new Promise((resolve, reject) => {
    let stderr = "";
    server.stderr.on("data", (d) => (stderr += d));
    server.stdout.once("data", (d) => resolve(String(d).trim()));
    server.once("exit", (code) => reject(new Error(`the test server exited (${code}) before it listened: ${stderr}`)));
  });

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const smoke = join(root, ".claude/skills/release/scripts/gpui-smoke.sh");
const onMac = process.platform === "darwin";
const dir = mkdtempSync(join(tmpdir(), "gpui-smoke-test-"));
let ed25519 = "";
let publicKey = "";
let keyFile = "";

function prepare() {
  if (ed25519) return;
  ed25519 = join(dir, "ed25519");
  const built = spawnSync("swiftc", ["-O", join(root, ".claude/skills/release/scripts/ed25519.swift"), "-o", ed25519]);
  assert.equal(built.status, 0, String(built.stderr));
  keyFile = join(dir, "key");
  publicKey = spawnSync(ed25519, ["generate", keyFile], { encoding: "utf8" }).stdout.trim();
}

function appZip(name, extra) {
  const app = join(dir, name, "Ardia.app", "Contents");
  mkdirSync(app, { recursive: true });
  const keys = { CFBundleIdentifier: "com.ardia.browser", CFBundleVersion: "141", CFBundleShortVersionString: "0.2.49", SUPublicEDKey: publicKey, ...extra };
  writeFileSync(join(app, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>${Object.entries(keys).map(([k, v]) => `<key>${k}</key><string>${v}</string>`).join("")}</dict></plist>`);
  const zip = join(dir, `${name}.zip`);
  assert.equal(spawnSync("ditto", ["-c", "-k", "--keepParent", join(dir, name, "Ardia.app"), zip]).status, 0);
  return zip;
}

function release(version, kind) {
  const dist = join(dir, `dist-${version}-${kind}`);
  mkdirSync(dist, { recursive: true });
  const zip = appZip(`new-${version}-${kind}`, { CFBundleShortVersionString: version, CFBundleVersion: "150", ...(kind === "gpui" ? { ArdiaMacApp: "gpui" } : {}) });
  spawnSync("cp", [zip, join(dist, `Ardia-${version}.zip`)]);
  writeFileSync(join(dist, "appcast.xml"), `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>150</sparkle:version><sparkle:shortVersionString>${version}</sparkle:shortVersionString><sparkle:channel>nightly</sparkle:channel><enclosure url="https://example.invalid/x.zip"/></item></channel></rss>`);
  return dist;
}

const run = (dist, version, feed) => spawnSync("bash", [smoke, dist, version], { encoding: "utf8", env: { ...process.env, GPUI_SMOKE_FEED: feed }, timeout: 120_000 });

test("a React Native release skips when the feed has no nightly yet; a GPUI release fails", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = join(dir, "stable-only.xml");
  writeFileSync(feed, `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>141</sparkle:version><sparkle:shortVersionString>0.2.49</sparkle:shortVersionString><enclosure url="file:///nonexistent.zip" length="1" sparkle:edSignature="x"/></item></channel></rss>`);
  const native = run(release("0.2.50", "react-native"), "0.2.50", `file://${feed}`);
  assert.equal(native.status, 0, native.stdout + native.stderr);
  assert.match(native.stdout, /SKIP {2}no published nightly/);
  const gpui = run(release("0.2.50-nightly.1", "gpui"), "0.2.50-nightly.1", `file://${feed}`);
  assert.notEqual(gpui.status, 0);
  assert.match(gpui.stderr, /no nightly to check the GPUI app against/);
});

test("a feed that isn't there yet skips a React Native release; a server error fails it", { skip: !onMac && "needs a Mac" }, async () => {
  prepare();
  const server = spawn("python3", ["-I", "-u", "-c", `
import http.server
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(404 if self.path.startswith("/missing") else 500)
        self.end_headers()
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
`]);
  const port = await portOf(server);
  try {
    const dist = release("0.2.51", "react-native");
    const missing = await new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.51"], { env: { ...process.env, GPUI_SMOKE_FEED: `http://127.0.0.1:${port}/missing.xml` } });
      let stdout = "";
      child.stdout.on("data", (d) => (stdout += d));
      child.on("close", (status) => resolve({ status, stdout }));
    });
    assert.equal(missing.status, 0, missing.stdout);
    assert.match(missing.stdout, /SKIP {2}no published appcast yet/);
    const broken = await new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.51"], { env: { ...process.env, GPUI_SMOKE_FEED: `http://127.0.0.1:${port}/broken.xml` } });
      let stderr = "";
      child.stderr.on("data", (d) => (stderr += d));
      child.on("close", (status) => resolve({ status, stderr }));
    });
    assert.notEqual(broken.status, 0);
    assert.match(broken.stderr, /HTTP 500/);
  } finally {
    server.kill();
  }
});

test("the nightly's own zip is used even when its item lists the deltas first", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const nightly = appZip("published-nightly", { CFBundleShortVersionString: "0.2.49-nightly.1", CFBundleVersion: "140" });
  const signature = spawnSync(ed25519, ["sign", nightly, keyFile], { encoding: "utf8" }).stdout.trim();
  const feed = join(dir, "deltas-first.xml");
  writeFileSync(feed, `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>140</sparkle:version><sparkle:shortVersionString>0.2.49-nightly.1</sparkle:shortVersionString><sparkle:channel>nightly</sparkle:channel>
<sparkle:deltas><enclosure url="file:///nonexistent.delta" sparkle:deltaFrom="139" length="5" sparkle:edSignature="AAAA"/></sparkle:deltas>
<enclosure url="file://${nightly}" length="${statSync(nightly).size}" sparkle:edSignature="${signature}"/></item></channel></rss>`);
  const result = run(release("0.2.50", "react-native"), "0.2.50", `file://${feed}`);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest nightly: 0\.2\.49-nightly\.1 \(build 140\), the react-native app/);
  assert.match(result.stdout, /SKIP {2}neither this release nor the newest nightly is the GPUI app/);
});

test("a feed that answers 200 with something other than an appcast, or is cut short, fails instead of skipping", { skip: !onMac && "needs a Mac" }, async () => {
  prepare();
  const server = spawn("python3", ["-I", "-u", "-c", `
import http.server
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        if self.path.startswith("/html"):
            body = b"<!doctype html><html><body>Sign in to continue</body></html>"
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(200)
            self.send_header("Content-Length", "4000")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(b"<rss><channel><item><sparkle:version>141</sparkle:version>")
            self.wfile.flush()
            self.close_connection = True
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
`]);
  const port = await portOf(server);
  const smokeWith = (feed) =>
    new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.52"], { env: { ...process.env, GPUI_SMOKE_FEED: feed } });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (d) => (stdout += d));
      child.stderr.on("data", (d) => (stderr += d));
      child.on("close", (status) => resolve({ status, stdout, stderr }));
    });
  const dist = release("0.2.52", "react-native");
  try {
    const html = await smokeWith(`http://127.0.0.1:${port}/html.xml`);
    assert.notEqual(html.status, 0, html.stdout);
    assert.doesNotMatch(html.stdout, /SKIP/);
    assert.match(html.stderr, /isn't an appcast/);
    const cut = await smokeWith(`http://127.0.0.1:${port}/cut.xml`);
    assert.notEqual(cut.status, 0, cut.stdout);
    assert.doesNotMatch(cut.stdout, /SKIP/);
    assert.match(cut.stderr, /couldn't fetch the published appcast/);
  } finally {
    server.kill();
  }
});

test("a 404 whose transfer was cut short fails instead of skipping", { skip: !onMac && "needs a Mac" }, async () => {
  prepare();
  const server = spawn("python3", ["-I", "-u", "-c", `
import http.server
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        self.send_response(404)
        self.send_header("Content-Length", "4000")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(b"Not Fo")
        self.wfile.flush()
        self.close_connection = True
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
`]);
  const port = await portOf(server);
  try {
    const dist = release("0.2.53", "react-native");
    const result = await new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.53"], { env: { ...process.env, GPUI_SMOKE_FEED: `http://127.0.0.1:${port}/appcast.xml` } });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (d) => (stdout += d));
      child.stderr.on("data", (d) => (stderr += d));
      child.on("close", (status) => resolve({ status, stdout, stderr }));
    });
    assert.notEqual(result.status, 0, result.stdout);
    assert.doesNotMatch(result.stdout, /SKIP/);
    assert.match(result.stderr, /curl exit 18/);
  } finally {
    server.kill();
  }
});

test("a nightly is found whatever prefix the appcast binds Sparkle's namespace to", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const nightly = appZip("prefixed-nightly", { CFBundleShortVersionString: "0.2.49-nightly.2", CFBundleVersion: "142" });
  const signature = spawnSync(ed25519, ["sign", nightly, keyFile], { encoding: "utf8" }).stdout.trim();
  const feed = join(dir, "prefixed.xml");
  writeFileSync(feed, `<rss xmlns:sp="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sp:version>142</sp:version><sp:shortVersionString>0.2.49-nightly.2</sp:shortVersionString><sp:channel>nightly</sp:channel>
<enclosure url="file://${nightly}" length="${statSync(nightly).size}" sp:edSignature="${signature}"/></item></channel></rss>`);
  const result = run(release("0.2.54", "react-native"), "0.2.54", `file://${feed}`);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest nightly: 0\.2\.49-nightly\.2 \(build 142\)/);
});
