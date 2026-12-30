// What everybody in a call and the call server say to each other, by hand after crates/wire, which
// tells more about it.

export const PATH = "/v1";
/** In milliseconds: how often something is said at least, and when a side that says nothing is gone. */
export const PING = 5_000;
export const QUIET = 15_000;
/** What the streams of a video in several sizes are called, from the smallest. */
export const SIZES = ["q", "h", "f"] as const;

export type Kind = "microphone" | "camera" | "screen";
export type Size = [width: number, height: number];

export interface Sends {
  kind: Kind;
  muted: boolean;
  /** Of a video, from the smallest. */
  sizes: Size[];
}

export interface Offer {
  number: number;
  sdp: string;
  /** By section. */
  sends: Record<string, Sends>;
  /** By section, with the numbers from "people". */
  gets: Record<string, number>;
}

export type Ask =
  | { say: "join"; token: string; can: string[]; session?: string }
  | ({ say: "offer" } & Offer)
  | { say: "look"; sizes: Record<string, Size> }
  | { say: "mute"; mid: string; muted: boolean }
  | { say: "ping" }
  | { say: "leave" };

export interface Shown {
  number: number;
  kind: Kind;
  muted: boolean;
}

export interface Someone {
  who: string;
  name: string;
  can: string[];
  sends: Shown[];
}

/** A newer server may give other reasons. */
export type Why =
  | "refused"
  | "nowhere"
  | "full"
  | "closed"
  | "removed"
  | "elsewhere"
  | "lost"
  | "nonsense";

/** Whether it may help to join again with the same permission. */
export const canComeBack = (why: Why) => why === "lost" || why === "nonsense";

export type Tell =
  | { say: "welcome"; who: string; session: string; back: boolean }
  | { say: "people"; people: Someone[] }
  | { say: "answer"; number: number; sdp: string; gets: string[]; refused?: string[] }
  | { say: "wanted"; mid: string; sizes: number }
  | { say: "speaking"; who: string[] }
  | { say: "token"; token: string }
  | { say: "pong" }
  | { say: "over"; why: Why };

/** Where it is spoken. */
export function address(url: string): string {
  return url.replace(/^http/, "ws").replace(/\/+$/, "") + PATH;
}
