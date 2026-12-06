export type Started = { id: number };

export type Launch = {
  read: () => Promise<unknown>;
  start: (stored: unknown) => Promise<Started>;
  kill: (id: number) => void;
};

export class Turns {
  token = 0;

  begin(): number {
    this.token += 1;
    return this.token;
  }

  cancel(): void {
    this.token += 1;
  }

  live(token: number): boolean {
    return token === this.token;
  }
}

export type ActiveRun = { id: number; stopped: boolean };

export function acceptsOutput(run: ActiveRun, eventId: number): boolean {
  return run.id !== 0 && !run.stopped && eventId === run.id;
}

export async function launch(turns: Turns, token: number, steps: Launch): Promise<Started | null> {
  const stored = await steps.read();
  if (!turns.live(token)) return null;
  const started = await steps.start(stored);
  if (!turns.live(token)) {
    steps.kill(started.id);
    return null;
  }
  return started;
}
