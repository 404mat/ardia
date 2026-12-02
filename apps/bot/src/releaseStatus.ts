import { createHash } from "node:crypto";
import {
  ChannelType,
  DiscordAPIError,
  PermissionFlagsBits,
  RESTJSONErrorCodes,
  type APIEmbed,
  type Client,
  type MessageCreateOptions,
} from "discord.js";
import { z } from "zod";
import type { BotConfig } from "./config.js";
import { REPOSITORY } from "./repository.js";

const RELEASE_NOTES = "https://ardia.dev/release-notes";
const WORKFLOWS = ["release.yml", "ios-release.yml", "android-release.yml"] as const;
const PUBLIC_VERSION = /^v?(\d{1,3}\.\d{1,3}\.\d{1,4}(?:-nightly\.\d{1,4})?)$/;
const QUEUED_STATUSES = new Set(["queued", "requested", "pending", "waiting"]);
const NO_JOBS_YET_STATUSES = new Set(["queued", "requested", "pending"]);

type Workflow = (typeof WORKFLOWS)[number];
type Stage = readonly [label: string, ...checks: (readonly [job: string, step?: string])[]];

export interface ReleaseKind {
  workflow: Workflow;
  marker: string;
  title: string;
  success: string;
  stages: readonly Stage[];
}

export const RELEASE_KINDS: readonly ReleaseKind[] = [
  {
    workflow: "release.yml",
    marker: "Publish macOS release",
    title: "macOS Release",
    success: "Release live",
    stages: [
      ["Preflight", ["preflight"]],
      ["Build & Checks", ["build"], ["checks"]],
      ["Sign & Notarize", ["sign"]],
      ["Verification", ["gpui-smoke"]],
      ["Publish", ["publish"]],
    ],
  },
  {
    workflow: "ios-release.yml",
    marker: "Upload iOS TestFlight build",
    title: "iOS TestFlight Release",
    success: "TestFlight build ready",
    stages: [
      ["Preflight", ["release", "Build number"]],
      ["Build, Sign & Upload", ["release", "Archive, sign, upload"]],
      ["Verification", ["release", "Wait for App Store Connect to process the build"]],
    ],
  },
  {
    workflow: "ios-release.yml",
    marker: "Submit iOS App Store release",
    title: "iOS App Store Release",
    success: "Submitted for review",
    stages: [
      ["Preflight", ["app-store", "Preflight"]],
      ["Submission", ["app-store", "Submit for App Review"]],
    ],
  },
  {
    workflow: "ios-release.yml",
    marker: "Submit iOS TestFlight build for beta review",
    title: "iOS TestFlight Beta",
    success: "Submitted for beta review",
    stages: [["Submission", ["public-link", "Public test link"]]],
  },
  {
    workflow: "android-release.yml",
    marker: "Prepare Android release draft",
    title: "Android Release",
    success: "Draft ready",
    stages: [
      ["Preflight", ["release", "Commit, version and tag"]],
      ["Build", ["release", "Build the release APK (lab off, sync not offered)"]],
      ["Signing", ["release", "Sign with the release key"]],
      ["Verification", ["release", "Check the signed APK"]],
      ["Prepare Draft", ["release", "Attach to a draft prerelease (never published here)"]],
    ],
  },
];

const workflowRun = z.object({
  id: z.int().positive(),
  event: z.string(),
  display_title: z.string(),
  status: z.string(),
  conclusion: z.string().nullable(),
  created_at: z.iso.datetime(),
  updated_at: z.iso.datetime(),
});
const workflowRuns = z.object({ workflow_runs: z.array(workflowRun) });
type Run = z.infer<typeof workflowRun>;

const checkStatus = z.object({
  status: z.string(),
  conclusion: z.string().nullable(),
});
const workflowJobs = z.object({
  jobs: z.array(checkStatus.extend({
    name: z.string(),
    steps: z.array(checkStatus.extend({ name: z.string() })).nullish(),
  })),
});
type Jobs = z.infer<typeof workflowJobs>["jobs"];

interface MatchedRelease {
  kind: ReleaseKind;
  version?: string;
}

function matchRelease(workflow: Workflow, run: Run): MatchedRelease | undefined {
  if (run.event !== "workflow_dispatch") return;
  const title = run.display_title.trim();
  for (const kind of RELEASE_KINDS) {
    if (kind.workflow !== workflow) continue;
    if (title === kind.marker) return { kind };
    if (title.startsWith(`${kind.marker} `)) {
      const matched = PUBLIC_VERSION.exec(title.slice(kind.marker.length + 1).trim());
      return { kind, version: matched?.[1] };
    }
  }
}

function releaseHeading(kind: ReleaseKind, version?: string): string {
  return version ? `${kind.title} v${version}` : kind.title;
}

function stageState(stage: Stage, jobs: Jobs): "done" | "active" | "waiting" {
  const [, ...checks] = stage;
  const states = checks.map(([jobName, stepName]) => {
    const job = jobs.find(({ name }) => name === jobName);
    return stepName ? job?.steps?.find(({ name }) => name === stepName) : job;
  });
  const isDone = (state: { status: string; conclusion: string | null } | undefined) =>
    state?.status === "completed" && state.conclusion === "success";
  if (states.every(isDone)) return "done";
  if (states.some((state) => state?.status === "in_progress" || isDone(state))) return "active";
  return "waiting";
}

function resolveStages(kind: ReleaseKind, run: Run, jobs: Jobs): Array<{ label: string; state: "done" | "active" | "waiting" }> {
  const resolved = kind.stages.map((stage) => ({ label: stage[0], state: stageState(stage, jobs) }));
  if (run.status !== "in_progress") return resolved;
  const activeJobs = new Set(jobs.filter((job) => job.status === "in_progress").map((job) => job.name));
  for (const jobName of activeJobs) {
    const indices: number[] = [];
    kind.stages.forEach((stage, index) => {
      const [, ...checks] = stage;
      if (checks.every(([job, step]) => job === jobName && step !== undefined)) {
        indices.push(index);
      }
    });
    if (indices.length === 0) continue;
    if (indices.some((index) => resolved[index]?.state === "active")) continue;
    const nextWaiting = indices.find((index) => resolved[index]?.state === "waiting");
    if (nextWaiting !== undefined && resolved[nextWaiting]) {
      resolved[nextWaiting].state = "active";
    }
  }
  return resolved;
}

function releaseSnapshot(matched: MatchedRelease, run: Run, jobs: Jobs): { embed: APIEmbed; terminal: boolean } {
  const { kind, version } = matched;
  const published = kind.workflow === "release.yml" && jobs.some(
    (job) => job.name === "publish" && job.status === "completed" && job.conclusion === "success",
  );
  const terminal = published || run.status === "completed";
  const success = published || (terminal && run.conclusion === "success");
  const paused = terminal && !success;
  const queued = QUEUED_STATUSES.has(run.status);
  const label = success ? kind.success : paused ? "Release paused" : queued ? "Queued" : "In Progress";
  const stages = resolveStages(kind, run, jobs);
  const finished = stages.filter((stage) => stage.state === "done").length;
  const percent = success ? 100 : Math.min(99, Math.floor(finished * 100 / stages.length));
  const filled = Math.floor(percent / 10);
  const bar = `${"▰".repeat(filled)}${"▱".repeat(10 - filled)} ${percent}%`;
  const markers = { done: "✅", active: "🔄", waiting: "◻️" };
  const summary = success
    ? [`✅ ${kind.success}`, ...(kind.workflow === "release.yml" ? [`[Release notes](${RELEASE_NOTES})`] : [])]
    : paused
      ? ["⚠️ Release paused"]
      : stages.map((stage) => `${markers[stage.state]} ${stage.label}`);
  return {
    embed: {
      title: `${releaseHeading(kind, version)} · ${label}`,
      description: [bar, "", ...summary].join("\n"),
      color: success ? 0x2ba56c : paused ? 0xd89424 : 0x5865f2,
      fields: [{ name: "Started", value: startedAt(run), inline: true }],
    },
    terminal,
  };
}

function startedAt(run: Run): string {
  return `<t:${Math.floor(Date.parse(run.created_at) / 1000)}:R>`;
}

export type ReleaseMessage = {
  id: string;
  author: { id: string };
  embeds: readonly { title?: string | null; description?: string | null; fields?: APIEmbed["fields"] }[];
  edit(options: { embeds: APIEmbed[] }): Promise<unknown>;
};

export interface ReleaseChannel {
  botId: string;
  recent(): Promise<Iterable<ReleaseMessage>>;
  send(options: MessageCreateOptions): Promise<ReleaseMessage>;
}

interface PostedRelease {
  message: ReleaseMessage;
  status: string;
  completedAt?: string;
}

interface CacheEntry<T> {
  etag: string | null;
  value: T;
}

class GitHubReleases {
  private readonly runs = new Map<Workflow, CacheEntry<Run[]>>();
  private readonly jobs = new Map<number, CacheEntry<Jobs>>();
  private blockedUntil = 0;
  private consecutiveLimits = 0;

  constructor(
    private readonly fetcher: typeof fetch,
    private readonly now: () => number,
    private readonly signal: AbortSignal,
    private readonly token?: string,
  ) {}

  get remainingBackoff(): number {
    return Math.max(0, this.blockedUntil - this.now());
  }

  list(workflow: Workflow): Promise<Run[] | undefined> {
    return this.read(
      workflow,
      `/actions/workflows/${workflow}/runs?event=workflow_dispatch&per_page=30`,
      this.runs,
      (body) => workflowRuns.parse(body).workflow_runs,
    );
  }

  listJobs(id: number): Promise<Jobs | undefined> {
    return this.read(
      id,
      `/actions/runs/${id}/jobs?filter=latest&per_page=100`,
      this.jobs,
      (body) => workflowJobs.parse(body).jobs,
    );
  }

  rememberRuns(ids: ReadonlySet<number>): void {
    for (const id of this.jobs.keys()) {
      if (!ids.has(id)) this.jobs.delete(id);
    }
  }

  private async read<K, T>(
    key: K,
    path: string,
    cache: Map<K, CacheEntry<T>>,
    parse: (body: unknown) => T,
  ): Promise<T | undefined> {
    if (this.signal.aborted || this.remainingBackoff > 0) return;
    const cached = cache.get(key);
    const headers = new Headers({
      Accept: "application/vnd.github+json",
      "User-Agent": "Ardia-Discord-Bot",
    });
    if (this.token) headers.set("Authorization", `Bearer ${this.token}`);
    if (cached?.etag) headers.set("If-None-Match", cached.etag);

    try {
      const response = await this.fetcher(`https://api.github.com/repos/${REPOSITORY}${path}`, {
        headers,
        redirect: "error",
        signal: AbortSignal.any([this.signal, AbortSignal.timeout(8_000)]),
      });
      if (response.status === 403 || response.status === 429) {
        this.backOff(response.headers);
        await response.body?.cancel();
        return;
      }
      if (response.status === 304) {
        this.consecutiveLimits = 0;
        this.noteExhaustedQuota(response.headers);
        await response.body?.cancel();
        return cached?.value;
      }
      if (!response.ok) {
        await response.body?.cancel();
        return;
      }
      this.consecutiveLimits = 0;
      this.noteExhaustedQuota(response.headers);
      const value = parse(await response.json());
      cache.set(key, { value, etag: response.headers.get("ETag") });
      return value;
    } catch {
      if (!this.signal.aborted) console.warn("Could not refresh release status from GitHub");
    }
  }

  private noteExhaustedQuota(headers: Headers): void {
    if (headers.get("X-RateLimit-Remaining") !== "0") return;
    const resetAt = Number(headers.get("X-RateLimit-Reset")) * 1_000;
    if (Number.isFinite(resetAt) && resetAt > this.now()) {
      this.blockedUntil = Math.max(this.blockedUntil, resetAt);
    }
  }

  private backOff(headers: Headers): void {
    const now = this.now();
    const header = headers.get("Retry-After")?.trim();
    const retryAt = header && /^\d+$/.test(header) ? now + Number(header) * 1_000 : Date.parse(header ?? "");
    const resetAt = headers.get("X-RateLimit-Remaining") === "0"
      ? Number(headers.get("X-RateLimit-Reset")) * 1_000
      : 0;
    const fallback = Math.min(15 * 60_000, 60_000 * 2 ** this.consecutiveLimits);
    this.consecutiveLimits++;
    const until = Math.max(retryAt || 0, resetAt || 0);
    this.blockedUntil = Number.isFinite(until) && until > now ? until : now + fallback;
  }
}

function messageKey(embed: ReleaseMessage["embeds"][number]): string | undefined {
  const title = embed.title;
  if (!title) return;
  const separator = title.indexOf(" · ");
  if (separator <= 0) return;
  const heading = title.slice(0, separator);
  const kind = RELEASE_KINDS.find((entry) => {
    if (heading === entry.title) return true;
    if (!heading.startsWith(`${entry.title} v`)) return false;
    return PUBLIC_VERSION.test(heading.slice(entry.title.length + 2));
  });
  const started = embed.fields?.find((field) => field.name === "Started")?.value;
  if (kind && started) return `${heading} ${started}`;
}

function messageStatus(embed: ReleaseMessage["embeds"][number]): string {
  return JSON.stringify([embed.title, embed.description]);
}

export class ReleaseStatusTracker {
  private readonly controller = new AbortController();
  private readonly api: GitHubReleases;
  private readonly started: number;
  private readonly messages = new Map<number, PostedRelease>();
  private readonly recentMessages = new Map<string, PostedRelease[]>();
  private readonly activeWorkflows = new Set<Workflow>();
  private channel?: ReleaseChannel;
  private timer?: ReturnType<typeof setTimeout>;
  private polling?: Promise<number>;
  private startedPolling = false;

  constructor(
    private readonly connect: () => Promise<ReleaseChannel>,
    private readonly token?: string,
    fetcher = fetch,
    private readonly now = Date.now,
  ) {
    this.api = new GitHubReleases(fetcher, now, this.controller.signal, token);
    this.started = Math.floor(now() / 1_000) * 1_000;
  }

  start(): void {
    if (this.startedPolling || this.controller.signal.aborted) return;
    this.startedPolling = true;
    const tick = async () => {
      const delay = await this.poll();
      if (!this.controller.signal.aborted) {
        this.timer = setTimeout(() => void tick(), Math.min(delay, 2_147_483_647));
        this.timer.unref?.();
      }
    };
    void tick();
  }

  stop(): void {
    this.controller.abort();
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  poll(): Promise<number> {
    this.polling ??= this.refresh().catch(() => {
      if (!this.controller.signal.aborted) console.warn("Could not update Discord release status");
    }).then(() => {
      this.polling = undefined;
      const interval = this.activeWorkflows.size ? (this.token ? 20_000 : 120_000) : (this.token ? 60_000 : 300_000);
      return Math.max(interval, this.api.remainingBackoff);
    });
    return this.polling;
  }

  private async refresh(): Promise<void> {
    if (this.controller.signal.aborted || this.api.remainingBackoff > 0) return;
    if (!this.channel) {
      const channel = await this.connect();
      const managedIds = new Set([...this.messages.values()].map(({ message }) => message.id));
      this.recentMessages.clear();
      for (const message of await channel.recent()) {
        const embed = message.embeds[0];
        if (!embed || message.author.id !== channel.botId || managedIds.has(message.id)) continue;
        const key = messageKey(embed);
        if (!key) continue;
        const recovered = this.recentMessages.get(key) ?? [];
        recovered.push({ message, status: messageStatus(embed) });
        this.recentMessages.set(key, recovered);
      }
      this.channel = channel;
    }

    const seen = new Set<number>();
    let listedWorkflows = 0;
    for (const workflow of WORKFLOWS) {
      const runs = await this.api.list(workflow);
      if (this.controller.signal.aborted) return;
      if (!runs) continue;
      listedWorkflows++;
      let active = false;
      for (const run of runs.toReversed()) {
        const matched = matchRelease(workflow, run);
        if (!matched) continue;
        seen.add(run.id);
        const key = `${releaseHeading(matched.kind, matched.version)} ${startedAt(run)}`;
        const terminal = run.status === "completed";
        const posted = this.messages.get(run.id) ?? this.recentMessages.get(key)?.pop();
        if (posted) this.messages.set(run.id, posted);
        if (terminal && !posted && Date.parse(run.updated_at) < this.started) continue;
        if (terminal && posted?.completedAt === run.updated_at) continue;
        if (posted) posted.completedAt = undefined;
        const jobs = NO_JOBS_YET_STATUSES.has(run.status) ? [] : await this.api.listJobs(run.id);
        if (this.controller.signal.aborted) return;
        if (!jobs) {
          active ||= !terminal;
          continue;
        }
        const snapshot = releaseSnapshot(matched, run, jobs);
        active ||= !snapshot.terminal;
        await this.show(run, posted, snapshot.embed);
      }
      if (active) this.activeWorkflows.add(workflow);
      else this.activeWorkflows.delete(workflow);
    }
    if (listedWorkflows === WORKFLOWS.length) {
      this.api.rememberRuns(seen);
      for (const id of this.messages.keys()) {
        if (!seen.has(id)) this.messages.delete(id);
      }
    }
  }

  private async show(run: Run, stored: PostedRelease | undefined, embed: APIEmbed): Promise<void> {
    const status = messageStatus(embed);
    const completedAt = run.status === "completed" ? run.updated_at : undefined;
    if (stored?.status === status) {
      stored.completedAt = completedAt;
      return;
    }
    embed.fields?.push({ name: "Updated", value: `<t:${Math.floor(this.now() / 1000)}:R>`, inline: true });
    try {
      if (stored) {
        await stored.message.edit({ embeds: [embed] });
        stored.status = status;
        stored.completedAt = completedAt;
      } else if (this.channel) {
        const nonce = createHash("sha256").update(`ardia-release/${run.id}`).digest("base64url").slice(0, 24);
        const message = await this.channel.send({ embeds: [embed], nonce, enforceNonce: true, allowedMentions: { parse: [] } });
        this.messages.set(run.id, { message, status, completedAt });
      }
    } catch (error) {
      if (stored && error instanceof DiscordAPIError && error.code === RESTJSONErrorCodes.UnknownMessage) {
        this.messages.delete(run.id);
        return;
      }
      this.channel = undefined;
      throw error;
    }
  }
}

export function createReleaseStatusTracker(client: Client, config: BotConfig): ReleaseStatusTracker | undefined {
  if (!config.releaseStatusEnabled || !config.releaseChannelId) return;
  return new ReleaseStatusTracker(async () => {
    const channel = await client.channels.fetch(config.releaseChannelId);
    if (!client.user || (channel?.type !== ChannelType.GuildText && channel?.type !== ChannelType.GuildAnnouncement)) {
      throw new Error("Release status channel is unavailable");
    }
    const permissions = channel.permissionsFor(client.user);
    if (!permissions?.has([
      PermissionFlagsBits.ViewChannel,
      PermissionFlagsBits.ReadMessageHistory,
      PermissionFlagsBits.SendMessages,
      PermissionFlagsBits.EmbedLinks,
    ])) {
      throw new Error("Discord release status channel permissions are incomplete");
    }
    return {
      botId: client.user.id,
      recent: async () => (await channel.messages.fetch({ limit: 25 })).values(),
      send: (options) => channel.send(options),
    };
  }, config.githubToken);
}
