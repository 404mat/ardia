export const DEFAULT_COMMAND: readonly string[] = ["opencode", "run", "--format", "json"];
export const COMMAND_KEY = "command";
export const MAX_LINE = 1024 * 1024;
export const MAX_LOG = 500;

export type TabContext = {
  id: string;
  url: string;
  title: string;
  profileName?: string;
  loading?: boolean;
} | null;

export type ChatEvent =
  | { kind: "text"; text: string }
  | { kind: "tool"; text: string }
  | { kind: "error"; text: string }
  | { kind: "done" };

export type Message = { role: "user" | "assistant"; text: string; error?: boolean };

export function commandFor(stored: unknown): string[] {
  if (Array.isArray(stored) && stored.length > 0 && stored.every((part) => typeof part === "string" && part.length > 0)) {
    return stored as string[];
  }
  return [...DEFAULT_COMMAND];
}

export function hostOf(url: string): string {
  const match = /^[a-z][a-z0-9+.-]*:\/\/([^/?#]+)/i.exec(url);
  return match ? match[1] : url;
}

export function promptWithContext(prompt: string, tab: TabContext): string {
  if (!tab || !tab.url) return prompt;
  const title = tab.title ? ` (${tab.title.replace(/[\r\n]+/g, " ")})` : "";
  return `${prompt.replace(/[\r\n]+/g, " ")} [The user is looking at ${tab.url}${title}.]`;
}

export class LineSplitter {
  private rest = "";

  push(chunk: string): string[] {
    this.rest += chunk;
    const lines = this.rest.split("\n");
    this.rest = lines.pop() ?? "";
    if (this.rest.length > MAX_LINE) this.rest = "";
    return lines.map((line) => line.trim()).filter((line) => line.length > 0);
  }

  finish(): string[] {
    const last = this.rest.trim();
    this.rest = "";
    return last ? [last] : [];
  }
}

function textOf(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

export function parseEvent(line: string): ChatEvent | null {
  let event: any;
  try {
    event = JSON.parse(line);
  } catch {
    return { kind: "text", text: `${line}\n` };
  }
  if (!event || typeof event !== "object") return null;
  const part = event.part ?? event.properties?.part ?? {};
  const type = String(event.type ?? part.type ?? "");
  if (type === "error" || event.error) {
    const message = textOf(event.error?.message) ?? textOf(event.error) ?? textOf(event.message) ?? "OpenCode reported an error.";
    return { kind: "error", text: message };
  }
  if (type === "text" || part.type === "text" || type === "message.part.updated") {
    const text = textOf(part.text) ?? textOf(event.text) ?? textOf(event.delta);
    return text === null ? null : { kind: "text", text };
  }
  if (type === "tool_use" || type === "tool" || part.type === "tool") {
    const tool = textOf(part.tool) ?? "tool";
    const title = textOf(part.state?.title) ?? textOf(part.state?.status) ?? "";
    return { kind: "tool", text: title ? `${tool}: ${title}` : tool };
  }
  if (type === "step_finish" || type === "done" || type === "finish") return { kind: "done" };
  return null;
}

export function appendAssistant(messages: Message[], text: string, error = false): Message[] {
  const last = messages[messages.length - 1];
  if (last && last.role === "assistant" && !last.error && !error) {
    return [...messages.slice(0, -1), { ...last, text: last.text + text }];
  }
  return [...messages, { role: "assistant", text, error }];
}

export function appendLog(log: string[], line: string): string[] {
  const next = [...log, line];
  return next.length > MAX_LOG ? next.slice(next.length - MAX_LOG) : next;
}
