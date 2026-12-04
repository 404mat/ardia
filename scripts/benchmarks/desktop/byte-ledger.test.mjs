import assert from "node:assert/strict";
import { test } from "node:test";
import { withCleanup } from "../../lib/instance.mjs";
import { collectPacketRows, ledger, observeHelpers, record, requireOnlineCapture, summarizeNetLog } from "./byte-ledger.mjs";
import { mirrorEncoding, publicResponseHeaders } from "./byte-ledger/build-ledger-records.mjs";

const window = { start: 500, end: 2000 };
const active = new Map([[42, { last: 1000, until: Infinity }]]);

test("matches complete successful URLhaus bodies with a known encoding", () => {
  const classify = (status, ...headers) =>
    mirrorEncoding([{ status, bytes: 100, header: publicResponseHeaders(["content-length: 100", ...headers]) }]);

  assert.equal(classify(200), "identity");
  assert.equal(classify(200, "content-encoding: gzip"), "gzip");
  assert.equal(classify(200, "content-encoding: gzip, br"), "unclassified");
  assert.equal(classify(503, "content-encoding: gzip"), "unclassified");
});

test("joins Apple tcpdump lines and counts IPv4, IPv6 and port-53 bytes in the window", async () => {
  const rows = await collectPacketRows([
    "0.500000 (proc 42, out) IP (tos 0x0, length 28, options (NOP,NOP))",
    "    192.0.2.1.3000 > 198.51.100.1.443: Flags [S]",
    "1.100000 (proc 240, eproc 42, in) IP6 (hlim 64, next-header UDP (17) payload length: 20) 2001:db8::2.53 > 2001:db8::1.3000: UDP, length 12",
    "1.200000 (proc 42, in) IP6 (hlim 64, next-header none (59) payload length: 0)",
    "1.250000 (proc 42, out) IP6 (hlim 64, next-header HBH (0) payload length: 28) 2001:db8::1 > 2001:db8::2: HBH (padn) 3000 > 53: UDP, length 12",
    "5.499000 (proc 42, out) IP (tos 0x0, length 80) 192.0.2.1.3000 > 198.51.100.1.443: Flags [S]",
    "5.500000 (proc 42, in) IP (tos 0x0, length 40) 198.51.100.1.443 > 192.0.2.1.3000: Flags [.]",
    "5.600000 (proc 2, in) IP (tos 0x0, length 100)",
    "6.000000 (proc 42, out) IP (tos 0x0, length 90)",
  ], { start: window.start, end: 6000 });
  const result = ledger(rows, 4, active);
  assert.deepEqual(result.total, { sent: 176, received: 140, packets: 6 });
  assert.deepEqual(result.timeBuckets, [
    { offsetSeconds: 0, sent: 176, received: 100, packets: 5 },
    { offsetSeconds: 5, sent: 0, received: 40, packets: 1 },
  ]);
  assert.deepEqual(result.viaEffectivePid, { sent: 0, received: 60, packets: 1 });
  assert.deepEqual(result.dnsPort53, { sent: 68, received: 60, packets: 2, viaEffectivePid: result.viaEffectivePid });
  assert.deepEqual(result.peers, [
    { address: "2001:db8::2", sent: 68, received: 60, packets: 2 },
    { address: "198.51.100.1", sent: 108, received: 40, packets: 3 },
    { address: null, sent: 0, received: 40, packets: 1 },
  ]);
  record(rows, "1.300000 (proc 42) IP (tos 0x0, length 60)", window);
  record(rows, "1.400000 (proc 42, out) IP bad-len 0", window);
  assert.throws(() => ledger(rows, 4, active), /Could not read 2 attributed IP packet headers/);
});

test("rejects packets beyond a helper's last sample and PID reuse by the app or a helper", () => {
  const helpers = new Map();
  const otherPids = new Set();
  const app = { pid: 4, parent: 1, args: "/scratch/ardia --data-dir=/tmp/profile" };
  const chromium = { pid: 42, parent: 4, args: "/scratch/framework/helper" };
  observeHelpers([app, chromium], app.args, "/scratch/framework/", helpers, otherPids, 1000);
  const rows = new Map();
  record(rows, "0.900000 (proc 42, out) IP (tos 0x0, length 64)", window);
  record(rows, "0.950000 (proc 42, in) IP (tos 0x0, length 60)", window);
  observeHelpers([app], app.args, "/scratch/framework/", helpers, otherPids, 1250);
  assert.deepEqual(ledger(rows, 4, helpers).total, { sent: 64, received: 60, packets: 2 });
  record(rows, "1.100000 (proc 42, out) IP (tos 0x0, length 52)", window);
  assert.throws(() => ledger(rows, 4, helpers), /after the last verified process sample/);

  const unrelated = { pid: 77, parent: 1, args: "/some/unrelated/process" };
  observeHelpers([app, unrelated], app.args, "/scratch/framework/", helpers, otherPids, 1300);
  assert.throws(() => observeHelpers([app, { ...chromium, pid: 77 }], app.args,
    "/scratch/framework/", helpers, otherPids, 1400), /Helper PID 77 was observed on another process/);
  assert.throws(() => observeHelpers([{ ...app, pid: 77 }], app.args,
    "/scratch/framework/", helpers, otherPids, 1400), /App PID 77 was observed on another process/);
});

test("rejects captures that saw only a packet or a handshake", () => {
  const rows = new Map();
  record(rows, "0.900000 (proc 42, out) IP (tos 0x0, length 64)", window);
  const traffic = () => ledger(rows, 4, active).processes.chromiumHelpers;
  assert.throws(() => requireOnlineCapture(traffic()), /at least 1 KiB/);
  record(rows, "0.950000 (proc 42, in) IP (tos 0x0, length 60)", window);
  assert.throws(() => requireOnlineCapture(traffic()), /at least 1 KiB/);
  assert.doesNotThrow(() => requireOnlineCapture({ sent: 1024, received: 1024 }));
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

test("attributes in-window NetLog reads after a redirect to the new host", () => {
  const initiator = "chrome-extension://fixture";
  const event = (type, time, params) => ({ type, time: String(time), params, source: { id: 13 } });
  const log = {
    constants: { timeTickOffset: "1000", logEventTypes: { URL_REQUEST_START_JOB: 1, URL_REQUEST_JOB_BYTES_READ: 2 } },
    events: [event(1, 10, { url: "https://before.example/", initiator }),
      event(2, 20, { byte_count: 250 }), event(1, 30, { url: "https://after.example/", initiator }),
      event(1, 32, { url: "https://bad.example:65536/", initiator }),
      event(2, 33, { byte_count: 8192 }), event(1, 35, { url: "https://after.example/", initiator }),
      event(2, 40, { byte_count: 1024 }), event(2, 50, { byte_count: 512 })],
  };
  assert.deepEqual(summarizeNetLog(log, 1021, 1050), [{ hostname: "after.example", initiator, received: 1024 }]);
});
