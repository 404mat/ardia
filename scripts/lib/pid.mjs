import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";

export function signalState(target, signal = (to, sig) => process.kill(to, sig)) {
  try {
    signal(target, 0);
    return "running";
  } catch (error) {
    return error?.code === "EPERM" ? "unsignalable" : "gone";
  }
}

const validPid = (pid) => Number.isSafeInteger(pid) && pid > 0 && pid <= 0x7fffffff;

export const isAlive = (pid) => validPid(pid) && signalState(pid) !== "gone";

let procHidesProcesses;
const procHidesSome = () =>
  (procHidesProcesses ??= readFileSync("/proc/self/mountinfo", "utf8")
    .split("\n")
    .some((line) => line.split(" ")[4] === "/proc" && /[ ,]hidepid=(?!(0|off)(,|$))/.test(line)));

export function processTableHidden() {
  if (process.platform !== "linux") return false;
  try {
    return procHidesSome();
  } catch {
    return true;
  }
}

function linuxProcessTable() {
  if (procHidesSome()) return null;
  return readdirSync("/proc").flatMap((name) => {
    if (!/^\d+$/.test(name)) return [];
    let stat;
    try {
      stat = readFileSync(`/proc/${name}/stat`, "utf8");
    } catch (error) {
      if (error?.code === "ENOENT" || error?.code === "ESRCH") return [];
      throw error;
    }
    const fields = stat.slice(stat.lastIndexOf(") ") + 2).split(" ");
    return [{ pgid: Number(fields[2]), zombie: fields[0] === "Z" && Number(fields[17]) <= 1 }];
  });
}

function psProcessTable() {
  const ps = spawnSync("ps", ["-A", "-o", "pgid=,stat="], { encoding: "utf8", timeout: 2000 });
  if (ps.status !== 0) return null;
  return ps.stdout.trim().split("\n").map((line) => {
    const [pgid, stat = ""] = line.trim().split(/\s+/);
    return { pgid: Number(pgid), zombie: stat.startsWith("Z") };
  });
}

function groupMembers(pgid) {
  if (process.platform === "win32") return null;
  try {
    const table = process.platform === "linux" ? linuxProcessTable() : psProcessTable();
    return table?.filter((member) => member.pgid === pgid) ?? null;
  } catch {
    return null;
  }
}

export function groupAlive(pgid) {
  if (!Number.isSafeInteger(pgid) || pgid <= 1) return false;
  const state = signalState(-pgid);
  if (state === "gone") return false;
  const onlyZombiesLeft = () => {
    const members = groupMembers(pgid);
    return members !== null && (members.length > 0 || state === "running") && members.every((member) => member.zombie);
  };
  return !(onlyZombiesLeft() && onlyZombiesLeft());
}

export const signalable = (pid) => validPid(pid) && signalState(pid) === "running";

export function signalableFrom(pidFile) {
  try {
    return signalable(Number(readFileSync(pidFile, "utf8").trim()));
  } catch {
    return false;
  }
}

export function trySignal(pid, sig, report = (text) => process.stderr.write(`${text}\n`)) {
  try {
    process.kill(pid, sig);
    return true;
  } catch (error) {
    report(`couldn't send ${sig} to pid ${pid}: ${error?.code ?? error?.message ?? error}`);
    return false;
  }
}
