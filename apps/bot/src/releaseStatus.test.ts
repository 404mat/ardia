import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import type { APIEmbed, Client, MessageCreateOptions } from "discord.js";
import { loadConfig } from "./config.js";
import {
  RELEASE_KINDS,
  ReleaseStatusTracker,
  createReleaseStatusTracker,
  type ReleaseChannel,
  type ReleaseMessage,
} from "./releaseStatus.js";

interface FakeMessageRecord {
  id: string;
  authorId: string;
  embeds: APIEmbed[];
  edits: APIEmbed[];
  sendOptions?: MessageCreateOptions;
}

class FakeChannel implements ReleaseChannel {
  readonly botId = "bot-user-1";
  readonly messages: FakeMessageRecord[] = [];
  private nextId = 1;

  seed(authorId: string, embed: APIEmbed): FakeMessageRecord {
    const record: FakeMessageRecord = {
      id: `msg-${this.nextId++}`,
      authorId,
      embeds: [embed],
      edits: [],
    };
    this.messages.unshift(record);
    return record;
  }

  async recent(): Promise<Iterable<ReleaseMessage>> {
    return this.messages.map((record) => this.wrap(record));
  }

  async send(options: MessageCreateOptions): Promise<ReleaseMessage> {
    const embeds = (options.embeds ?? []) as APIEmbed[];
    const record: FakeMessageRecord = {
      id: `msg-${this.nextId++}`,
      authorId: this.botId,
      embeds: [...embeds],
      edits: [],
      sendOptions: options,
    };
    this.messages.unshift(record);
    return this.wrap(record);
  }

  private wrap(record: FakeMessageRecord): ReleaseMessage {
    return {
      id: record.id,
      author: { id: record.authorId },
      get embeds() {
        return record.embeds;
      },
      edit: async ({ embeds }) => {
        record.embeds = [...embeds];
        record.edits.push(...embeds);
      },
    };
  }
}

interface MockRun {
  id: number;
  event?: string;
  display_title: string;
  status: string;
  conclusion: string | null;
  created_at: string;
  updated_at: string;
  [extra: string]: unknown;
}

interface MockJob {
  name: string;
  status: string;
  conclusion: string | null;
  steps?: Array<{ name: string; status: string; conclusion: string | null; [extra: string]: unknown }>;
  [extra: string]: unknown;
}

function makeGitHubMock(state: {
  runs: Partial<Record<string, MockRun[]>>;
  jobs: Record<number, MockJob[]>;
  etags?: Record<string, string>;
  overrides?: Record<string, () => Response | undefined>;
}) {
  const calls: Array<{ url: string; ifNoneMatch: string | null; authorization: string | null }> = [];
  const fetcher: typeof fetch = async (input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const headers = new Headers(init?.headers);
    calls.push({
      url,
      ifNoneMatch: headers.get("If-None-Match"),
      authorization: headers.get("Authorization"),
    });
    assert.equal(init?.redirect, "error");

    const parsed = new URL(url);
    const key = parsed.pathname;
    const override = state.overrides?.[key]?.();
    if (override) return override;

    const etag = state.etags?.[key];
    if (etag && headers.get("If-None-Match") === etag) {
      return new Response(null, { status: 304, headers: { ETag: etag } });
    }

    const runsMatch = /^\/repos\/[^/]+\/[^/]+\/actions\/workflows\/([^/]+)\/runs$/.exec(key);
    if (runsMatch) {
      const workflow = runsMatch[1]!;
      const workflowRuns = (state.runs[workflow] ?? []).map((run) => ({
        event: "workflow_dispatch",
        ...run,
      }));
      return Response.json(
        { workflow_runs: workflowRuns },
        { headers: etag ? { ETag: etag } : undefined },
      );
    }

    const runByIdMatch = /^\/repos\/[^/]+\/[^/]+\/actions\/runs\/(\d+)$/.exec(key);
    if (runByIdMatch) {
      const id = Number(runByIdMatch[1]);
      for (const workflowRuns of Object.values(state.runs)) {
        const found = workflowRuns?.find((run) => run.id === id);
        if (found) {
          return Response.json(
            { event: "workflow_dispatch", ...found },
            { headers: etag ? { ETag: etag } : undefined },
          );
        }
      }
      return new Response("not found", { status: 404 });
    }

    const jobsMatch = /^\/repos\/[^/]+\/[^/]+\/actions\/runs\/(\d+)\/jobs$/.exec(key);
    if (jobsMatch) {
      const id = Number(jobsMatch[1]);
      return Response.json(
        { jobs: state.jobs[id] ?? [] },
        { headers: etag ? { ETag: etag } : undefined },
      );
    }

    return new Response("not found", { status: 404 });
  };
  return { fetcher, calls };
}

test("loadConfig defaults release status channel and createReleaseStatusTracker respects disable flags", () => {
  const defaults = loadConfig({});
  assert.equal(defaults.releaseChannelId, "1577688638186065930");
  assert.equal(defaults.releaseStatusEnabled, true);
  assert.equal(defaults.githubToken, undefined);

  const client = {} as Client;
  assert.ok(createReleaseStatusTracker(client, defaults));
  assert.equal(createReleaseStatusTracker(client, loadConfig({ RELEASE_STATUS_ENABLED: "false" })), undefined);
  assert.equal(createReleaseStatusTracker(client, loadConfig({ RELEASE_STATUS_ENABLED: "0" })), undefined);
  assert.equal(createReleaseStatusTracker(client, loadConfig({ RELEASE_CHANNEL_ID: "" })), undefined);

  const custom = loadConfig({ RELEASE_CHANNEL_ID: "9999", GITHUB_TOKEN: "ghp_test" });
  assert.equal(custom.releaseChannelId, "9999");
  assert.equal(custom.githubToken, "ghp_test");
});

test("macOS release edits one message through queued, stages, 60% bar, and Release live", async () => {
  let clock = Date.parse("2026-12-02T10:00:00Z");
  const channel = new FakeChannel();
  const state: { runs: Record<string, MockRun[]>; jobs: Record<number, MockJob[]> } = {
    runs: {
      "release.yml": [
        {
          id: 101,
          display_title: "Publish macOS release 0.2.51",
          status: "queued",
          conclusion: null,
          created_at: "2026-12-02T10:00:00Z",
          updated_at: "2026-12-02T10:00:00Z",
        },
        {
          id: 100,
          display_title: "macOS release dry run",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T09:50:00Z",
          updated_at: "2026-12-02T09:55:00Z",
        },
        {
          id: 99,
          display_title: "Publish macOS release 0.2.50",
          status: "completed",
          conclusion: "success",
          created_at: "2026-12-01T10:00:00Z",
          updated_at: "2026-12-01T11:00:00Z",
        },
      ],
    },
    jobs: {},
  };
  const { fetcher, calls } = makeGitHubMock(state);
  const tracker = new ReleaseStatusTracker(async () => channel, "ghp_secret_token", fetcher, () => clock);

  const queuedDelay = await tracker.poll();
  assert.equal(queuedDelay, 20_000);
  assert.equal(channel.messages.length, 1);
  assert.equal(calls.every((call) => call.authorization === "Bearer ghp_secret_token"), true);
  assert.equal(calls.some((call) => call.url.includes("/runs/101/jobs")), false);

  const posted = channel.messages[0]!;
  assert.deepEqual(posted.sendOptions?.allowedMentions, { parse: [] });
  assert.equal(posted.sendOptions?.enforceNonce, true);
  assert.equal(posted.embeds[0]?.title, "macOS Release v0.2.51 · Queued");
  assert.ok(posted.embeds[0]?.description?.startsWith("▱▱▱▱▱▱▱▱▱▱ 0%\n"));

  clock += 30_000;
  state.runs["release.yml"]![0] = {
    ...state.runs["release.yml"]![0]!,
    status: "in_progress",
    updated_at: "2026-12-02T10:00:30Z",
  };
  state.jobs[101] = [
    { name: "preflight", status: "completed", conclusion: "success" },
    { name: "checks", status: "completed", conclusion: "success" },
    { name: "build", status: "completed", conclusion: "success" },
    { name: "sign", status: "completed", conclusion: "success" },
    { name: "gpui-smoke", status: "in_progress", conclusion: null },
    { name: "publish", status: "queued", conclusion: null },
  ];

  await tracker.poll();
  assert.equal(channel.messages.length, 1);
  assert.equal(posted.edits.length, 1);
  assert.equal(posted.embeds[0]?.title, "macOS Release v0.2.51 · In Progress");
  assert.equal(
    posted.embeds[0]?.description,
    [
      "▰▰▰▰▰▰▱▱▱▱ 60%",
      "",
      "✅ Preflight",
      "✅ Build & Checks",
      "✅ Sign & Notarize",
      "🔄 Verification",
      "◻️ Publish",
    ].join("\n"),
  );

  await tracker.poll();
  assert.equal(posted.edits.length, 1);

  clock += 60_000;
  state.jobs[101] = [
    { name: "preflight", status: "completed", conclusion: "success" },
    { name: "checks", status: "completed", conclusion: "success" },
    { name: "build", status: "completed", conclusion: "success" },
    { name: "sign", status: "completed", conclusion: "success" },
    { name: "gpui-smoke", status: "completed", conclusion: "success" },
    { name: "publish", status: "completed", conclusion: "success" },
    { name: "iphone / release", status: "in_progress", conclusion: null },
  ];

  const publishedDelay = await tracker.poll();
  assert.equal(publishedDelay, 60_000);
  assert.equal(channel.messages.length, 1);
  assert.equal(posted.edits.length, 2);
  assert.equal(posted.embeds[0]?.title, "macOS Release v0.2.51 · Release live");
  assert.equal(
    posted.embeds[0]?.description,
    "▰▰▰▰▰▰▰▰▰▰ 100%\n\n✅ Release live\n[Release notes](https://ardia.dev/release-notes)",
  );

  state.runs["release.yml"]![0] = {
    ...state.runs["release.yml"]![0]!,
    status: "completed",
    conclusion: "failure",
    updated_at: "2026-12-02T10:15:00Z",
  };
  await tracker.poll();
  assert.equal(posted.edits.length, 2);
  assert.equal(posted.embeds[0]?.title, "macOS Release v0.2.51 · Release live");
  tracker.stop();
});

test("Android and iOS platforms show allowlisted stages and exact terminal labels", async () => {
  let clock = Date.parse("2026-12-02T12:00:00Z");
  const channel = new FakeChannel();
  const state: { runs: Record<string, MockRun[]>; jobs: Record<number, MockJob[]> } = {
    runs: {
      "android-release.yml": [
        {
          id: 201,
          display_title: "Prepare Android release draft 0.2.51-nightly.2",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T12:00:00Z",
          updated_at: "2026-12-02T12:01:00Z",
        },
        {
          id: 202,
          display_title: "Android release dry run",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T12:00:00Z",
          updated_at: "2026-12-02T12:01:00Z",
        },
      ],
      "ios-release.yml": [
        {
          id: 301,
          display_title: "Upload iOS TestFlight build",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T12:00:10Z",
          updated_at: "2026-12-02T12:01:00Z",
        },
        {
          id: 302,
          display_title: "Submit iOS App Store release 0.2.51",
          status: "completed",
          conclusion: "success",
          created_at: "2026-12-02T12:00:20Z",
          updated_at: "2026-12-02T12:02:00Z",
        },
        {
          id: 303,
          display_title: "iOS release maintenance",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T12:00:30Z",
          updated_at: "2026-12-02T12:01:00Z",
        },
      ],
    },
    jobs: {
      201: [
        {
          name: "release",
          status: "in_progress",
          conclusion: null,
          steps: [
            { name: "Commit, version and tag", status: "completed", conclusion: "success" },
            { name: "The Android SDK parts the build pins", status: "in_progress", conclusion: null },
            { name: "Build the release APK (lab off, sync not offered)", status: "queued", conclusion: null },
          ],
        },
      ],
      301: [
        {
          name: "release",
          status: "in_progress",
          conclusion: null,
          steps: [
            { name: "The Expo app's dependencies and Pods", status: "in_progress", conclusion: null },
            { name: "Build number", status: "queued", conclusion: null },
          ],
        },
      ],
      302: [
        {
          name: "app-store",
          status: "completed",
          conclusion: "success",
          steps: [
            { name: "Preflight", status: "completed", conclusion: "success" },
            { name: "Submit for App Review", status: "completed", conclusion: "success" },
          ],
        },
      ],
    },
  };
  const { fetcher } = makeGitHubMock(state);
  const tracker = new ReleaseStatusTracker(async () => channel, undefined, fetcher, () => clock);

  const activeAnonDelay = await tracker.poll();
  assert.equal(activeAnonDelay, 375_000);
  assert.equal(channel.messages.length, 3);

  const androidMsg = channel.messages.find((m) => m.embeds[0]?.title?.startsWith("Android Release"))!;
  assert.equal(androidMsg.embeds[0]?.title, "Android Release v0.2.51-nightly.2 · In Progress");
  assert.ok(androidMsg.embeds[0]?.description?.includes("✅ Preflight\n🔄 Build\n◻️ Signing"));

  const tfMsg = channel.messages.find((m) => m.embeds[0]?.title?.startsWith("iOS TestFlight Release"))!;
  assert.equal(tfMsg.embeds[0]?.title, "iOS TestFlight Release · In Progress");
  assert.ok(tfMsg.embeds[0]?.description?.includes("🔄 Preflight\n◻️ Build, Sign & Upload\n◻️ Verification"));

  const appStoreMsg = channel.messages.find((m) => m.embeds[0]?.title?.startsWith("iOS App Store Release"))!;
  assert.equal(appStoreMsg.embeds[0]?.title, "iOS App Store Release v0.2.51 · Submitted for review");
  assert.equal(appStoreMsg.embeds[0]?.description, "▰▰▰▰▰▰▰▰▰▰ 100%\n\n✅ Submitted for review");
  assert.equal(appStoreMsg.embeds[0]?.description?.includes("release-notes"), false);

  clock += 120_000;
  state.runs["android-release.yml"]![0] = {
    ...state.runs["android-release.yml"]![0]!,
    status: "completed",
    conclusion: "success",
    updated_at: "2026-12-02T12:02:00Z",
  };
  state.runs["ios-release.yml"]![0] = {
    ...state.runs["ios-release.yml"]![0]!,
    status: "completed",
    conclusion: "success",
    updated_at: "2026-12-02T12:02:00Z",
  };

  const idleAnonDelay = await tracker.poll();
  assert.equal(idleAnonDelay, 300_000);
  assert.equal(androidMsg.embeds[0]?.title, "Android Release v0.2.51-nightly.2 · Draft ready");
  assert.equal(androidMsg.embeds[0]?.description, "▰▰▰▰▰▰▰▰▰▰ 100%\n\n✅ Draft ready");
  assert.equal(tfMsg.embeds[0]?.title, "iOS TestFlight Release · TestFlight build ready");
  assert.equal(tfMsg.embeds[0]?.description, "▰▰▰▰▰▰▰▰▰▰ 100%\n\n✅ TestFlight build ready");
  tracker.stop();
});

test("failure and cancellation show Release paused without details, and reruns edit the same message", async () => {
  let clock = Date.parse("2026-12-02T14:00:00Z");
  const channel = new FakeChannel();
  const state: { runs: Record<string, MockRun[]>; jobs: Record<number, MockJob[]> } = {
    runs: {
      "release.yml": [
        {
          id: 401,
          display_title: "Publish macOS release 0.2.52",
          status: "completed",
          conclusion: "failure",
          created_at: "2026-12-02T14:00:00Z",
          updated_at: "2026-12-02T14:01:00Z",
        },
        {
          id: 402,
          display_title: "Publish macOS release 0.2.53",
          status: "completed",
          conclusion: "cancelled",
          created_at: "2026-12-02T14:00:05Z",
          updated_at: "2026-12-02T14:01:05Z",
        },
      ],
    },
    jobs: {
      401: [
        { name: "preflight", status: "completed", conclusion: "success" },
        { name: "sign", status: "completed", conclusion: "failure" },
      ],
      402: [
        { name: "preflight", status: "completed", conclusion: "cancelled" },
      ],
    },
  };
  const { fetcher } = makeGitHubMock(state);
  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);

  await tracker.poll();
  assert.equal(channel.messages.length, 2);

  const failedMsg = channel.messages.find((m) => m.embeds[0]?.title?.includes("0.2.52"))!;
  assert.equal(failedMsg.embeds[0]?.title, "macOS Release v0.2.52 · Release paused");
  assert.equal(failedMsg.embeds[0]?.description, "▰▰▱▱▱▱▱▱▱▱ 20%\n\n⚠️ Release paused");
  assert.equal(failedMsg.embeds[0]?.color, 0xd89424);

  const cancelledMsg = channel.messages.find((m) => m.embeds[0]?.title?.includes("0.2.53"))!;
  assert.equal(cancelledMsg.embeds[0]?.title, "macOS Release v0.2.53 · Release paused");
  assert.equal(cancelledMsg.embeds[0]?.description, "▱▱▱▱▱▱▱▱▱▱ 0%\n\n⚠️ Release paused");

  clock += 60_000;
  state.runs["release.yml"]![0] = {
    ...state.runs["release.yml"]![0]!,
    status: "in_progress",
    conclusion: null,
    updated_at: "2026-12-02T14:02:00Z",
  };
  state.jobs[401] = [
    { name: "preflight", status: "completed", conclusion: "success" },
    { name: "checks", status: "completed", conclusion: "success" },
    { name: "build", status: "completed", conclusion: "success" },
    { name: "sign", status: "in_progress", conclusion: null },
  ];

  await tracker.poll();
  assert.equal(channel.messages.length, 2);
  assert.equal(failedMsg.edits.length, 1);
  assert.equal(failedMsg.embeds[0]?.title, "macOS Release v0.2.52 · In Progress");
  assert.ok(failedMsg.embeds[0]?.description?.includes("▰▰▰▰▱▱▱▱▱▱ 40%"));
  tracker.stop();
});

test("restart recovery edits the bot's existing status message instead of duplicating", async () => {
  const clock = Date.parse("2026-12-02T15:00:00Z");
  const createdAt = "2026-12-02T14:55:00Z";
  const startedField = `<t:${Math.floor(Date.parse(createdAt) / 1000)}:R>`;
  const channel = new FakeChannel();

  channel.seed("other-user-99", {
    title: "macOS Release v0.2.54 · In Progress",
    description: "spoofed",
    fields: [{ name: "Started", value: startedField, inline: true }],
  });
  const existing = channel.seed(channel.botId, {
    title: "macOS Release v0.2.54 · In Progress",
    description: "▰▰▱▱▱▱▱▱▱▱ 20%\n\n✅ Preflight\n🔄 Build & Checks",
    fields: [{ name: "Started", value: startedField, inline: true }],
  });

  const { fetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 501,
          display_title: "Publish macOS release 0.2.54",
          status: "completed",
          conclusion: "success",
          created_at: createdAt,
          updated_at: "2026-12-02T15:00:00Z",
        },
      ],
    },
    jobs: {
      501: [{ name: "publish", status: "completed", conclusion: "success" }],
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await tracker.poll();

  assert.equal(channel.messages.length, 2);
  assert.equal(existing.edits.length, 1);
  assert.equal(existing.embeds[0]?.title, "macOS Release v0.2.54 · Release live");
  tracker.stop();
});

test("ETag 304 caching, rate-limit backoff, and clean timer shutdown", async () => {
  let clock = Date.parse("2026-12-02T16:00:00Z");
  const channel = new FakeChannel();
  const runsPath = "/repos/ardia-browser/ardia/actions/workflows/release.yml/runs";
  let forceRateLimit = false;
  let rateLimitHeaders: Record<string, string> = {};

  const { fetcher, calls } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 601,
          display_title: "Publish macOS release 0.2.55",
          status: "queued",
          conclusion: null,
          created_at: "2026-12-02T16:00:00Z",
          updated_at: "2026-12-02T16:00:00Z",
        },
      ],
    },
    jobs: {},
    etags: { [runsPath]: 'W/"etag-release-1"' },
    overrides: {
      [runsPath]: () => (forceRateLimit ? new Response("rate limited", { status: 429, headers: rateLimitHeaders }) : undefined),
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await tracker.poll();
  assert.equal(channel.messages.length, 1);

  const beforeSecondPoll = calls.length;
  await tracker.poll();
  const secondPollReleaseCall = calls.slice(beforeSecondPoll).find((c) => c.url.includes("release.yml"));
  assert.equal(secondPollReleaseCall?.ifNoneMatch, 'W/"etag-release-1"');
  assert.equal(channel.messages[0]?.edits.length, 0);

  forceRateLimit = true;
  rateLimitHeaders = { "Retry-After": "90" };
  const backoffDelay = await tracker.poll();
  assert.equal(backoffDelay, 90_000);

  const callsDuringBackoff = calls.length;
  clock += 30_000;
  const stillBlockedDelay = await tracker.poll();
  assert.equal(calls.length, callsDuringBackoff);
  assert.equal(stillBlockedDelay, 60_000);

  forceRateLimit = false;
  clock += 61_000;
  await tracker.poll();
  assert.ok(calls.length > callsDuringBackoff);

  tracker.start();
  tracker.stop();
  const callsAfterStop = calls.length;
  await tracker.poll();
  assert.equal(calls.length, callsAfterStop);
});

test("zero-leak invariant strips all sensitive GitHub fields, URLs, SHAs, runners, actors, and raw step names", async () => {
  const clock = Date.parse("2026-12-02T17:00:00Z");
  const channel = new FakeChannel();

  const sensitiveTokens = [
    "actions/runs",
    "987654321",
    "555555",
    "logs_url",
    "deadbeef1234567890abcdef1234567890abcdef",
    "deadbeef",
    "secret/internal-hotfix-branch",
    "secret-maintainer-handle",
    "internal-bot-user",
    "blacksmith-12vcpu-macos-27-internal-42",
    "blacksmith",
    "private-release-runners",
    "secret-internal-notarize-debug-step",
    "MACOS_CERTIFICATE_P12",
    "keychain.db",
    "ERROR:",
    "@everyone",
    "0.2.50-evil",
    "gpui-smoke",
    "Archive, sign, upload",
    "Attach to a draft prerelease",
    "fix secret token leak",
  ];

  const state: { runs: Record<string, MockRun[]>; jobs: Record<number, MockJob[]> } = {
    runs: {
      "release.yml": [
        {
          id: 987654321,
          event: "workflow_dispatch",
          display_title: "Publish macOS release 0.2.50-evil @everyone https://github.com/ardia-browser/ardia/actions/runs/987654321 deadbeef",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T17:00:00Z",
          updated_at: "2026-12-02T17:00:30Z",
          html_url: "https://github.com/ardia-browser/ardia/actions/runs/987654321",
          logs_url: "https://api.github.com/repos/ardia-browser/ardia/actions/runs/987654321/logs",
          head_sha: "deadbeef1234567890abcdef1234567890abcdef",
          head_branch: "secret/internal-hotfix-branch",
          actor: { login: "secret-maintainer-handle" },
          triggering_actor: { login: "internal-bot-user" },
          head_commit: { message: "fix secret token leak in signing key" },
        },
      ],
      "android-release.yml": [
        {
          id: 987654322,
          event: "workflow_dispatch",
          display_title: "Prepare Android release draft https://github.com/ardia-browser/ardia/actions/runs/987654321",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T17:00:00Z",
          updated_at: "2026-12-02T17:00:30Z",
          html_url: "https://github.com/ardia-browser/ardia/actions/runs/987654322",
        },
      ],
    },
    jobs: {
      987654321: [
        {
          name: "preflight",
          status: "completed",
          conclusion: "success",
          runner_name: "blacksmith-12vcpu-macos-27-internal-42",
          runner_group_name: "private-release-runners",
          html_url: "https://github.com/ardia-browser/ardia/actions/runs/987654321/job/555555",
          steps: [
            { name: "ERROR: MACOS_CERTIFICATE_P12 failed at /Users/runner/keychain.db", status: "completed", conclusion: "failure" },
          ],
        },
        {
          name: "secret-internal-notarize-debug-step",
          status: "in_progress",
          conclusion: null,
          runner_name: "blacksmith-12vcpu-macos-27-internal-42",
        },
        {
          name: "gpui-smoke",
          status: "in_progress",
          conclusion: null,
          steps: [
            { name: "Archive, sign, upload", status: "in_progress", conclusion: null },
          ],
        },
      ],
      987654322: [
        {
          name: "release",
          status: "in_progress",
          conclusion: null,
          runner_name: "blacksmith-12vcpu-macos-27-internal-42",
          steps: [
            { name: "Commit, version and tag", status: "completed", conclusion: "success" },
            { name: "Attach to a draft prerelease (never published here)", status: "in_progress", conclusion: null },
          ],
        },
      ],
    },
  };

  const { fetcher } = makeGitHubMock(state);
  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);

  const assertNoLeaks = (allowReleaseNotesUrl: boolean) => {
    for (const message of channel.messages) {
      for (const embed of message.embeds) {
        const serialized = JSON.stringify(embed);
        for (const token of sensitiveTokens) {
          assert.equal(serialized.includes(token), false, `embed leaked sensitive token: ${token}`);
        }
        const urls = serialized.match(/https?:\/\/[^\s")]+/g) ?? [];
        for (const url of urls) {
          assert.equal(allowReleaseNotesUrl && url === "https://ardia.dev/release-notes", true, `unexpected URL in embed: ${url}`);
        }
      }
    }
  };

  await tracker.poll();
  assert.equal(channel.messages.length, 2);
  assert.equal(channel.messages.some((m) => m.embeds[0]?.title === "macOS Release · In Progress"), true);
  assert.equal(channel.messages.some((m) => m.embeds[0]?.title === "Android Release · In Progress"), true);
  assertNoLeaks(false);

  state.runs["release.yml"]![0] = {
    ...state.runs["release.yml"]![0]!,
    status: "completed",
    conclusion: "failure",
    updated_at: "2026-12-02T17:02:00Z",
  };
  await tracker.poll();
  assertNoLeaks(false);

  state.runs["release.yml"]![0] = {
    ...state.runs["release.yml"]![0]!,
    status: "completed",
    conclusion: "success",
    updated_at: "2026-12-02T17:05:00Z",
  };
  state.jobs[987654321] = [
    ...state.jobs[987654321]!,
    { name: "publish", status: "completed", conclusion: "success" },
  ];
  await tracker.poll();
  assertNoLeaks(true);
  tracker.stop();
});

test("release workflow run-names and stage definitions stay aligned and leak-free", () => {
  const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
  const forbiddenRunNameTokens = [
    "github.sha",
    "github.ref",
    "github.actor",
    "secrets.",
    "inputs.gpui_ref",
    "inputs.commit",
    "inputs.udid",
    "inputs.email",
    "inputs.signing_request",
    "inputs.notes",
  ];

  const workflows = new Map<string, string>();
  for (const kind of RELEASE_KINDS) {
    if (!workflows.has(kind.workflow)) {
      const content = readFileSync(path.join(repoRoot, ".github/workflows", kind.workflow), "utf8");
      workflows.set(kind.workflow, content);
      const runNameLine = content.split("\n").find((line) => line.startsWith("run-name:"));
      assert.ok(runNameLine, `${kind.workflow} must define run-name`);
      for (const forbidden of forbiddenRunNameTokens) {
        assert.equal(runNameLine.includes(forbidden), false, `${kind.workflow} run-name must not include ${forbidden}`);
      }
    }

    const content = workflows.get(kind.workflow)!;
    const runNameLine = content.split("\n").find((line) => line.startsWith("run-name:"))!;
    assert.ok(runNameLine.includes(kind.marker), `${kind.workflow} run-name must contain marker "${kind.marker}"`);

    for (const [, ...checks] of kind.stages) {
      for (const [jobName, stepName] of checks) {
        const escapedJob = jobName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
        const jobPattern = new RegExp(`^  ${escapedJob}:`, "m");
        const jobMatch = jobPattern.exec(content);
        assert.ok(jobMatch, `${kind.workflow} must contain job "${jobName}"`);
        if (stepName) {
          const afterJob = content.slice(jobMatch.index + jobMatch[0].length);
          const nextJobOffset = afterJob.search(/\n  [A-Za-z0-9_-]+:/);
          const jobBlock = nextJobOffset === -1 ? afterJob : afterJob.slice(0, nextJobOffset);
          const normalizedBlock = jobBlock.replace(
            "Archive, sign${{ inputs.mode == 'upload' && ', upload' || '' }}",
            "Archive, sign, upload",
          );
          const stepsMatch = /^([ \t]+)steps:\s*$/m.exec(normalizedBlock);
          assert.ok(stepsMatch, `${kind.workflow} job "${jobName}" must define steps`);
          const stepsIndent = stepsMatch[1]!;
          const afterSteps = normalizedBlock.slice(stepsMatch.index + stepsMatch[0].length);
          const nextSibling = afterSteps.search(new RegExp(`\\n${stepsIndent}[A-Za-z0-9_-]+:`));
          const stepsBlock = nextSibling === -1 ? afterSteps : afterSteps.slice(0, nextSibling);
          const firstStep = /^([ \t]+)-[ \t]+/m.exec(stepsBlock);
          assert.ok(firstStep, `${kind.workflow} job "${jobName}" steps must contain step items`);
          const bulletIndent = firstStep[1]!;
          const propIndent = `${bulletIndent}  `;
          const escapedStep = stepName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
          const stepPattern = new RegExp(
            `^(?:${bulletIndent}-[ \\t]+|${propIndent})name:[ \\t]*(?:"${escapedStep}"|'${escapedStep}'|${escapedStep})[ \\t]*$`,
            "m",
          );
          assert.match(
            stepsBlock,
            stepPattern,
            `${kind.workflow} job "${jobName}" must contain exact step "${stepName}"`,
          );
        }
      }
    }
  }
});

test("anonymous polling budgets interval across all workflow and job requests and honors rate-limit headers", async () => {
  const clock = Date.parse("2026-12-02T18:00:00Z");
  const channel = new FakeChannel();
  const resetSeconds = Math.floor((clock + 1_800_000) / 1_000);
  const { fetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 701,
          display_title: "Publish macOS release 0.2.60",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T18:00:00Z",
          updated_at: "2026-12-02T18:00:10Z",
        },
      ],
    },
    jobs: {
      701: [{ name: "preflight", status: "in_progress", conclusion: null }],
    },
    overrides: {
      "/repos/ardia-browser/ardia/actions/runs/701/jobs": () =>
        Response.json(
          { jobs: [{ name: "preflight", status: "in_progress", conclusion: null }] },
          { headers: { "X-RateLimit-Remaining": "8", "X-RateLimit-Reset": String(resetSeconds) } },
        ),
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, undefined, fetcher, () => clock);
  const delay = await tracker.poll();
  assert.ok(delay >= 900_000, `expected paced delay >= 900000ms, got ${delay}`);
  assert.ok((4 * 3_600_000) / delay <= 60, "anonymous request rate must stay within 60/hour");
  tracker.stop();
});

test("restart recovery matches same-second dispatches by opaque run marker and does not guess ambiguous legacy embeds", async () => {
  const clock = Date.parse("2026-12-02T19:00:00Z");
  const createdAt = "2026-12-02T18:55:00Z";
  const startedField = `<t:${Math.floor(Date.parse(createdAt) / 1000)}:R>`;
  const channel = new FakeChannel();

  const initialTracker = new ReleaseStatusTracker(
    async () => channel,
    "tok",
    makeGitHubMock({
      runs: {
        "release.yml": [
          {
            id: 802,
            display_title: "Publish macOS release 0.2.61",
            status: "queued",
            conclusion: null,
            created_at: createdAt,
            updated_at: createdAt,
          },
        ],
      },
      jobs: {},
    }).fetcher,
    () => clock,
  );
  await initialTracker.poll();
  initialTracker.stop();
  assert.equal(channel.messages.length, 1);
  const newerMessage = channel.messages[0]!;
  assert.match(newerMessage.embeds[0]?.footer?.text ?? "", /^Ref [A-Za-z0-9_-]{12}$/);

  const restarted = new ReleaseStatusTracker(
    async () => channel,
    "tok",
    makeGitHubMock({
      runs: {
        "release.yml": [
          {
            id: 802,
            display_title: "Publish macOS release 0.2.61",
            status: "completed",
            conclusion: "success",
            created_at: createdAt,
            updated_at: "2026-12-02T19:00:00Z",
          },
          {
            id: 801,
            display_title: "Publish macOS release 0.2.61",
            status: "in_progress",
            conclusion: null,
            created_at: createdAt,
            updated_at: "2026-12-02T18:56:00Z",
          },
        ],
      },
      jobs: {
        801: [{ name: "preflight", status: "in_progress", conclusion: null }],
      },
    }).fetcher,
    () => clock,
  );
  await restarted.poll();
  restarted.stop();

  assert.equal(channel.messages.length, 2);
  assert.equal(newerMessage.embeds[0]?.title, "macOS Release v0.2.61 · Release live");
  assert.equal(newerMessage.edits.length, 1);

  const legacyChannel = new FakeChannel();
  const legacyMsg = legacyChannel.seed(legacyChannel.botId, {
    title: "macOS Release v0.2.62 · In Progress",
    description: "▱▱▱▱▱▱▱▱▱▱ 0%\n\n🔄 Preflight",
    fields: [{ name: "Started", value: startedField, inline: true }],
  });
  const ambiguous = new ReleaseStatusTracker(
    async () => legacyChannel,
    "tok",
    makeGitHubMock({
      runs: {
        "release.yml": [
          {
            id: 804,
            display_title: "Publish macOS release 0.2.62",
            status: "in_progress",
            conclusion: null,
            created_at: createdAt,
            updated_at: "2026-12-02T18:57:00Z",
          },
          {
            id: 803,
            display_title: "Publish macOS release 0.2.62",
            status: "in_progress",
            conclusion: null,
            created_at: createdAt,
            updated_at: "2026-12-02T18:56:00Z",
          },
        ],
      },
      jobs: {
        803: [{ name: "preflight", status: "in_progress", conclusion: null }],
        804: [{ name: "preflight", status: "in_progress", conclusion: null }],
      },
    }).fetcher,
    () => clock,
  );
  await ambiguous.poll();
  ambiguous.stop();
  assert.equal(legacyMsg.edits.length, 0);
  assert.equal(legacyChannel.messages.length, 3);
});

test("stop during connect or history fetch prevents further Discord or GitHub calls", async () => {
  const clock = Date.parse("2026-12-02T20:00:00Z");
  let recentCalls = 0;
  const channel: ReleaseChannel = {
    botId: "bot-1",
    recent: async () => {
      recentCalls++;
      return [];
    },
    send: async () => {
      throw new Error("should not send");
    },
  };
  let resolveConnect!: (ch: ReleaseChannel) => void;
  const { fetcher, calls } = makeGitHubMock({ runs: {}, jobs: {} });
  const tracker = new ReleaseStatusTracker(
    () => new Promise<ReleaseChannel>((resolve) => { resolveConnect = resolve; }),
    "tok",
    fetcher,
    () => clock,
  );

  const pending = tracker.poll();
  tracker.stop();
  resolveConnect(channel);
  await pending;

  assert.equal(recentCalls, 0);
  assert.equal(calls.length, 0);
});

test("active runs pushed off page 1 keep polling by run ID until terminal", async () => {
  let clock = Date.parse("2026-12-02T21:00:00Z");
  const channel = new FakeChannel();
  const activeRun: MockRun = {
    id: 901,
    display_title: "Upload iOS TestFlight build",
    status: "in_progress",
    conclusion: null,
    created_at: "2026-12-02T21:00:00Z",
    updated_at: "2026-12-02T21:00:10Z",
  };
  let byIdRun: MockRun = activeRun;
  const state: { runs: Record<string, MockRun[]>; jobs: Record<number, MockJob[]> } = {
    runs: { "ios-release.yml": [activeRun] },
    jobs: { 901: [{ name: "release", status: "in_progress", conclusion: null, steps: [] }] },
  };
  const { fetcher } = makeGitHubMock({
    ...state,
    overrides: {
      "/repos/ardia-browser/ardia/actions/runs/901": () =>
        Response.json({ event: "workflow_dispatch", ...byIdRun }),
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await tracker.poll();
  assert.equal(channel.messages.length, 1);
  assert.equal(channel.messages[0]?.embeds[0]?.title, "iOS TestFlight Release · In Progress");

  clock += 60_000;
  state.runs["ios-release.yml"] = Array.from({ length: 30 }, (_, index) => ({
    id: 1000 + index,
    display_title: "iOS release maintenance",
    status: "completed",
    conclusion: "success",
    created_at: "2026-12-02T21:01:00Z",
    updated_at: "2026-12-02T21:01:05Z",
  }));
  byIdRun = {
    ...activeRun,
    status: "completed",
    conclusion: "success",
    updated_at: "2026-12-02T21:01:00Z",
  };

  await tracker.poll();
  assert.equal(channel.messages.length, 1);
  assert.equal(channel.messages[0]?.embeds[0]?.title, "iOS TestFlight Release · TestFlight build ready");
  tracker.stop();
});

test("completed success run renders terminal status even when jobs API returns 503", async () => {
  const clock = Date.parse("2026-12-02T22:00:00Z");
  const channel = new FakeChannel();
  const { fetcher, calls } = makeGitHubMock({
    runs: {
      "android-release.yml": [
        {
          id: 951,
          display_title: "Prepare Android release draft 0.2.70",
          status: "completed",
          conclusion: "success",
          created_at: "2026-12-02T21:55:00Z",
          updated_at: "2026-12-02T22:00:00Z",
        },
      ],
    },
    jobs: {},
    overrides: {
      "/repos/ardia-browser/ardia/actions/runs/951/jobs": () => new Response("unavailable", { status: 503 }),
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await tracker.poll();
  assert.equal(channel.messages.length, 1);
  assert.equal(channel.messages[0]?.embeds[0]?.title, "Android Release v0.2.70 · Draft ready");
  assert.equal(channel.messages[0]?.embeds[0]?.description, "▰▰▰▰▰▰▰▰▰▰ 100%\n\n✅ Draft ready");
  assert.equal(calls.some((call) => call.url.includes("/runs/951/jobs")), false);
  tracker.stop();
});

test("nonce deduplication returning an older embed reconciles immediately", async () => {
  const clock = Date.parse("2026-12-02T23:00:00Z");
  const staleRecord: FakeMessageRecord = {
    id: "msg-dedup",
    authorId: "bot-user-1",
    embeds: [{ title: "Android Release v0.2.71 · Queued", description: "▱▱▱▱▱▱▱▱▱▱ 0%\n\n◻️ Preflight" }],
    edits: [],
  };
  const dedupChannel: ReleaseChannel = {
    botId: "bot-user-1",
    recent: async () => [],
    send: async () => ({
      id: staleRecord.id,
      author: { id: staleRecord.authorId },
      get embeds() {
        return staleRecord.embeds;
      },
      edit: async ({ embeds }) => {
        staleRecord.embeds = [...embeds];
        staleRecord.edits.push(...embeds);
      },
    }),
  };

  const { fetcher } = makeGitHubMock({
    runs: {
      "android-release.yml": [
        {
          id: 961,
          display_title: "Prepare Android release draft 0.2.71",
          status: "in_progress",
          conclusion: null,
          created_at: "2026-12-02T23:00:00Z",
          updated_at: "2026-12-02T23:00:10Z",
        },
      ],
    },
    jobs: {
      961: [{ name: "release", status: "in_progress", conclusion: null, steps: [] }],
    },
  });

  const tracker = new ReleaseStatusTracker(async () => dedupChannel, "tok", fetcher, () => clock);
  await tracker.poll();
  assert.equal(staleRecord.edits.length, 1);
  assert.equal(staleRecord.embeds[0]?.title, "Android Release v0.2.71 · In Progress");
  tracker.stop();
});

test("createReleaseStatusTracker paginates beyond 25 messages during restart recovery", async () => {
  const clock = Date.parse("2026-12-02T23:30:00Z");
  const createdAt = "2026-12-02T22:00:00Z";
  const targetEdits: APIEmbed[] = [];
  const page1 = Array.from({ length: 100 }, (_, i) => ({
    id: `noise-${100 - i}`,
    author: { id: "other" },
    embeds: [],
    edit: async () => {},
  }));
  const targetMsg: ReleaseMessage = {
    id: "old-release-msg",
    author: { id: "bot-1" },
    embeds: [
      {
        title: "macOS Release v0.2.72 · In Progress",
        description: "▰▰▱▱▱▱▱▱▱▱ 20%\n\n✅ Preflight",
        fields: [{ name: "Started", value: `<t:${Math.floor(Date.parse(createdAt) / 1000)}:R>`, inline: true }],
      },
    ],
    edit: async ({ embeds }) => {
      targetEdits.push(...embeds);
    },
  };
  const fetchCalls: Array<{ limit?: number; before?: string }> = [];
  const makeCollection = (items: ReleaseMessage[]) => ({
    size: items.length,
    values: () => items.values(),
    last: () => items[items.length - 1],
  });
  const fakeClient = {
    user: { id: "bot-1" },
    channels: {
      fetch: async () => ({
        type: 0,
        permissionsFor: () => ({ has: () => true }),
        messages: {
          fetch: async (opts: { limit?: number; before?: string }) => {
            fetchCalls.push(opts);
            return opts.before ? makeCollection([targetMsg]) : makeCollection(page1);
          },
        },
        send: async () => {
          throw new Error("should edit recovered message instead of sending duplicate");
        },
      }),
    },
  } as unknown as Client;

  const tracker = createReleaseStatusTracker(fakeClient, loadConfig({ GITHUB_TOKEN: "tok" }))!;
  const origFetch = globalThis.fetch;
  const { fetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 971,
          display_title: "Publish macOS release 0.2.72",
          status: "completed",
          conclusion: "success",
          created_at: createdAt,
          updated_at: "2026-12-02T23:30:00Z",
        },
      ],
    },
    jobs: {},
  });
  globalThis.fetch = fetcher;
  try {
    const trackerWithMock = new ReleaseStatusTracker(
      (tracker as unknown as { connect: () => Promise<ReleaseChannel> }).connect,
      "tok",
      fetcher,
      () => clock,
    );
    await trackerWithMock.poll();
    trackerWithMock.stop();
  } finally {
    globalThis.fetch = origFetch;
  }

  assert.equal(fetchCalls.length, 2);
  assert.equal(fetchCalls[0]?.limit, 100);
  assert.equal(fetchCalls[1]?.before, "noise-1");
  assert.equal(targetEdits.length, 1);
  assert.equal(targetEdits[0]?.title, "macOS Release v0.2.72 · Release live");
});

test("restart recovery paginates workflow runs to update an active run displaced off page 1", async () => {
  const clock = Date.parse("2026-12-03T00:00:00Z");
  const createdAt = "2026-12-02T23:00:00Z";
  const channel = new FakeChannel();

  const initial = new ReleaseStatusTracker(
    async () => channel,
    "tok",
    makeGitHubMock({
      runs: {
        "ios-release.yml": [
          {
            id: 980,
            display_title: "Upload iOS TestFlight build",
            status: "in_progress",
            conclusion: null,
            created_at: createdAt,
            updated_at: "2026-12-02T23:05:00Z",
          },
        ],
      },
      jobs: {
        980: [{ name: "release", status: "in_progress", conclusion: null, steps: [] }],
      },
    }).fetcher,
    () => clock,
  );
  await initial.poll();
  initial.stop();
  assert.equal(channel.messages.length, 1);
  assert.equal(channel.messages[0]!.embeds[0]?.title, "iOS TestFlight Release · In Progress");

  const page1Noise = Array.from({ length: 30 }, (_, index) => ({
    id: 2000 + index,
    event: "workflow_dispatch",
    display_title: "Dry run iOS build",
    status: "completed",
    conclusion: "success",
    created_at: "2026-12-02T23:40:00Z",
    updated_at: "2026-12-02T23:45:00Z",
  }));
  const page2Runs = [
    {
      id: 980,
      event: "workflow_dispatch",
      display_title: "Upload iOS TestFlight build",
      status: "completed",
      conclusion: "success",
      created_at: createdAt,
      updated_at: "2026-12-02T23:50:00Z",
    },
  ];
  let page2Fetches = 0;
  const fetcher: typeof fetch = async (input) => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
    if (url.pathname.endsWith("/actions/workflows/ios-release.yml/runs")) {
      const page = url.searchParams.get("page");
      if (page === "2") {
        page2Fetches++;
        return Response.json({ workflow_runs: page2Runs });
      }
      return Response.json({ workflow_runs: page1Noise });
    }
    return Response.json({ workflow_runs: [] });
  };

  const restarted = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await restarted.poll();
  await restarted.poll();
  restarted.stop();

  assert.equal(page2Fetches, 1);
  assert.equal(channel.messages.length, 1);
  assert.equal(channel.messages[0]!.embeds[0]?.title, "iOS TestFlight Release · TestFlight build ready");
});

test("ambiguous legacy embed stays unclaimed after one same-second run becomes tracked", async () => {
  const clock = Date.parse("2026-12-03T01:00:00Z");
  const createdAt = "2026-12-03T00:55:00Z";
  const startedField = `<t:${Math.floor(Date.parse(createdAt) / 1000)}:R>`;
  const channel = new FakeChannel();
  const legacyMsg = channel.seed(channel.botId, {
    title: "macOS Release v0.2.73 · In Progress",
    description: "▱▱▱▱▱▱▱▱▱▱ 0%\n\n🔄 Preflight",
    fields: [{ name: "Started", value: startedField, inline: true }],
  });

  let runBFails = true;
  const { fetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 982,
          display_title: "Publish macOS release 0.2.73",
          status: "in_progress",
          conclusion: null,
          created_at: createdAt,
          updated_at: "2026-12-03T00:57:00Z",
        },
        {
          id: 981,
          display_title: "Publish macOS release 0.2.73",
          status: "in_progress",
          conclusion: null,
          created_at: createdAt,
          updated_at: "2026-12-03T00:56:00Z",
        },
      ],
    },
    jobs: {
      981: [{ name: "preflight", status: "in_progress", conclusion: null }],
      982: [{ name: "preflight", status: "in_progress", conclusion: null }],
    },
    overrides: {
      "/repos/ardia-browser/ardia/actions/runs/982/jobs": () => {
        if (runBFails) {
          runBFails = false;
          return new Response("unavailable", { status: 503 });
        }
        return Response.json({ jobs: [{ name: "preflight", status: "in_progress", conclusion: null }] });
      },
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await tracker.poll();
  await tracker.poll();
  tracker.stop();

  assert.equal(legacyMsg.edits.length, 0);
  assert.equal(channel.messages.length, 3);
});

test("failed Android and iOS runs render Release paused when jobs return 503 and refine on retry", async () => {
  const clock = Date.parse("2026-12-03T02:00:00Z");
  const channel = new FakeChannel();
  let failJobs = true;
  const { fetcher } = makeGitHubMock({
    runs: {
      "android-release.yml": [
        {
          id: 985,
          display_title: "Prepare Android release draft 0.2.74",
          status: "completed",
          conclusion: "failure",
          created_at: "2026-12-03T01:55:00Z",
          updated_at: "2026-12-03T02:00:00Z",
        },
      ],
      "release.yml": [
        {
          id: 986,
          display_title: "Publish macOS release 0.2.74",
          status: "completed",
          conclusion: "failure",
          created_at: "2026-12-03T01:55:00Z",
          updated_at: "2026-12-03T02:00:00Z",
        },
      ],
    },
    jobs: {},
    overrides: {
      "/repos/ardia-browser/ardia/actions/runs/985/jobs": () => {
        if (failJobs) return new Response("unavailable", { status: 503 });
        return Response.json({
          jobs: [
            {
              name: "release",
              status: "completed",
              conclusion: "failure",
              steps: [
                { name: "Commit, version and tag", status: "completed", conclusion: "success" },
                { name: "Build the release APK (lab off, sync not offered)", status: "completed", conclusion: "success" },
              ],
            },
          ],
        });
      },
      "/repos/ardia-browser/ardia/actions/runs/986/jobs": () => {
        if (failJobs) return new Response("unavailable", { status: 503 });
        return Response.json({
          jobs: [{ name: "publish", status: "completed", conclusion: "success" }],
        });
      },
    },
  });

  const tracker = new ReleaseStatusTracker(async () => channel, "tok", fetcher, () => clock);
  await tracker.poll();
  assert.equal(channel.messages.length, 1);
  const androidMsg = channel.messages[0]!;
  assert.equal(androidMsg.embeds[0]?.title, "Android Release v0.2.74 · Release paused");
  assert.match(androidMsg.embeds[0]?.description ?? "", /^▱{10} 0%/);

  failJobs = false;
  await tracker.poll();
  tracker.stop();

  assert.equal(channel.messages.length, 2);
  assert.match(androidMsg.embeds[0]?.description ?? "", /^▰{4}▱{6} 40%/);
  const macMsg = channel.messages.find((msg) => msg !== androidMsg);
  assert.equal(macMsg?.embeds[0]?.title, "macOS Release v0.2.74 · Release live");
});

test("all workflow lists are fetched before job details consume remaining anonymous quota", async () => {
  const clock = Date.parse("2026-12-03T03:00:00Z");
  const resetSeconds = Math.floor((clock + 1_800_000) / 1_000);
  const channel = new FakeChannel();
  let remaining = 6;
  const { fetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        { id: 991, display_title: "Publish macOS release 0.2.75", status: "in_progress", conclusion: null, created_at: "2026-12-03T02:55:00Z", updated_at: "2026-12-03T03:00:00Z" },
        { id: 992, display_title: "Publish macOS release 0.2.76", status: "in_progress", conclusion: null, created_at: "2026-12-03T02:56:00Z", updated_at: "2026-12-03T03:00:00Z" },
        { id: 993, display_title: "Publish macOS release 0.2.77", status: "in_progress", conclusion: null, created_at: "2026-12-03T02:57:00Z", updated_at: "2026-12-03T03:00:00Z" },
        { id: 994, display_title: "Publish macOS release 0.2.78", status: "in_progress", conclusion: null, created_at: "2026-12-03T02:58:00Z", updated_at: "2026-12-03T03:00:00Z" },
      ],
      "android-release.yml": [
        { id: 995, display_title: "Prepare Android release draft 0.2.75", status: "completed", conclusion: "success", created_at: "2026-12-03T02:55:00Z", updated_at: "2026-12-03T03:00:00Z" },
      ],
    },
    jobs: {
      991: [{ name: "preflight", status: "in_progress", conclusion: null }],
      992: [{ name: "preflight", status: "in_progress", conclusion: null }],
      993: [{ name: "preflight", status: "in_progress", conclusion: null }],
      994: [{ name: "preflight", status: "in_progress", conclusion: null }],
    },
  });

  const quotaFetcher: typeof fetch = async (input, init) => {
    const response = await fetcher(input, init);
    remaining = Math.max(0, remaining - 1);
    const headers = new Headers(response.headers);
    headers.set("X-RateLimit-Remaining", String(remaining));
    headers.set("X-RateLimit-Reset", String(resetSeconds));
    return new Response(response.body, { status: response.status, headers });
  };

  const tracker = new ReleaseStatusTracker(async () => channel, undefined, quotaFetcher, () => clock);
  await tracker.poll();
  tracker.stop();

  assert.ok(
    channel.messages.some((msg) => msg.embeds[0]?.title === "Android Release v0.2.75 · Draft ready"),
    "Android workflow list must still be polled before macOS job reads exhaust quota",
  );
});

test("stop during nonce-deduplicated send skips reconciliation edit, and edit failures retry cleanly", async () => {
  const clock = Date.parse("2026-12-03T04:00:00Z");
  const createdAt = "2026-12-03T03:55:00Z";
  const staleEmbed: APIEmbed = {
    title: "macOS Release v0.2.79 · Queued",
    description: "▱▱▱▱▱▱▱▱▱▱ 0%\n\n◻️ Preflight",
    fields: [{ name: "Started", value: `<t:${Math.floor(Date.parse(createdAt) / 1000)}:R>`, inline: true }],
  };

  let stopEdits = 0;
  let releaseSend!: () => void;
  const sendStarted = new Promise<void>((resolve) => {
    releaseSend = resolve;
  });
  let finishSend!: () => void;
  const sendGate = new Promise<void>((resolve) => {
    finishSend = resolve;
  });
  const stopChannel: ReleaseChannel = {
    botId: "bot-1",
    recent: async () => [],
    send: async () => {
      releaseSend();
      await sendGate;
      return {
        id: "dedup-stop",
        author: { id: "bot-1" },
        embeds: [staleEmbed],
        edit: async () => {
          stopEdits++;
        },
      };
    },
  };
  const { fetcher: stopFetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 997,
          display_title: "Publish macOS release 0.2.79",
          status: "completed",
          conclusion: "success",
          created_at: createdAt,
          updated_at: "2026-12-03T04:00:00Z",
        },
      ],
    },
    jobs: {},
  });
  const stopTracker = new ReleaseStatusTracker(async () => stopChannel, "tok", stopFetcher, () => clock);
  const pollPromise = stopTracker.poll();
  await sendStarted;
  stopTracker.stop();
  finishSend();
  await pollPromise;
  assert.equal(stopEdits, 0);

  let editAttempts = 0;
  let reconciledEmbed: APIEmbed | undefined;
  const retryChannel: ReleaseChannel = {
    botId: "bot-1",
    recent: async () => [],
    send: async () => ({
      id: "dedup-retry",
      author: { id: "bot-1" },
      embeds: [staleEmbed],
      edit: async ({ embeds }) => {
        editAttempts++;
        if (editAttempts === 1) throw new Error("transient discord edit error");
        reconciledEmbed = embeds[0];
      },
    }),
  };
  const { fetcher: retryFetcher } = makeGitHubMock({
    runs: {
      "release.yml": [
        {
          id: 998,
          display_title: "Publish macOS release 0.2.79",
          status: "completed",
          conclusion: "success",
          created_at: createdAt,
          updated_at: "2026-12-03T04:00:00Z",
        },
      ],
    },
    jobs: {},
  });
  const retryTracker = new ReleaseStatusTracker(async () => retryChannel, "tok", retryFetcher, () => clock);
  await retryTracker.poll();
  assert.equal(editAttempts, 1);
  assert.equal(reconciledEmbed, undefined);
  await retryTracker.poll();
  retryTracker.stop();
  assert.equal(editAttempts, 2);
  assert.equal(reconciledEmbed?.title, "macOS Release v0.2.79 · Release live");
});
