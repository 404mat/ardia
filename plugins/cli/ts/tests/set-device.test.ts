import { describe, expect, test } from "bun:test";
import "./libc-loaded.ts";
import { cmdSet, DEVICES } from "../src/browse/commands/settings.ts";
import { cleanup, rig } from "./m3/capture-helpers.ts";

describe("set device", () => {
  test("set device desktop clears a prior phone user agent and updates page.overrides while keeping the emulation lease", async () => {
    try {
      const { browser, ctx } = rig((method) => (method.startsWith("Emulation.") ? {} : undefined));
      const page = await ctx.state.page();
      const iphone = DEVICES["iphone 14"];
      if (iphone === undefined) throw new Error("missing iphone 14 preset");
      const iphoneAgent = iphone[4];
      const userAgentCalls = () =>
        browser.sent.filter((entry) => entry.method === "Emulation.setUserAgentOverride").map((entry) => entry.params);

      await cmdSet(ctx, ["device", "iphone", "14"]);
      expect(userAgentCalls()).toEqual([{ userAgent: iphoneAgent }]);
      expect(page.overrides.get("Emulation.setUserAgentOverride")).toEqual({ userAgent: iphoneAgent });
      expect(ctx.state.leases.has("emulation")).toBe(true);

      await cmdSet(ctx, ["device", "desktop"]);
      expect(userAgentCalls()).toEqual([{ userAgent: iphoneAgent }, { userAgent: "" }]);
      expect(page.overrides.get("Emulation.setTouchEmulationEnabled")).toEqual({ enabled: false });
      expect(page.overrides.get("Emulation.setDeviceMetricsOverride")).toEqual({
        width: 1280,
        height: 800,
        deviceScaleFactor: 1,
        mobile: false,
      });
      expect(page.overrides.get("Emulation.setUserAgentOverride")).toEqual({ userAgent: "" });
      expect(ctx.state.leases.has("emulation")).toBe(true);
    } finally {
      cleanup();
    }
  });

  test("reconnect restoreSetup after phone -> desktop replays empty userAgent and never restores the stale phone user agent", async () => {
    try {
      const { browser, ctx } = rig((method) => (method.startsWith("Emulation.") ? {} : undefined));
      const page = await ctx.state.page();

      await cmdSet(ctx, ["device", "iphone", "14"]);
      await cmdSet(ctx, ["device", "desktop"]);

      const before = browser.sent.length;
      page.needsRestore = true;
      await page.restoreSetup();
      const replayed = browser.sent.slice(before);

      expect(replayed.filter((entry) => entry.method === "Emulation.setUserAgentOverride").map((entry) => entry.params)).toEqual([
        { userAgent: "" },
      ]);
      expect(replayed.filter((entry) => entry.method === "Emulation.setTouchEmulationEnabled").map((entry) => entry.params)).toEqual([
        { enabled: false },
      ]);
      expect(replayed.filter((entry) => entry.method === "Emulation.setDeviceMetricsOverride").map((entry) => entry.params)).toEqual([
        { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false },
      ]);
    } finally {
      cleanup();
    }
  });

  test("every preset in DEVICES sends touch, device metrics, and user agent overrides", async () => {
    try {
      const { browser, ctx } = rig((method) => (method.startsWith("Emulation.") ? {} : undefined));
      const page = await ctx.state.page();

      for (const [name, [width, height, scale, mobile, agent]] of Object.entries(DEVICES)) {
        const before = browser.sent.length;
        await cmdSet(ctx, ["device", ...name.split(" ")]);
        const sent = browser.sent.slice(before);
        expect(sent.filter((entry) => entry.method === "Emulation.setTouchEmulationEnabled").map((entry) => entry.params)).toEqual([
          { enabled: mobile },
        ]);
        expect(sent.filter((entry) => entry.method === "Emulation.setDeviceMetricsOverride").map((entry) => entry.params)).toEqual([
          { width, height, deviceScaleFactor: scale, mobile },
        ]);
        expect(sent.filter((entry) => entry.method === "Emulation.setUserAgentOverride").map((entry) => entry.params)).toEqual([
          { userAgent: agent ?? "" },
        ]);
        expect(page.overrides.get("Emulation.setUserAgentOverride")).toEqual({ userAgent: agent ?? "" });
      }
    } finally {
      cleanup();
    }
  });
});
