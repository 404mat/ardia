import assert from "node:assert/strict";
import { test } from "node:test";
import { withCleanup } from "../../lib/instance.mjs";
import { ledger, observeHelpers, record } from "./byte-ledger.mjs";

const window = { start: 500, end: 2000 };
const active = new Map([[42, { last: 1000, until: Infinity }]]);

test("counts Apple tcpdump IPv4 and IPv6 IP lengths inside the capture window", () => {
  const rows = new Map();
  record(rows, "0.500000 (proc 42, out) IP (tos 0x0, length 28, options (NOP,NOP))", window);
  record(rows, "1.100000 (proc 42, eproc 42, in) IP6 (hlim 64, next-header TCP (6) payload length: 20)", window);
  record(rows, "1.200000 (proc 42, in) IP6 (hlim 64, next-header none (59) payload length: 0)", window);
  record(rows, "2.000000 (proc 42, out) IP (tos 0x0, length 80)", window);
  assert.deepEqual(ledger(rows, 4, active).total, { sent: 28, received: 100, packets: 3 });
  record(rows, "1.300000 (proc 42) IP (tos 0x0, length 60)", window);
  record(rows, "1.400000 (proc 42, out) IP bad-len 0", window);
  assert.throws(() => ledger(rows, 4, active), /Could not read 2 attributed IP packet headers/);
});

test("keeps bytes from before a helper PID was observed in another process", () => {
  const helpers = new Map();
  const app = { pid: 4, parent: 1, args: "/scratch/ardia --data-dir=/tmp/profile" };
  const chromium = { pid: 42, parent: 4, args: "/scratch/framework/helper" };
  observeHelpers([app, chromium], app.args, "/scratch/framework/", helpers, 1000);
  const rows = new Map();
  record(rows, "0.900000 (proc 42, out) IP (tos 0x0, length 64)", window);
  record(rows, "0.950000 (proc 42, in) IP (tos 0x0, length 60)", window);
  observeHelpers([app, { pid: 42, parent: 1, args: "/some/other/program" }], app.args, "/scratch/framework/", helpers, 1250);
  assert.deepEqual(ledger(rows, 4, helpers).total, { sent: 64, received: 60, packets: 2 });
  record(rows, "1.100000 (proc 42, out) IP (tos 0x0, length 52)", window);
  assert.throws(() => ledger(rows, 4, helpers), /Packet ownership changed/);
});

test("rejects an online run that saw only outbound traffic", () => {
  const rows = new Map();
  record(rows, "0.900000 (proc 42, out) IP (tos 0x0, length 64)", window);
  assert.throws(() => ledger(rows, 4, active), /No bidirectional Chromium traffic/);
});

test("reports the benchmark error when capture cleanup also fails", async () => {
  const launch = new Error("app did not start");
  const stop = new Error("tcpdump dropped packets");
  await assert.rejects(withCleanup(async () => { throw launch; }, async () => { throw stop; }), (error) => {
    assert.deepEqual(error.errors, [launch, stop]);
    assert.match(error.message, /^app did not start\nCleanup failed: tcpdump dropped packets$/);
    return true;
  });
});
