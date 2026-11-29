const SEPARATOR = /^[-–—|·:•»/]+$/;
const COLLISION_ROUNDS = 3;
const collator = new Intl.Collator(undefined, { sensitivity: "accent" });
const words = (title: string) => title.trim().split(/\s+/).filter(Boolean);
const same = (a: string, b: string) => collator.compare(a, b) === 0;
const trimSeparators = (list: string[]) => {
  let start = 0;
  let end = list.length;
  while (start < end && SEPARATOR.test(list[start]!)) start++;
  while (end > start && SEPARATOR.test(list[end - 1]!)) end--;
  return list.slice(start, end);
};

function commonTail(lists: string[][]): number {
  let n = 0;
  for (;;) {
    const at = lists.map((l) => l[l.length - 1 - n]);
    if (at.some((w) => w === undefined) || !at.every((w) => same(w!, at[0]!))) return n;
    n++;
  }
}

function sharedLead(a: string[], b: string[]): number {
  let n = 0;
  while (n < a.length && n < b.length && same(a[n]!, b[n]!)) n++;
  return n;
}

function compareWords(a: string[], b: string[]): number {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const c = collator.compare(a[i]!, b[i]!);
    if (c) return c;
  }
  return a.length - b.length;
}

function longestLeads(bodies: string[][]): number[] {
  const order = bodies.map((_, i) => i).sort((a, b) => compareWords(bodies[a]!, bodies[b]!));
  const runs: number[][] = [];
  for (const i of order) {
    const run = runs.at(-1);
    if (run && compareWords(bodies[run[0]!]!, bodies[i]!) === 0) run.push(i);
    else runs.push([i]);
  }
  const leads = new Array<number>(bodies.length).fill(0);
  runs.forEach((run, r) => {
    const body = bodies[run[0]!]!;
    const before = r > 0 ? sharedLead(body, bodies[runs[r - 1]![0]!]!) : 0;
    const after = r < runs.length - 1 ? sharedLead(body, bodies[runs[r + 1]![0]!]!) : 0;
    for (const i of run) leads[i] = Math.max(before, after);
  });
  return leads;
}

const shortOf = (body: string[], lead: number) => {
  const rest = lead < body.length ? trimSeparators(body.slice(lead)) : body;
  return (rest.length ? rest : body).join(" ");
};

function keepDistinct(bodies: string[][], leads: number[]): number[] {
  const out = [...leads];
  for (let round = 0; round <= COLLISION_ROUNDS; round++) {
    const byShort = new Map<string, number[]>();
    bodies.forEach((body, i) => {
      const key = shortOf(body, out[i]!).toLocaleLowerCase();
      byShort.set(key, [...(byShort.get(key) ?? []), i]);
    });
    let changed = false;
    for (const ids of byShort.values()) {
      for (const i of ids) {
        const others = ids.filter((j) => compareWords(bodies[i]!, bodies[j]!) !== 0);
        if (!others.length) continue;
        const lead = round === COLLISION_ROUNDS ? 0 : Math.min(out[i]!, ...others.map((j) => sharedLead(bodies[i]!, bodies[j]!)));
        if (lead !== out[i]) {
          out[i] = lead;
          changed = true;
        }
      }
    }
    if (!changed) break;
  }
  return out;
}

export function sameSiteTitles(tabs: readonly { id: string; title: string; site: string }[]): Map<string, string> {
  const bySite = new Map<string, { id: string; title: string }[]>();
  for (const t of tabs) {
    if (!t.site) continue;
    const group = bySite.get(t.site);
    if (group) group.push(t);
    else bySite.set(t.site, [t]);
  }
  const out = new Map<string, string>();
  for (const group of bySite.values()) {
    if (group.length < 2) continue;
    const lists = group.map((t) => words(t.title));
    const tail = commonTail(lists);
    const bodies = lists.map((l) => (tail < l.length ? trimSeparators(l.slice(0, l.length - tail)) : l));
    const leads = keepDistinct(bodies, longestLeads(bodies));
    bodies.forEach((body, i) => {
      const short = shortOf(body, leads[i]!);
      if (short && short !== group[i]!.title.trim()) out.set(group[i]!.id, short);
    });
  }
  return out;
}
