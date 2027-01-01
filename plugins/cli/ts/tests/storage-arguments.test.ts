import { describe, expect, test } from "bun:test";
import "./libc-loaded.ts";
import { cmdStorage } from "../src/browse/commands/storage.ts";
import { BrowseError, Usage } from "../src/browse/daemon-errors.ts";
import { cleanup, rig } from "./m3/capture-helpers.ts";

const TAB_STATES = [
  { label: "open tab", current: "TARGET", attached: null },
  { label: "no tab", current: null, attached: null },
  { label: "borrowed tab", current: "TARGET", attached: "TARGET" },
] as const;

const STORAGE_USAGE = "Usage: ardia browse storage local|session [get [key] | set <key> <value> | clear | remove <key>]";

function caught(promise: Promise<unknown>): Promise<unknown> {
  return promise.then(
    () => undefined,
    (thrown: unknown) => thrown,
  );
}

describe("storage argument validation", () => {
  test("storage remove and set reject missing args before page lookup and borrowed refusal", async () => {
    try {
      for (const tab of TAB_STATES) {
        const { browser, ctx } = rig();
        ctx.state.current = tab.current;
        ctx.state.attached = tab.attached;

        const missingKind = await caught(cmdStorage(ctx, []));
        expect(missingKind).toBeInstanceOf(Usage);
        expect((missingKind as Usage).text).toBe(STORAGE_USAGE);

        const badKind = await caught(cmdStorage(ctx, ["elsewhere"]));
        expect(badKind).toBeInstanceOf(Usage);
        expect((badKind as Usage).text).toBe("storage takes local or session");

        for (const kind of ["local", "session"] as const) {
          for (const [given, expected] of [
            [[kind, "remove"], `Usage: ardia browse storage ${kind} remove <key>`],
            [[kind, "set"], `Usage: ardia browse storage ${kind} set <key> <value>`],
            [[kind, "set", "token"], `Usage: ardia browse storage ${kind} set <key> <value>`],
          ] as const) {
            const error = await caught(cmdStorage(ctx, [...given]));
            expect(error).toBeInstanceOf(Usage);
            expect((error as Usage).text).toBe(expected);
          }
        }
        expect(browser.sent).toEqual([]);
      }
    } finally {
      cleanup();
    }
  });

  test("storage valid remove, set, clear, get, empty-string keys, literal null keys, and borrowed tab behavior", async () => {
    try {
      const calls: unknown[][] = [];
      const { ctx } = rig((method, params) => {
        if (method !== "Runtime.callFunctionOn") return undefined;
        const decl = String(params["functionDeclaration"] ?? "");
        if (!decl.includes("ardiaBrowse.storage")) return undefined;
        const args = Array.isArray(params["arguments"])
          ? (params["arguments"] as { value?: unknown }[]).map((item) => (Object.hasOwn(item, "value") ? item.value : null))
          : [];
        calls.push(args);
        if (args[1] === "get") return { result: { type: "object", value: { token: "v" } } };
        return { result: { type: "undefined" } };
      });

      for (const [argv, expectedArgs] of [
        [["local", "remove", "token"], ["local", "remove", "token"]],
        [["local", "remove", "null"], ["local", "remove", "null"]],
        [["local", "remove", ""], ["local", "remove", ""]],
        [["session", "remove", "token"], ["session", "remove", "token"]],
      ] as const) {
        const res = await cmdStorage(ctx, [...argv]);
        expect(res.text).toBe("✓ Done");
        expect(res.data).toEqual({ remove: true });
        expect(calls.at(-1)).toEqual([...expectedArgs]);
      }

      const setMulti = await cmdStorage(ctx, ["local", "set", "token", "hello", "world"]);
      expect(setMulti.data).toEqual({ set: "token" });
      expect(calls.at(-1)).toEqual(["local", "set", "token", "hello world"]);

      const setEmpty = await cmdStorage(ctx, ["local", "set", "", ""]);
      expect(setEmpty.data).toEqual({ set: "" });
      expect(calls.at(-1)).toEqual(["local", "set", "", ""]);

      const setNullKey = await cmdStorage(ctx, ["session", "set", "null", "v"]);
      expect(setNullKey.data).toEqual({ set: "null" });
      expect(calls.at(-1)).toEqual(["session", "set", "null", "v"]);

      const cleared = await cmdStorage(ctx, ["local", "clear"]);
      expect(cleared.text).toBe("✓ Storage cleared");
      expect(cleared.data).toEqual({ clear: true });
      expect(calls.at(-1)).toEqual(["local", "clear", null]);

      for (const [argv, expectedArgs] of [
        [["local"], ["local", "get", null]],
        [["local", "get"], ["local", "get", null]],
        [["local", "get", ""], ["local", "get", ""]],
        [["local", "get", "null"], ["local", "get", "null"]],
        [["local", "token"], ["local", "get", "token"]],
      ] as const) {
        const res = await cmdStorage(ctx, [...argv]);
        expect(res.text).toBe("token: v");
        expect(res.data).toEqual({ data: { token: "v" } });
        expect(calls.at(-1)).toEqual([...expectedArgs]);
      }

      ctx.state.current = "TARGET";
      ctx.state.attached = "TARGET";
      for (const argv of [
        ["local", "remove", "token"],
        ["local", "set", "k", "v"],
        ["local", "clear"],
      ] as const) {
        const error = await caught(cmdStorage(ctx, [...argv]));
        expect(error).toBeInstanceOf(BrowseError);
        expect((error as BrowseError).code).toBe("borrowed_tab");
      }

      const borrowedGet = await cmdStorage(ctx, ["local", "get"]);
      expect(borrowedGet.text).toBe("token: v");
    } finally {
      cleanup();
    }
  });
});
