import type { ViewContext } from "ardia/ui";
import { LiquidGlass, TextInput } from "ardia/widgets";
import { active, activeChanged } from "ardia/tabs";
import { companionReady, controller, offerFill, startRuntime } from "./runtime.ts";
import { hostLabel, masked, maskedEdit, syncLabel } from "./mask.ts";
import type { Kind, Login, Summary } from "./items.ts";

type Tab = { id: string; url: string; title: string } | null;
type Draft = { id?: string; title: string; username: string; password: string; url: string; totp: string };

const EMPTY_DRAFT: Draft = { title: "", username: "", password: "", url: "", totp: "" };
const MAX_ROWS = 200;

function Button(props: { label: string; onClick: () => void; primary?: boolean; danger?: boolean }) {
  const tone = props.primary ? "bg-accent text-background" : props.danger ? "bg-surface-hover text-danger" : "bg-surface-hover";
  return (
    <div class={`px-3 py-1 rounded-full text-xs cursor-pointer shrink-0 ${tone}`} onClick={() => props.onClick()}>
      {props.label}
    </div>
  );
}

function Field(props: { placeholder: string; value: string; onChange: (value: string) => void; onSubmit?: (value: string) => void }) {
  return (
    <div class="rounded-lg bg-surface-hover px-2 py-1">
      <TextInput placeholder={props.placeholder} value={props.value} onChange={props.onChange} onSubmit={props.onSubmit ?? (() => {})} />
    </div>
  );
}

function SecretField(props: { placeholder: string; secret: string; onChange: (value: string) => void; onSubmit: () => void }) {
  return (
    <Field
      placeholder={props.placeholder}
      value={masked(props.secret)}
      onChange={(shown: string) => props.onChange(maskedEdit(props.secret, shown))}
      onSubmit={() => props.onSubmit()}
    />
  );
}

function Status() {
  const view = controller.view();
  return (
    <div class="flex flex-col gap-1 px-3 shrink-0">
      {view.busy ? <div class="text-xs text-muted">{`${view.busy}…`}</div> : null}
      {view.error ? <div class="text-xs text-danger">{view.error}</div> : null}
      {view.notice ? <div class="text-xs text-muted">{view.notice}</div> : null}
      {view.damaged > 0 ? <div class="text-xs text-danger">{`${view.damaged} item${view.damaged === 1 ? "" : "s"} failed their integrity check and are hidden`}</div> : null}
      {companionReady() ? null : <div class="text-xs text-muted">Waiting for the Cloud Vault companion extension…</div>}
    </div>
  );
}

type Form = {
  server: string;
  email: string;
  secret: string;
  setServer: (value: string) => void;
  setEmail: (value: string) => void;
  setSecret: (value: string) => void;
};

function SignIn(props: { form: Form }) {
  const { form } = props;
  const submit = (create: boolean) => {
    const password = form.secret;
    form.setSecret("");
    const go = async () => {
      if (form.server !== controller.view().server) await controller.configure(form.server);
      if (controller.error) return;
      await (create ? controller.signUp(form.email, password) : controller.signIn(form.email, password));
    };
    go().catch(() => {});
  };
  return (
    <div class="flex flex-col gap-2 p-3">
      <div class="text-sm font-semibold">Sign in to Cloud Vault</div>
      <div class="text-xs text-muted">Your master password never leaves this Mac. The server only stores ciphertext.</div>
      <Field placeholder="Server" value={form.server} onChange={form.setServer} />
      <Field placeholder="Email" value={form.email} onChange={form.setEmail} />
      <SecretField placeholder="Master password" secret={form.secret} onChange={form.setSecret} onSubmit={() => submit(false)} />
      <div class="flex flex-row gap-2">
        <Button label="Sign In" primary onClick={() => submit(false)} />
        <Button label="Create Vault" onClick={() => submit(true)} />
      </div>
    </div>
  );
}

function Unlock(props: { form: Form }) {
  const { form } = props;
  const submit = () => {
    const password = form.secret;
    form.setSecret("");
    controller.unlock(password).catch(() => {});
  };
  return (
    <div class="flex flex-col gap-2 p-3">
      <div class="text-sm font-semibold">Cloud Vault is locked</div>
      <div class="text-xs text-muted">{controller.view().email}</div>
      <SecretField placeholder="Master password" secret={form.secret} onChange={form.setSecret} onSubmit={submit} />
      <div class="flex flex-row gap-2">
        <Button label="Unlock" primary onClick={submit} />
        <Button label="Sign Out" onClick={() => controller.signOut().catch(() => {})} />
      </div>
    </div>
  );
}

function Row(props: { summary: Summary; selected: boolean; onSelect: () => void }) {
  return (
    <div class={`flex flex-col px-3 py-1 cursor-pointer ${props.selected ? "bg-surface-hover" : ""}`} onClick={() => props.onSelect()}>
      <div class="text-sm truncate">{props.summary.title}</div>
      <div class="text-xs text-muted truncate">{props.summary.subtitle || props.summary.kind}</div>
    </div>
  );
}

function Detail(props: { id: string; onEdit: (draft: Draft) => void; onClose: () => void }) {
  const item = controller.item(props.id);
  if (!item) return null;
  const copy = (field: "username" | "password" | "totp" | "number" | "code") => controller.copy(props.id, field).catch(() => {});
  const isLogin = item.kind === "login";
  const login = item.data as Login;
  return (
    <div class="flex flex-col gap-2 p-3 border-t border-border shrink-0">
      <div class="text-sm font-semibold truncate">{item.data.title}</div>
      {isLogin ? <div class="text-xs text-muted truncate">{login.urls.join(", ")}</div> : null}
      <div class="flex flex-row flex-wrap gap-2">
        {isLogin ? <Button label="Fill" primary onClick={() => offerFill(props.id)} /> : null}
        {isLogin ? <Button label="Copy Username" onClick={() => copy("username")} /> : null}
        {isLogin ? <Button label="Copy Password" onClick={() => copy("password")} /> : null}
        {isLogin && login.totp ? <Button label="Copy Code" onClick={() => copy("totp")} /> : null}
        {item.kind === "card" ? <Button label="Copy Number" onClick={() => copy("number")} /> : null}
        {item.kind === "card" ? <Button label="Copy Code" onClick={() => copy("code")} /> : null}
        {isLogin ? (
          <Button
            label="Edit"
            onClick={() => props.onEdit({ id: item.id, title: login.title, username: login.username, password: login.password, url: login.urls[0] ?? "", totp: login.totp ?? "" })}
          />
        ) : null}
        <Button
          label="Delete"
          danger
          onClick={() => {
            props.onClose();
            controller.remove(props.id).catch(() => {});
          }}
        />
      </div>
    </div>
  );
}

function Editor(props: { draft: Draft; setDraft: (next: Draft | null) => void }) {
  const { draft } = props;
  const set = (key: keyof Draft) => (value: string) => props.setDraft({ ...draft, [key]: value });
  const save = () => {
    const kind: Kind = "login";
    const data = { title: draft.title || hostLabel(draft.url) || "Login", username: draft.username, password: draft.password, urls: draft.url ? [draft.url] : [], totp: draft.totp || undefined };
    controller
      .save(kind, data, draft.id)
      .then((saved) => {
        if (saved) props.setDraft(null);
      })
      .catch(() => {});
  };
  return (
    <div class="flex flex-col gap-2 p-3 border-t border-border shrink-0">
      <div class="text-sm font-semibold">{draft.id ? "Edit Login" : "New Login"}</div>
      <Field placeholder="Title" value={draft.title} onChange={set("title")} />
      <Field placeholder="https://example.com" value={draft.url} onChange={set("url")} />
      <Field placeholder="Username or email" value={draft.username} onChange={set("username")} />
      <SecretField placeholder="Password" secret={draft.password} onChange={set("password")} onSubmit={save} />
      <Field placeholder="Verification code setup (otpauth:// or key)" value={draft.totp} onChange={set("totp")} />
      <div class="flex flex-row gap-2">
        <Button label="Save" primary onClick={save} />
        <Button label="Generate" onClick={() => controller.generate().then((password) => props.setDraft({ ...draft, password })).catch(() => {})} />
        <Button label="Cancel" onClick={() => props.setDraft(null)} />
      </div>
    </div>
  );
}

function Captures() {
  const captures = controller.view().captures;
  if (captures.length === 0) return null;
  return (
    <div class="flex flex-col gap-1 px-3 py-2 shrink-0">
      {captures.map((capture) => (
        <div class="flex flex-row items-center gap-2" key={`${capture.origin}|${capture.username}`}>
          <div class="flex-1 min-w-0 text-xs truncate">{`${capture.updates ? "Update" : "Save"} ${capture.username || "login"} for ${hostLabel(capture.origin)}?`}</div>
          <Button label="Save" primary onClick={() => controller.saveCapture(capture.origin, capture.username).catch(() => {})} />
          <Button label="Not Now" onClick={() => controller.dismissCapture(capture.origin, capture.username)} />
        </div>
      ))}
    </div>
  );
}

type Browse = {
  query: string;
  setQuery: (value: string) => void;
  selected: string | null;
  setSelected: (value: string | null) => void;
  draft: Draft | null;
  setDraft: (value: Draft | null) => void;
  tab: Tab;
};

function Vault(props: { browse: Browse }) {
  const { query, setQuery, selected, setSelected, draft, setDraft, tab } = props.browse;
  const view = controller.view();
  const site = hostLabel(tab?.url);
  const forSite = tab?.url ? controller.broker.matches(tab.url).map(({ item }) => item.id) : [];
  const rows = controller.list(query).slice(0, MAX_ROWS);
  return (
    <div class="flex flex-col size-full min-h-0">
      <div class="flex flex-row items-center justify-between gap-2 px-3 py-2 shrink-0">
        <div class="flex flex-col min-w-0">
          <div class="text-sm font-semibold">Cloud Vault</div>
          <div class="text-xs text-muted truncate">{syncLabel(view.lastSyncAt, view.pending, Date.now())}</div>
        </div>
        <div class="flex flex-row gap-2">
          <Button label="Sync" onClick={() => controller.sync().catch(() => {})} />
          <Button label="Lock" onClick={() => controller.lock()} />
        </div>
      </div>
      <Captures />
      {site && forSite.length ? <div class="px-3 text-xs text-muted shrink-0">{`${forSite.length} saved for ${site}`}</div> : null}
      <div class="relative m-3 rounded-2xl overflow-hidden shrink-0">
        <LiquidGlass radius={16} />
        <div class="relative p-1">
          <TextInput placeholder="Search logins, cards and notes" value={query} onChange={(value: string) => setQuery(value)} onSubmit={() => {}} />
        </div>
      </div>
      <div class="flex-1 min-h-0 overflow-y-scroll">
        {rows.map((summary) => (
          <Row key={summary.id} summary={summary} selected={summary.id === selected} onSelect={() => setSelected(summary.id === selected ? null : summary.id)} />
        ))}
        {rows.length === 0 ? <div class="px-3 py-2 text-xs text-muted">{query ? "Nothing matches." : "Your vault is empty."}</div> : null}
      </div>
      {draft ? (
        <Editor draft={draft} setDraft={setDraft} />
      ) : selected ? (
        <Detail id={selected} onEdit={(next) => setDraft(next)} onClose={() => setSelected(null)} />
      ) : (
        <div class="flex flex-row gap-2 p-3 shrink-0">
          <Button label="New Login" primary onClick={() => setDraft({ ...EMPTY_DRAFT, url: tab?.url && /^https:/.test(tab.url) ? `https://${site}` : "" })} />
        </div>
      )}
    </div>
  );
}

export default function CloudVault(_props: {}, cx: ViewContext<{}>) {
  const [, setVersion] = cx.useState<number>(0);
  const [server, setServer] = cx.useState<string>(() => controller.view().server);
  const [email, setEmail] = cx.useState<string>(() => controller.view().email);
  const [secret, setSecret] = cx.useState<string>("");
  const [query, setQuery] = cx.useState<string>("");
  const [selected, setSelected] = cx.useState<string | null>(null);
  const [draft, setDraft] = cx.useState<Draft | null>(null);
  const [tab, setTab] = cx.useState<Tab>(() => active() as Tab);
  const wired = cx.useRef<boolean>(false);
  if (!wired.current) {
    wired.current = true;
    startRuntime();
    controller.subscribe(() => setVersion((version) => version + 1));
    activeChanged.on((next: Tab) => setTab(next));
  }
  const form: Form = { server, email, secret, setServer, setEmail, setSecret };
  const browse: Browse = { query, setQuery, selected, setSelected, draft, setDraft, tab };
  const phase = controller.phase;
  return (
    <div class="flex flex-col size-full bg-background text-foreground" onClick={() => controller.touch()}>
      {phase === "signedOut" ? <SignIn form={form} /> : phase === "locked" ? <Unlock form={form} /> : <Vault browse={browse} />}
      <Status />
    </div>
  );
}
