import { createMCPClient, type MCPClient } from "@ai-sdk/mcp";
import { tool, type ToolSet } from "ai";
import { z } from "zod";
import type { BotConfig } from "./config.js";
import { recordToolCall } from "./telemetry.js";

const MAX_TOOL_OUTPUT_CHARS = 24_000;

interface RemoteToolEntry {
  execute?: (input: unknown, options?: unknown) => PromiseLike<unknown> | unknown;
}

function formatMcpResult(result: unknown): string {
  if (typeof result === "string") {
    return result.slice(0, MAX_TOOL_OUTPUT_CHARS);
  }
  if (result && typeof result === "object" && "content" in result) {
    const content = (result as { content?: unknown }).content;
    if (Array.isArray(content)) {
      const text = content
        .map((item) => {
          if (item && typeof item === "object" && "text" in item && typeof item.text === "string") {
            return item.text;
          }
          return JSON.stringify(item);
        })
        .join("\n\n");
      return text.slice(0, MAX_TOOL_OUTPUT_CHARS);
    }
  }
  return JSON.stringify(result).slice(0, MAX_TOOL_OUTPUT_CHARS);
}

export class DeepWikiClient {
  private readonly url: string;
  private readonly repoName: string;
  private client: MCPClient | undefined;
  private remoteTools: Record<string, RemoteToolEntry> | undefined;
  private connecting: Promise<void> | undefined;

  constructor(config: BotConfig) {
    this.url = config.deepwikiMcpUrl;
    this.repoName = config.deepwikiRepo;
  }

  private async ensureConnected(): Promise<Record<string, RemoteToolEntry>> {
    if (this.client && this.remoteTools) {
      return this.remoteTools;
    }
    if (!this.connecting) {
      this.connecting = (async () => {
        const client = await createMCPClient({
          transport: {
            type: "http",
            url: this.url,
          },
        });
        const tools = (await client.tools()) as unknown as Record<string, RemoteToolEntry>;
        this.client = client;
        this.remoteTools = tools;
      })();
    }
    try {
      await this.connecting;
    } finally {
      this.connecting = undefined;
    }
    return this.remoteTools!;
  }

  private async reset(): Promise<void> {
    const old = this.client;
    this.client = undefined;
    this.remoteTools = undefined;
    if (old) {
      await old.close().catch(() => undefined);
    }
  }

  async callRemote(toolName: string, input: Record<string, unknown>): Promise<string> {
    const started = Date.now();
    try {
      const result = await this.callWithReconnect(toolName, input);
      recordToolCall(toolName, "ok", Date.now() - started);
      return result;
    } catch (error) {
      recordToolCall(toolName, "error", Date.now() - started);
      throw error;
    }
  }

  private async callWithReconnect(toolName: string, input: Record<string, unknown>): Promise<string> {
    for (let attempt = 0; attempt < 2; attempt++) {
      try {
        const tools = await this.ensureConnected();
        const remote = tools[toolName];
        if (!remote?.execute) {
          throw new Error(`DeepWiki MCP tool "${toolName}" is not available`);
        }
        const raw = await remote.execute(input, {
          toolCallId: `deepwiki-${toolName}-${Date.now()}`,
          messages: [],
        });
        return formatMcpResult(raw);
      } catch (error) {
        if (attempt === 0) {
          await this.reset();
          continue;
        }
        throw error;
      }
    }
    throw new Error(`DeepWiki MCP tool "${toolName}" failed after retry`);
  }

  createAiTools(): ToolSet {
    return {
      ask_wiki_question: tool({
        description:
          "Ask DeepWiki a specific question about the Ardia browser repository to check whether a feature exists, how users use it, shortcuts, settings, or platform support.",
        inputSchema: z.object({
          question: z.string().min(1).describe("The question to ask about Ardia"),
        }),
        execute: async ({ question }) => {
          return this.callRemote("ask_wiki_question", {
            repoName: this.repoName,
            question,
          });
        },
      }),
      read_wiki_structure: tool({
        description:
          "List the documentation topics available in DeepWiki for the Ardia browser repository.",
        inputSchema: z.object({}),
        execute: async () => {
          return this.callRemote("read_wiki_structure", {
            repoName: this.repoName,
          });
        },
      }),
      read_wiki_contents: tool({
        description:
          "Read detailed DeepWiki documentation for the Ardia browser repository when ask_wiki_question needs more context.",
        inputSchema: z.object({}),
        execute: async () => {
          return this.callRemote("read_wiki_contents", {
            repoName: this.repoName,
          });
        },
      }),
    };
  }

  async close(): Promise<void> {
    await this.reset();
  }
}
