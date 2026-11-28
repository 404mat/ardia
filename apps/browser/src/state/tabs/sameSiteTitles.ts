const SEPARATOR = /^[-–—|·:•»/]+$/;
const words = (title: string) => title.trim().split(/\s+/).filter(Boolean);
const same = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "accent" }) === 0;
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

export function sameSiteTitles(tabs: readonly { id: string; title: string; site: string }[]): Map<string, string> {
  const bySite = new Map<string, { id: string; title: string }[]>();
  for (const t of tabs) if (t.site) bySite.set(t.site, [...(bySite.get(t.site) ?? []), t]);
  const out = new Map<string, string>();
  for (const group of bySite.values()) {
    if (group.length < 2) continue;
    const lists = group.map((t) => words(t.title));
    const tail = commonTail(lists);
    const bodies = lists.map((l) => (tail < l.length ? trimSeparators(l.slice(0, l.length - tail)) : l));
    bodies.forEach((body, i) => {
      const lead = Math.max(0, ...bodies.map((other, j) => (i === j || sharedLead(body, other) === Math.max(body.length, other.length) ? 0 : sharedLead(body, other))));
      const rest = lead < body.length ? trimSeparators(body.slice(lead)) : body;
      const short = (rest.length ? rest : body).join(" ");
      if (short && short !== group[i]!.title.trim()) out.set(group[i]!.id, short);
    });
  }
  return out;
}
