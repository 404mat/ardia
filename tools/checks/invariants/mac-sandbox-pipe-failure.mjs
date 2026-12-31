import assert from "node:assert/strict";
import { test } from "node:test";
import { read } from "../../../scripts/lib/gpui-source.mjs";

test("a Mac without free file descriptors fails one launch and keeps the network service sandboxed (#20227)", () => {
  const name = "chromium-mac-sandbox-pipe-failure.patch";
  assert.match(read("engine/patches/series"), new RegExp(`^chromium ${name} mac$`, "m"));
  const patch = read(`engine/patches/${name}`);
  assert.match(patch, /^-\s+logging::PFatal\("SeatbeltExecClient: pipe failed"\);$/m);
  const added = patch.split("\n").filter((line) => /^\+(?!\+\+ )/.test(line)).map((line) => line.slice(1)).join("\n");
  assert.match(added, /logging::PError\("SeatbeltExecClient: pipe failed"\);\s*pipe_\[0\] = pipe_\[1\] = -1;/, "a failed pipe is reported and left invalid");
  assert.doesNotMatch(added, /Fatal|\bFATAL\b|\bP?CHECK\b|\babort\b/, "nothing here may stop the browser");
  assert.match(added, /mach_ports_for_rendezvous[^]*\.Destroy\(\);/, "a refused launch frees the ports it collected");
  assert.match(added, /GetSwitchValueASCII\(switches::kUtilitySubType\) ==\s*network::mojom::NetworkService::Name_\) \{\s*static base::TimeTicks next_network_service_start;\s*const base::TimeDelta early =\s*next_network_service_start - base::TimeTicks::Now\(\);\s*if \(early\.is_positive\(\)\) \{\s*base::PlatformThread::Sleep\(early\);\s*\}\s*next_network_service_start = base::TimeTicks::Now\(\) \+ base::Seconds\(1\);/, "Chromium starts the network service again at once whenever it ends, sandboxed or not, so its starts need a limit");
  assert.match(added, /while \(!HasSpareFileDescriptors\(\)\) \{\s*if \(base::TimeTicks::Now\(\) - init_start_time_ > base::Seconds\(1\)\) \{[^}]*refused_without_descriptors_ = true;\s*return false;\s*\}\s*base::PlatformThread::Sleep/, "a launch waits before it is refused, and launches in a row share one second");
  assert.match(added, /if \(!process\.process\.IsValid\(\)\) \{\s*base::PlatformThread::Sleep\(base::Milliseconds\([1-9]\d*\)\)/, "a process that can't be started pauses the launcher");
  assert.match(patch, /^\+\s+if \(!HasSpareFileDescriptors\(\)\) \{\n\+\s+refused_without_descriptors_ = true;\n\+\s+return false;\n\+\s+\}\n\+?\s*\n\s+if \(can_cache_policy\)/m, "a policy built during a shortage is neither used nor cached");
  assert.ok(Number(added.match(/std::array<base::ScopedFD, (\d+)>/)?.[1]) >= 4, "a launch needs a pipe and what posix_spawn opens");
  assert.match(added, /if \(refused_without_descriptors_ \|\| !HasSpareFileDescriptors\(\)\) \{\s*launch_result = kHelperNeverStartedErrorCode;/);
  assert.match(added, /: kHelperNeverStartedErrorCode;/, "a process that never started isn't a sandbox problem");
  assert.match(added, /if \(info\.exit_code == content::kHelperNeverStartedErrorCode\) \{\s*return;/, "the network service keeps its sandbox");
});
