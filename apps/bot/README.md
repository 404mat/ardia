# Ardia Discord Support Bot (`apps/bot`)

Customer-facing Discord support bot for Ardia powered by Vercel AI SDK, `gpt-6-luna`, DeepWiki MCP (`ardia-browser/ardia`), and OpenTelemetry analytics.

## Inference modes

- **Local dev (`NODE_ENV=development` or `INFERENCE_MODE=vibeproxy`)**: routes `gpt-6-luna` through VibeProxy (`http://localhost:8317/v1`).
- **Production (`NODE_ENV=production` or `INFERENCE_MODE=codex`)**: authenticates with a Codex OAuth token (`CODEX_AUTH_JSON`, `CODEX_AUTH_FILE`, or `CODEX_TOKEN` + `CODEX_REFRESH_TOKEN`) against `https://chatgpt.com/backend-api/codex/responses`, with automatic token refresh.

## Setup

1. Copy `.env.example` to `.env` and set `DISCORD_BOT_TOKEN`.
2. In the Discord Developer Portal, enable **Message Content Intent** under Bot -> Privileged Gateway Intents.
3. Run locally:

```bash
pnpm -C apps/bot dev
```

Or test a question directly in the terminal (uses VibeProxy + DeepWiki MCP + OTel without Discord):

```bash
pnpm -C apps/bot ask "is there any way to use the spell checking?"
```

## OpenTelemetry analytics

Set `OTEL_EXPORTER_OTLP_ENDPOINT` (and optional `OTEL_EXPORTER_OTLP_HEADERS` or `ARDIA_INGEST_KEY`) to export:
- **Traces** (`/v1/traces`): `discord.mention.handle` parent spans + AI SDK `experimental_telemetry` spans.
- **Metrics** (`/v1/metrics`): `ardia.bot.requests.total`, `ardia.bot.request.duration_ms`, `ardia.bot.tokens.total`, `ardia.bot.tool_calls.total`.
- **Logs** (`/v1/logs`): structured `bot_question_answered` / `bot_question_failed` records compatible with `infra/telemetry/collector`.
