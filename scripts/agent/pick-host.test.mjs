import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const pickHost = join(dirname(fileURLToPath(import.meta.url)), "pick-host");
const scratch = mkdtempSync(join(tmpdir(), "pick-host-test-"));
test.after(() => rmSync(scratch, { recursive: true, force: true }));

const stubs = join(scratch, "bin");
mkdirSync(stubs);
writeFileSync(
  join(stubs, "ssh"),
  `#!/bin/bash
if [[ $1 == -G ]]; then echo "hostname 192.0.2.250"; exit 0; fi
sleep 0.5
printf '10:00  up 1 day, 2 users, load averages: 1.00 1.00 1.00\\n/dev/disk3s5 1000 500 400 50%% /\\n10\\nNow drawing from AC Power\\n'
`,
);
chmodSync(join(stubs, "ssh"), 0o755);
writeFileSync(join(stubs, "timeout"), "#!/bin/bash\nshift\nexec \"$@\"\n");
chmodSync(join(stubs, "timeout"), 0o755);

const run = (reservations) =>
  new Promise((resolve) => {
    const child = spawn(pickHost, [], { env: { ...process.env, PATH: `${stubs}:${process.env.PATH}`, PICK_HOSTS: "h1 h2", PICK_HOST_RESERVATIONS: reservations } });
    let out = "";
    child.stdout.on("data", (chunk) => (out += chunk));
    child.on("close", (status) => resolve({ status, host: out.trim() }));
  });

test("two callers started together on one Mac reserve different hosts", async () => {
  const reservations = join(scratch, "reservations");
  const picks = await Promise.all([run(reservations), run(reservations)]);
  assert.deepEqual(picks.map((p) => p.status), [0, 0]);
  assert.deepEqual(picks.map((p) => p.host).sort(), ["h1", "h2"]);
  assert.deepEqual(readFileSync(reservations, "utf8").trim().split("\n").map((line) => line.split(" ")[0]).sort(), ["h1", "h2"]);
});
