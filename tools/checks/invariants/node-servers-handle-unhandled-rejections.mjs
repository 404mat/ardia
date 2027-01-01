import assert from "node:assert/strict";
import { test } from "node:test";
import { files, readCode } from "../../../scripts/lib/gpui-source.mjs";

const NODE_HTTP_IMPORT = /(?:\bfrom\s+|require\s*\(\s*)["'](?:node:)?https?["']/;
const SRVX_IMPORT = /(?:\bfrom\s+|require\s*\(\s*)["']srvx["']/;
const UNHANDLED_REJECTION = /\bprocess\s*\.\s*(?:on|addListener)\s*\(\s*["']unhandledRejection["']/;
const SKIP_PATH = /(?:^|\/)(?:test|tests|scripts|dist|build)\/|\.test\.[cm]?[jt]sx?$/;

const isNodeHttpServer = (source) =>
  (NODE_HTTP_IMPORT.test(source) && /\bcreateServer\s*\(/.test(source) && /\.listen\s*\(/.test(source)) ||
  (SRVX_IMPORT.test(source) && /\bserve\s*\(/.test(source));

const missingGuard = (source) => isNodeHttpServer(source) && !UNHANDLED_REJECTION.test(source);

test("every Node HTTP server under apps/ registers an unhandledRejection guard (#20470)", () => {
  assert.equal(missingGuard('import { createServer } from "node:http";\ncreateServer(h).listen(8080);'), true);
  assert.equal(missingGuard('import { serve } from "srvx";\nserve({ fetch });'), true);
  assert.equal(missingGuard('import { createServer } from "node:http";\nprocess.on("unhandledRejection", () => {});\ncreateServer(h).listen(8080);'), false);
  assert.equal(missingGuard('import { serve } from "srvx";\nprocess.addListener("unhandledRejection", () => {});\nserve({ fetch });'), false);
  assert.equal(missingGuard('import type { ServerRequest } from "srvx";\nexport const ok = (r: ServerRequest) => r;'), false);

  const candidates = files("apps", (path) => /\.[cm]?[jt]s$/.test(path) && !SKIP_PATH.test(path));
  const servers = candidates.filter((path) => isNodeHttpServer(readCode(path)));
  for (const required of ["apps/site/server/server.mjs", "apps/dashboard/server.mjs", "apps/vault/src/server.ts"]) {
    assert.ok(servers.includes(required), `expected server scan to include ${required}`);
  }
  const missing = servers.filter((path) => missingGuard(readCode(path)));
  assert.deepEqual(
    missing,
    ["apps/bot/src/index.ts"],
    'Node HTTP servers under apps/ must register process.on("unhandledRejection", ...) so unexpected async errors do not crash the process (remaining sibling: #20471)',
  );
});
