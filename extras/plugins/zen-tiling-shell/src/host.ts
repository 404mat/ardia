import { command } from "ardia/chrome";
import { active, activeChanged, closed, list, open, opened } from "ardia/tabs";
import type { Events, Host } from "./tiling";

export const host: Host = {
  tabs: () => list(),
  active: () => active(),
  open: (url: string) => open(url, { background: true }),
};

export const events: Events = { command, opened, closed, activeChanged };
