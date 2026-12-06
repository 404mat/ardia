import { LiquidGlass, Markdown, TextInput, VirtualList } from "ardia/widgets";
import { spawn, kill, closeStdin, output, exit } from "ardia/process";
import { active, activeChanged, updated } from "ardia/tabs";
import { get } from "ardia/storage";
import { fired } from "ardia/shortcuts";
import {
  COMMAND_KEY,
  LineSplitter,
  appendAssistant,
  appendLog,
  commandFor,
  hostOf,
  parseEvent,
  promptWithContext,
} from "./runner";
import type { Message, TabContext } from "./runner";

type Run = {
  id: number;
  waiting: boolean;
  splitter: LineSplitter;
  early: { id: number; data?: string; exited?: boolean }[];
};

const idle = (): Run => ({ id: 0, waiting: false, splitter: new LineSplitter(), early: [] });

function Pill(props: { tab: TabContext }) {
  const tab = props.tab;
  const label = tab ? tab.title || hostOf(tab.url) : "No tab";
  return (
    <div class="flex flex-row items-center gap-2 px-3 py-1 rounded-full bg-surface border border-border min-w-0">
      <div class={tab && tab.loading ? "size-2 rounded-full bg-warning" : "size-2 rounded-full bg-success"} />
      <div class="text-xs text-foreground truncate">{label}</div>
      {tab ? <div class="text-xs text-muted truncate">{hostOf(tab.url)}</div> : null}
    </div>
  );
}

function Bubble(props: { message: Message }) {
  const message = props.message;
  if (message.role === "user") {
    return (
      <div class="flex flex-row justify-end w-full">
        <div class="relative max-w-[85%] rounded-xl overflow-hidden">
          <LiquidGlass radius={14} />
          <div class="relative px-3 py-2 text-sm text-foreground">{message.text}</div>
        </div>
      </div>
    );
  }
  return (
    <div class={message.error ? "w-full text-sm text-danger" : "w-full text-sm text-foreground"}>
      <Markdown source={message.text || "…"} />
    </div>
  );
}

export default function SideChat(_props: {}, cx: any) {
  const [tab, setTab] = cx.useState(() => active() as TabContext);
  const [messages, setMessages] = cx.useState([] as Message[]);
  const [log, setLog] = cx.useState([] as string[]);
  const [draft, setDraft] = cx.useState("");
  const [busy, setBusy] = cx.useState(false);
  const run = cx.useRef(idle());
  const wired = cx.useRef(false);

  const take = (line: string) => {
    const event = parseEvent(line);
    if (!event) return;
    if (event.kind === "text") setMessages((all: Message[]) => appendAssistant(all, event.text));
    else if (event.kind === "error") setMessages((all: Message[]) => appendAssistant(all, event.text, true));
    else if (event.kind === "tool") setLog((all: string[]) => appendLog(all, event.text));
  };
  const finish = () => {
    for (const line of run.current.splitter.finish()) take(line);
    run.current = idle();
    setBusy(false);
  };
  const stop = () => {
    const id = run.current.id;
    if (id) kill(id, "term").catch(() => {});
  };

  if (!wired.current) {
    wired.current = true;
    activeChanged.on((next: TabContext) => setTab(next));
    updated.on((next: TabContext) =>
      setTab((current: TabContext) => (current && next && current.id === next.id ? next : current)),
    );
    output.on((event: { id: number; stream: string; data: string }) => {
      if (event.stream !== "stdout") return;
      if (event.id === run.current.id) {
        for (const line of run.current.splitter.push(event.data)) take(line);
      } else if (run.current.waiting) {
        run.current.early.push({ id: event.id, data: event.data });
      }
    });
    exit.on((event: { id: number; code: number | null }) => {
      if (event.id === run.current.id) finish();
      else if (run.current.waiting) run.current.early.push({ id: event.id, exited: true });
    });
    fired.on((event: { command: string }) => {
      if (event.command === "opencode-sidechat.new") {
        stop();
        setMessages([]);
        setLog([]);
      } else if (event.command === "opencode-sidechat.stop") {
        stop();
      }
    });
  }

  const send = async (text: string) => {
    const prompt = text.trim();
    if (!prompt || run.current.waiting || run.current.id) return;
    setDraft("");
    setBusy(true);
    setMessages((all: Message[]) => [...all, { role: "user", text: prompt }, { role: "assistant", text: "" }]);
    run.current = { ...idle(), waiting: true };
    try {
      const [program, ...args] = commandFor(await get(COMMAND_KEY));
      const started = await spawn(program, [...args, promptWithContext(prompt, tab)], {});
      const early = run.current.early;
      run.current = { ...idle(), id: started.id };
      closeStdin(started.id);
      for (const item of early) {
        if (item.id !== started.id) continue;
        if (item.data !== undefined) for (const line of run.current.splitter.push(item.data)) take(line);
        if (item.exited) finish();
      }
    } catch (error) {
      run.current = idle();
      setBusy(false);
      setMessages((all: Message[]) => appendAssistant(all, String(error && (error as any).message || error), true));
    }
  };

  return (
    <div class="flex flex-col size-full bg-background text-foreground">
      <div class="flex flex-row items-center justify-between gap-2 px-3 py-2 shrink-0">
        <div class="text-sm font-semibold">OpenCode</div>
        <Pill tab={tab} />
      </div>
      <div class="flex flex-col flex-1 min-h-0 gap-3 px-3 py-2 overflow-y-scroll">
        {messages.map((message: Message, index: number) => (
          <Bubble key={index} message={message} />
        ))}
      </div>
      {log.length > 0 ? (
        <div class="h-20 shrink-0 px-3 text-xs text-muted">
          <VirtualList items={log} rowHeight={18} />
        </div>
      ) : null}
      <div class="relative shrink-0 m-3 rounded-2xl overflow-hidden">
        <LiquidGlass radius={18} />
        <div class="relative flex flex-row items-center gap-2 p-2">
          <div class="flex-1 min-w-0">
            <TextInput
              placeholder={busy ? "OpenCode is answering…" : "Ask about this tab…"}
              value={draft}
              onChange={(value: string) => setDraft(value)}
              onSubmit={(value: string) => send(value)}
            />
          </div>
          {busy ? (
            <div class="px-3 py-1 rounded-full bg-surface-hover text-xs cursor-pointer" onClick={() => stop()}>
              Stop
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
}
