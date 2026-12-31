import { expect, test } from "bun:test";
import "./libc-loaded.ts";
import "../src/browse/commands/all.ts";
import { Ctx } from "../src/browse/commands/ctx.ts";
import { cmdScript } from "../src/browse/script/script.ts";
import { State } from "../src/browse/state/state.ts";

test("browse() points misplaced reporting flags to the outer script command", async () => {
  const state = new State({ session: "flags", key: "", browseFd: null, noAutoDialog: false, pinTab: false }, () => Promise.reject(new Error("unexpected connection")));
  for (const flag of ["--no-changes", "--no-text"]) {
    const code = `await browse('click', '#probe', '--touch', '${flag}')`;
    const ctx = new Ctx(state, {}, process.cwd(), {}, code, "script");
    await expect(cmdScript(ctx, [])).rejects.toThrow(`ardia browse ${flag} script`);
  }
  const code = "await browse('click', '--selector', '--no-text', '--tuch')";
  const ctx = new Ctx(state, {}, process.cwd(), {}, code, "script");
  await expect(cmdScript(ctx, [])).rejects.toThrow("Unknown flag: --tuch. Did you mean --touch?");
});
