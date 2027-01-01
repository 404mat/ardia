import { afterEach, describe, expect, test } from "bun:test";
import { kindsOf, wantedProperties } from "../src/browse/capture/devtools.ts";
import * as raw from "../src/browse/cdp/raw.ts";
import { checkCdpArgs } from "../src/browse/commands/cdp.ts";
import { cmdSet } from "../src/browse/commands/settings.ts";
import { applyOpenOptions, takeOpenOptions } from "../src/browse/commands/setup.ts";
import { BrowseError, Usage } from "../src/browse/daemon-errors.ts";
import { CommandIo } from "../src/cmdio.ts";
import { cmdOn } from "../src/hooks/commands.ts";
import { parseManage } from "../src/mcp/install.ts";
import { splitCsv } from "../src/util/space.ts";
import { cleanup, rig } from "./m3/capture-helpers.ts";

afterEach(cleanup);

describe("splitCsv", () => {
  test("trims whitespace and drops empty items", () => {
    expect(splitCsv(" a ,\tb,\u00a0c\u3000,, ")).toEqual(["a", "b", "c"]);
    expect(splitCsv("")).toEqual([]);
    expect(splitCsv(" , \t , ")).toEqual([]);
  });
});

describe("sibling comma-separated CLI options", () => {
  test("set permission trims spaces and drops empty entries", async () => {
    const setup = async () => {
      const built = rig((method) => (method === "Browser.setPermission" ? {} : undefined));
      const page = await built.state.page();
      page.mainFrame = "F1";
      page.frames.set("F1", { id: "F1", parent: null, url: "https://a.example/", origin: "https://a.example", loader: "L1", name: "" });
      return built;
    };

    const one = await setup();
    await cmdSet(one.ctx, ["permission", "geolocation, notifications"]);
    expect(
      one.browser.sent.filter((entry) => entry.method === "Browser.setPermission").map((entry) => (entry.params["permission"] as { name: string }).name),
    ).toEqual(["geolocation", "notifications"]);

    const two = await setup();
    await cmdSet(two.ctx, ["permission", "geolocation,", " notifications "]);
    expect(
      two.browser.sent.filter((entry) => entry.method === "Browser.setPermission").map((entry) => (entry.params["permission"] as { name: string }).name),
    ).toEqual(["geolocation", "notifications"]);

    const three = await setup();
    await expect(cmdSet(three.ctx, ["permission", " , "])).rejects.toThrow("set permission");
  });

  test("takeOpenOptions and applyOpenOptions trim --enable and skip empties", async () => {
    const one = rig((method) => (method === "Page.addScriptToEvaluateOnNewDocument" ? { identifier: "1" } : undefined));
    const pageOne = await one.state.page();
    takeOpenOptions(one.ctx, { enable: [" react-devtools , "] });
    await applyOpenOptions(one.ctx, pageOne);
    expect([...pageOne.initScripts.values()]).toEqual(["react"]);

    const two = rig((method) => (method === "Page.addScriptToEvaluateOnNewDocument" ? { identifier: "1" } : undefined));
    const pageTwo = await two.state.page();
    two.ctx.options["enable"] = ["", " react-devtools ", " "];
    await applyOpenOptions(two.ctx, pageTwo);
    expect([...pageTwo.initScripts.values()]).toEqual(["react"]);

    for (const enable of [["react-devtools, bogus"], [" bogus "]]) {
      const bad = rig();
      const pageBad = await bad.state.page();
      takeOpenOptions(bad.ctx, { enable });
      await expect(applyOpenOptions(bad.ctx, pageBad)).rejects.toThrow("Unknown --enable feature: bogus (react-devtools)");
    }
  });

  test("eventMatcher and checkCdpArgs trim comma-separated event patterns and reject empty ones", () => {
    const both = raw.eventMatcher("Network.*, Page.*");
    expect(both("Network.requestWillBeSent")).toBe(true);
    expect(both("Page.loadEventFired")).toBe(true);
    expect(both("DOM.documentUpdated")).toBe(false);

    expect(raw.eventMatcher(" * ")("DOM.documentUpdated")).toBe(true);

    const trailing = raw.eventMatcher("Network.*, ");
    expect(trailing("Network.requestWillBeSent")).toBe(true);
    expect(trailing("Page.loadEventFired")).toBe(false);

    for (const bad of ["DOM.a b", " , ", ","]) {
      expect(() => raw.eventMatcher(bad)).toThrow(BrowseError);
    }

    expect(checkCdpArgs(["events", "--match", "Network.*, Page.*"]).options["match"]).toBe("Network.*, Page.*");
    expect(() => checkCdpArgs(["events", "--match", " , "])).toThrow(Usage);
    expect(() => checkCdpArgs(["events", "--match", " , "])).toThrow("event pattern is empty");
    expect(() => checkCdpArgs(["wait", " , "])).toThrow(Usage);
    expect(() => checkCdpArgs(["wait", " , "])).toThrow("event pattern is empty");
  });

  test("cmdOn trims comma-separated events and drops empty items", async () => {
    const run = async (events: string) => {
      const errors: string[] = [];
      const io = new CommandIo(false, (stream, text) => {
        if (stream === 2) errors.push(text);
      });
      const code = await cmdOn(io, {
        dataDir: undefined,
        events,
        match: [],
        timeout: 60,
        idle: undefined,
        fullUrls: false,
        program: ["/bin/true"],
      });
      return { code, errors };
    };

    expect(await run("tab.opened, tab.idle")).toEqual({
      code: 1,
      errors: ["ardia on: tab.idle needs an idle threshold, like --idle 30m\n"],
    });
    expect(await run(" , ")).toEqual({
      code: 1,
      errors: ["ardia on: give at least one event\n"],
    });
  });

  test("wantedProperties and kindsOf return null when only whitespace or empty entries remain", () => {
    expect(wantedProperties("color, margin-top, ")).toEqual(new Set(["color", "margin-top"]));
    expect(wantedProperties(" , ")).toBeNull();
    expect(wantedProperties("")).toBeNull();

    expect(kindsOf("cors, csp, ")).toEqual(new Set(["cors", "csp"]));
    expect(kindsOf(" , ")).toBeNull();
    expect(kindsOf("_, ")).toBeNull();
  });

  test("parseManage trims --client values and rejects blank lists", () => {
    expect(parseManage(["install", "--client", "codex, cursor"])).toMatchObject({ clients: ["codex", "cursor"] });
    expect(parseManage(["install", "--client", "codex, "])).toMatchObject({ clients: ["codex"] });
    expect(parseManage(["install", "--client", " , "])).toEqual({ error: "--client needs claude, codex, cursor or all" });
    expect(parseManage(["install", "--client", ""])).toEqual({ error: "--client needs claude, codex, cursor or all" });
  });
});
