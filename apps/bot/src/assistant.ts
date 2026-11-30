import { SpanStatusCode } from "@opentelemetry/api";
import { stepCountIs, streamText, type LanguageModel, type ModelMessage } from "ai";
import type { BotConfig } from "./config.js";
import type { DeepWikiClient } from "./deepwiki.js";
import { getBotTracer, recordAnswerAnalytics } from "./telemetry.js";

export const SYSTEM_PROMPT = [
  "You are Ardia's helpful support assistant on Discord.",
  "Your job is to solve everyday user questions about using the Ardia browser (macOS, Windows, Linux, iOS, and Android).",
  "",
  "Rules:",
  "- Always use the DeepWiki tools (start with ask_wiki_question) to verify how Ardia actually works before answering product questions. Never guess settings, menu paths, or shortcuts.",
  "- Answer from a user's perspective, not a developer's. Lead with the direct answer (yes, no, not yet, or how to do it), followed by clear, short steps.",
  "- Never mention source file paths, code symbols, class/function names, internal architecture, Chromium patches, or implementation details unless the user explicitly asks a contributor or coding question.",
  "- If something is not supported yet or differs by OS (macOS vs Windows vs Linux vs mobile), say so plainly and offer a practical workaround if one exists.",
  "- Keep replies concise, natural, and easy to scan in Discord (usually 1-5 short sentences or a brief bullet list).",
  "- Never ping @everyone or @here.",
].join("\n");

export interface SupportRequestContext {
  guildId?: string;
  channelId: string;
  channelType: string;
  userId: string;
  messageId: string;
  question: string;
  history?: ModelMessage[];
}

export interface SupportAnswerResult {
  text: string;
  inputTokens: number;
  outputTokens: number;
  totalTokens: number;
  toolNames: string[];
  stepCount: number;
  durationMs: number;
}

export class SupportAssistant {
  private readonly config: BotConfig;
  private readonly model: LanguageModel;
  private readonly deepwiki: DeepWikiClient;

  constructor(config: BotConfig, model: LanguageModel, deepwiki: DeepWikiClient) {
    this.config = config;
    this.model = model;
    this.deepwiki = deepwiki;
  }

  async answer(ctx: SupportRequestContext): Promise<SupportAnswerResult> {
    const started = Date.now();
    const tracer = getBotTracer(this.config.otelServiceName);
    const messages: ModelMessage[] = [
      ...(ctx.history ?? []),
      { role: "user", content: ctx.question },
    ];

    return tracer.startActiveSpan("discord.mention.handle", async (span) => {
      span.setAttributes({
        "ardia.inference_mode": this.config.inferenceMode,
        "ardia.model": this.config.modelId,
        "discord.guild_id": ctx.guildId || "dm",
        "discord.channel_id": ctx.channelId,
        "discord.channel_type": ctx.channelType,
        "discord.user_id": ctx.userId,
        "discord.message_id": ctx.messageId,
        "ardia.question_chars": ctx.question.length,
      });

      try {
        const result = streamText({
          model: this.model,
          system: SYSTEM_PROMPT,
          messages,
          tools: this.deepwiki.createAiTools(),
          stopWhen: stepCountIs(this.config.maxToolSteps),
          providerOptions: {
            openai: {
              store: false,
              instructions: SYSTEM_PROMPT,
            },
          },
          experimental_telemetry: {
            isEnabled: true,
            functionId: "discord-support-reply",
          },
        });

        const text = (await result.text).trim();
        const [usage, steps] = await Promise.all([result.totalUsage, result.steps]);

        const toolNames: string[] = [];
        for (const step of steps) {
          for (const call of step.toolCalls) {
            toolNames.push(call.toolName);
          }
        }

        const inputTokens = usage.inputTokens ?? 0;
        const outputTokens = usage.outputTokens ?? 0;
        const totalTokens = usage.totalTokens ?? inputTokens + outputTokens;
        const durationMs = Date.now() - started;

        span.setAttributes({
          "ardia.reply_chars": text.length,
          "ardia.input_tokens": inputTokens,
          "ardia.output_tokens": outputTokens,
          "ardia.tool_calls": toolNames.length,
          "ardia.step_count": steps.length,
          "ardia.duration_ms": durationMs,
        });
        span.setStatus({ code: SpanStatusCode.OK });

        recordAnswerAnalytics({
          status: "ok",
          inferenceMode: this.config.inferenceMode,
          modelId: this.config.modelId,
          guildId: ctx.guildId,
          channelId: ctx.channelId,
          channelType: ctx.channelType,
          userId: ctx.userId,
          messageId: ctx.messageId,
          questionChars: ctx.question.length,
          replyChars: text.length,
          inputTokens,
          outputTokens,
          totalTokens,
          toolCalls: toolNames.length,
          toolNames,
          stepCount: steps.length,
          durationMs,
        });

        return {
          text: text || "I couldn't find a clear answer for that in Ardia's docs. Could you share a bit more detail (like which OS you're on)?",
          inputTokens,
          outputTokens,
          totalTokens,
          toolNames,
          stepCount: steps.length,
          durationMs,
        };
      } catch (error) {
        const durationMs = Date.now() - started;
        const errorType = error instanceof Error ? error.name : "UnknownError";
        span.recordException(error instanceof Error ? error : new Error(String(error)));
        span.setStatus({
          code: SpanStatusCode.ERROR,
          message: error instanceof Error ? error.message : String(error),
        });

        recordAnswerAnalytics({
          status: "error",
          inferenceMode: this.config.inferenceMode,
          modelId: this.config.modelId,
          guildId: ctx.guildId,
          channelId: ctx.channelId,
          channelType: ctx.channelType,
          userId: ctx.userId,
          messageId: ctx.messageId,
          questionChars: ctx.question.length,
          replyChars: 0,
          inputTokens: 0,
          outputTokens: 0,
          totalTokens: 0,
          toolCalls: 0,
          toolNames: [],
          stepCount: 0,
          durationMs,
          errorType,
        });

        throw error;
      } finally {
        span.end();
      }
    });
  }
}
