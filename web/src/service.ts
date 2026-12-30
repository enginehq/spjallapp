// What the server for call links is asked. It gets the link's id and never its secret.

export type Refusal = "over" | "full" | "too-fast" | "try-again";

export class Refused extends Error {
  readonly why: Refusal;
  constructor(why: Refusal) {
    super(why);
    this.why = why;
  }
}

export interface Seat {
  url: string;
  token: string;
  /** Our name for the server: random, and new each time. */
  who: string;
  /** What we call ourselves. */
  name: string;
  /** When the link ends, in milliseconds since 1970. */
  until: number;
  /** In how many milliseconds that was when the server said it. An older server does not. */
  left?: number;
  /** When it was asked for, by the clock of this computer. */
  asked: number;
}

async function ask<T>(what: string, question: object): Promise<T> {
  let answer: Response;
  try {
    answer = await fetch(`/call/api/${what}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(question),
      credentials: "omit",
      signal: AbortSignal.timeout(15_000),
    });
  } catch {
    throw new Refused("try-again");
  }
  const said = (await answer.json().catch(() => ({}))) as { error?: string };
  if (answer.ok) return said as T;
  const { error } = said;
  throw new Refused(error === "over" || error === "full" || error === "too-fast" ? error : "try-again");
}

export const look = (id: string) => ask<{ until: number }>("look", { id });
export async function join(id: string, name: string): Promise<Seat> {
  const asked = Date.now();
  return { ...(await ask<Omit<Seat, "asked" | "name">>("join", { id, name })), name, asked };
}
