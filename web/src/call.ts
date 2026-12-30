// The call: joining it, staying in it when the line breaks, who is in it, and what we send. It knows
// nothing of how it looks. As in crates/call/src/call.rs.

import { at, ends } from "./clock.ts";
import { type Coming, Connection } from "./connection.ts";
import { openCamera, openMicrophone, openScreen } from "./devices.ts";
import { type Link, keyOf } from "./keys.ts";
import { Locks } from "./locks.ts";
import { framesKey } from "./seal.ts";
import { Sealer } from "./sealer.ts";
import { Refused, type Seat } from "./service.ts";
import { Video } from "./video.ts";
import {
  type Ask, type Kind, PING, QUIET, type Someone, type Tell, type Why, address, canComeBack,
} from "./wire.ts";

export interface Person {
  who: string;
  name: string;
  mine: boolean;
  muted: boolean;
  speaking: boolean;
  /** What they send is not encrypted, or not with this link's key: it is neither heard nor seen. */
  locked: boolean;
  camera?: Video;
  screen?: Video;
}

/** "out" is when the time of the link has run out while we were in, "over" when the server closed the
 * call, "broken" when the part of the page that encrypts does not run any more. */
export type Ended = "left" | "out" | "over" | "lost" | "broken";

/** All of these in milliseconds. How long joining may take, and how long a call that is lost is tried
 * again. */
const JOINING = 20_000;
const LOST = 30_000;
/** Reaching the server, once. */
const REACHING = 10_000;
/** Voice and video may be away for that long before another way through the network is looked for,
 * and for that long before all is begun anew. */
const AWAY = 3_000;
const AWAY_LONG = 15_000;
/** When they are away, the web socket is most likely dead as well, and is not trusted for as long. */
const PING_AWAY = 1_000;
const QUIET_AWAY = 5_000;
const TICK = 500;

/** Something of ours that is on. */
interface Mine {
  track: MediaStreamTrack;
  muted: boolean;
  /** Of what can be seen. */
  video?: Video;
}

interface Socket {
  web: WebSocket;
  heard: number;
  pinged: number;
  /** They let us in. */
  welcome: boolean;
}

const OPEN: Record<Kind, () => Promise<MediaStreamTrack>> = {
  microphone: openMicrophone,
  camera: openCamera,
  screen: openScreen,
};
const KINDS = Object.keys(OPEN) as Kind[];

export class Call {
  /** Something looks different now. */
  onchange: () => void = () => {};
  onended: (why: Ended) => void = () => {};
  onnews: (news: "joined" | "left", name: string) => void = () => {};
  /** The connection was lost and is being tried again. */
  lost = false;
  /** The browser wants to be pressed before it makes any sound. */
  silent = false;
  /** Why it is over. */
  ended?: Ended;

  readonly #link: Link;
  readonly #seat: Seat;
  readonly #sealer = new Sealer();
  readonly #locks = new Locks();
  /** Whose keys are in, or on their way. Nobody is listened to before they are in. */
  readonly #known = new Map<string, boolean>();
  readonly #sounds = document.createElement("div");
  readonly #voices = new Map<Coming, HTMLAudioElement>();
  readonly #mine = new Map<Kind, Mine>();
  /** What the person is being asked for. */
  readonly #opening = new Set<Kind>();

  #token: string;
  #session?: string;
  #socket?: Socket;
  #connection?: Connection;
  #people: Someone[] = [];
  /** Nothing is news before it is known who was there. */
  #told = false;
  #speaking: string[] = [];
  /** What the server was told last of how large everything is shown. */
  #look = "{}";
  /** How often the server could not be reached since it last let us in. */
  #tries = 0;
  /** Since when voice and video have no way. */
  #away: number | undefined = performance.now();
  /** And another one was looked for. */
  #restarted = false;
  /** When all was begun anew, of late. */
  #anews: number[] = [];
  /** Whoever waits to be in for the first time. */
  #joined?: { yes: () => void; no: (error: Error) => void };
  /** Everything that happens to the connection waits here for its turn. */
  #turn: Promise<void> = Promise.resolve();
  #timers: number[] = [];
  /** Stops waiting for the link to run out. */
  #stay: () => void = () => {};

  private constructor(link: Link, seat: Seat) {
    [this.#link, this.#seat, this.#token] = [link, seat, seat.token];
    // Without it everybody would seem to be there, and nobody could be heard or hear us.
    this.#sealer.onbroken = () => this.#end("broken");
    this.#sealer.oncame = (who, read) => {
      const before = this.#locks.has(who);
      this.#locks.came(who, read);
      if (before !== this.#locks.has(who)) this.#changed();
    };
    this.#sounds.hidden = true;
    document.body.append(this.#sounds);
    // Or the others would see somebody for a while who is not there any more.
    addEventListener("pagehide", this.#leaves);
  }
  readonly #leaves = () => this.leave();

  static async join(link: Link, seat: Seat): Promise<Call> {
    const call = new Call(link, seat);
    // The server ends it as well, but it may not be there to do so. Joining can take until after the
    // end, so this begins now.
    const end = ends(seat, Date.now());
    if (end !== undefined) call.#stay = at(end, () => call.#end("out"));
    try {
      await call.#sealer.ready;
      call.#sealer.key(seat.who, await framesKey(await keyOf(link, seat.who)));
      await call.#sit();
      // Nobody was told yet if it ended in between.
      if (call.ended) throw new Refused("try-again");
    } catch (error) {
      const over = call.ended === "over" || call.ended === "out";
      call.leave();
      throw over ? new Refused("over") : error;
    }
    return call;
  }

  /** Until voice and video have found a way. */
  #sit(): Promise<void> {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => this.#joined?.no(new Error("there is no way to the server")), JOINING);
      const then = (done: () => void) => {
        clearTimeout(timer);
        this.#joined = undefined;
        done();
      };
      this.#joined = { yes: () => then(resolve), no: (error) => then(() => reject(error)) };
      this.#timers.push(timer, window.setInterval(() => this.#tick(), TICK));
      if (this.ended) this.#joined.no(new Error("it ended"));
      else this.#reach(0);
    });
  }

  // The web socket.

  #say(ask: Ask): void {
    const { web } = this.#socket ?? {};
    if (web?.readyState === WebSocket.OPEN) web.send(JSON.stringify(ask));
  }

  #reach(after: number): void {
    this.#hangUp();
    this.#timers.push(window.setTimeout(() => this.#open(), after));
  }

  #hangUp(): void {
    const socket = this.#socket;
    this.#socket = undefined;
    // What was said before is still sent.
    socket?.web.close();
  }

  #open(): void {
    if (this.ended || this.#socket) return;
    const now = performance.now();
    const web = new WebSocket(address(this.#seat.url));
    const socket: Socket = { web, heard: now, pinged: now, welcome: false };
    this.#socket = socket;
    const ours = () => this.#socket === socket;
    web.addEventListener("open", () => {
      if (ours()) this.#say({ say: "join", token: this.#token, can: ["vp8"], session: this.#session });
    });
    web.addEventListener("message", ({ data }) => {
      if (!ours()) return;
      socket.heard = performance.now();
      let tell: Tell;
      try {
        tell = JSON.parse(data);
      } catch {
        return;
      }
      this.#then(() => (ours() ? this.#heard(tell) : undefined));
    });
    // It closes after an error as well.
    web.addEventListener("close", () => {
      // What it said last comes first.
      this.#then(() => {
        if (!ours()) return;
        if (this.#joined) this.#joined.no(new Error("the server hung up"));
        else this.#reachAgain();
      });
    });
  }

  #reachAgain(): void {
    this.#reach([0, 500, 1000, 2000][Math.min(this.#tries++, 3)]!);
  }

  /** Everything from scratch, with what is on now. */
  #beginAnew(): void {
    const now = performance.now();
    this.#anews = this.#anews.filter((then) => now - then < 60_000);
    const after = 500 * Math.min(this.#anews.length, 16);
    this.#anews.push(now);
    this.#connection?.close();
    this.#connection = undefined;
    this.#session = undefined;
    this.#away ??= now;
    this.#restarted = false;
    this.#say({ say: "leave" });
    this.#reach(after);
  }

  /** One thing at a time, and after each one the connection is brought to what is wanted now. */
  #then(work: () => void | Promise<void> = () => {}): void {
    this.#turn = this.#turn.then(async () => {
      if (this.ended) return;
      try {
        await work();
        await this.#settle();
      } catch (error) {
        // It ended in between, and nothing of it is there any more.
        if (this.ended) return;
        // Something about the connection, and there is no telling what it is good for now.
        if (this.#joined) this.#joined.no(error as Error);
        else this.#beginAnew();
      }
      this.#changed();
    });
  }

  async #heard(tell: Tell): Promise<void> {
    const connection = this.#connection;
    switch (tell.say) {
      case "welcome": {
        // Whom to encrypt as is not for the server to say.
        if (tell.who !== this.#seat.who) throw new Error("the server mixed us up");
        this.#socket!.welcome = true;
        this.#tries = 0;
        this.#session = tell.session;
        this.#look = "{}";
        if (!connection || !tell.back) return this.#connect();
        connection.sayAgain();
        if (connection.pc.connectionState !== "connected") connection.restart();
        return;
      }
      case "people":
        this.#arePeople(tell.people);
        return connection?.lookAgain();
      case "answer": {
        const { number, sdp, gets, refused = [] } = tell;
        for (const kind of (await connection?.answered(number, sdp, gets, refused)) ?? []) this.#off(kind);
        // Which section has what is different, so it is said again.
        this.#look = "{}";
        return;
      }
      case "wanted":
        return connection?.wanted(tell.mid, tell.sizes);
      case "speaking":
        this.#speaking = tell.who;
        return;
      case "token":
        this.#token = tell.token;
        return;
      case "over":
        return this.#over(tell.why);
    }
  }

  #over(why: Why): void {
    if (this.#joined) {
      return this.#joined.no(why === "full" ? new Refused("full") : new Error("the server lets nobody in"));
    }
    if (canComeBack(why)) this.#beginAnew();
    else this.#end(why === "closed" ? "over" : "lost");
  }

  #arePeople(people: Someone[]): void {
    const missing = (all: Someone[], of: Someone[]) =>
      of.filter(({ who }) => !all.some((one) => one.who === who));
    const [left, joined] = [missing(people, this.#people), missing(this.#people, people)];
    this.#people = people;
    for (const { who, name } of left) {
      this.#locks.forget(who);
      if (this.#told) this.onnews("left", name);
    }
    for (const { name } of joined) if (this.#told) this.onnews("joined", name);
    this.#told = true;
    for (const { who } of people) if (!this.#known.has(who)) void this.#meet(who);
  }

  async #meet(who: string): Promise<void> {
    this.#known.set(who, false);
    this.#sealer.key(who, await framesKey(await keyOf(this.#link, who)));
    this.#known.set(who, true);
    this.#then();
  }

  // The connection for voice and video.

  #connect(): void {
    // The server numbers it anew, and says so next.
    for (const person of this.#people) person.sends = [];
    this.#connection?.close();
    const connection = new Connection(this.#sealer, this.#seat.who, () =>
      this.#then(() => (this.#connection === connection ? this.#isNow(connection) : undefined)),
    );
    this.#connection = connection;
    this.#away ??= performance.now();
    this.#restarted = false;
  }

  #isNow(connection: Connection): void {
    const { connectionState } = connection.pc;
    if (connectionState === "connected") {
      this.#away = undefined;
      this.#restarted = false;
      connection.connected = true;
      this.#joined?.yes();
      return;
    }
    this.#away ??= performance.now();
    if (connectionState === "failed" && !this.#restarted) {
      this.#restarted = true;
      connection.restart();
    }
  }

  /** What only time tells. */
  #tick(): void {
    if (this.ended) return;
    const now = performance.now();
    const away = this.#away === undefined ? 0 : now - this.#away;
    if (!this.#joined) {
      if (away > LOST) return this.#end("lost");
      const latest = now - (this.#anews.at(-1) ?? -Infinity);
      if (this.#connection && Math.min(away, latest) > AWAY_LONG) this.#then(() => this.#beginAnew());
      else if (away > AWAY && !this.#restarted && this.#connection) {
        this.#restarted = true;
        this.#then(() => this.#connection?.restart());
      }
    }
    this.#looks();
    const socket = this.#socket;
    if (!socket) return;
    const isAway = !this.#joined && away > 0;
    const quiet = now - socket.heard;
    // Before it is open there is nothing to hear.
    const long = socket.web.readyState === WebSocket.CONNECTING ? REACHING : isAway ? QUIET_AWAY : QUIET;
    if (quiet > long) {
      if (this.#joined) this.#joined.no(new Error("the server does not answer"));
      else this.#reachAgain();
    } else if (socket.welcome && now - socket.pinged >= (isAway ? PING_AWAY : PING)) {
      socket.pinged = now;
      this.#say({ say: "ping" });
    }
  }

  /** Tells the server how large everything is shown, when that is different. */
  #looks(): void {
    if (!this.#socket?.welcome) return;
    const sizes = Object.fromEntries(
      (this.#connection?.coming() ?? []).flatMap(({ mid, video }) => (video ? [[mid, video.size()]] : [])),
    );
    const look = JSON.stringify(sizes);
    if (look === this.#look) return;
    this.#look = look;
    this.#say({ say: "look", sizes });
  }

  /** Brings the connection to what is wanted now. */
  async #settle(): Promise<void> {
    const connection = this.#connection;
    if (!connection) return;
    // Not before the first way is found: nothing is on before that.
    if (connection.connected) {
      for (const kind of KINDS) {
        const mine = this.#mine.get(kind);
        await connection.send(kind, mine?.track, mine?.muted ?? false);
      }
    }
    const known = this.#people.filter(({ who }) => this.#known.get(who));
    connection.get(known.flatMap(({ who, sends }) => sends.map((shown) => ({ who, shown }))));
    if (!this.#socket?.welcome) return;
    const offer = await connection.offer();
    if (offer) this.#say({ say: "offer", ...offer });
    for (const one of connection.silenced()) this.#say({ say: "mute", ...one });
  }

  // How it looks and sounds.

  #changed(): void {
    if (this.ended) return;
    this.lost = this.#away !== undefined;
    this.#listen();
    this.onchange();
    // Whoever is shown now is asked for as large as that.
    this.#looks();
  }

  /** Plays the voices that are there, and no others. */
  #listen(): void {
    const all = this.#connection?.coming() ?? [];
    const voices = all.filter(({ who, video }) => !video && !this.#locks.has(who));
    for (const [voice, element] of this.#voices) {
      if (voices.includes(voice)) continue;
      element.srcObject = null;
      element.remove();
      this.#voices.delete(voice);
    }
    for (const voice of voices) {
      if (this.#voices.has(voice)) continue;
      const element = document.createElement("audio");
      this.#voices.set(voice, element);
      this.#sounds.append(element);
      element.srcObject = new MediaStream([voice.track]);
      this.#play(element);
    }
    if (!this.#voices.size) this.silent = false;
  }

  #play(element: HTMLAudioElement): Promise<void> {
    return element.play().catch((error) => {
      if ((error as DOMException).name !== "NotAllowedError" || this.silent) return;
      this.silent = true;
      this.onchange();
    });
  }

  /** Only in answer to a press. */
  async sound(): Promise<void> {
    this.silent = false;
    await Promise.all([...this.#voices.values()].map((element) => this.#play(element)));
    this.#changed();
  }

  people(): Person[] {
    const [microphone, camera, screen] = KINDS.map((kind) => this.#mine.get(kind));
    const { who } = this.#seat;
    const speaking = (who: string, muted: boolean) => !muted && this.#speaking.includes(who);
    const muted = microphone?.muted ?? true;
    const me: Person = {
      who, name: this.#seat.name, mine: true, muted, speaking: speaking(who, muted), locked: false,
      camera: camera?.video, screen: screen?.video,
    };
    const coming = this.#connection?.coming() ?? [];
    return [me, ...this.#people.map(({ who, name, sends }): Person => {
      const muted = sends.find(({ kind }) => kind === "microphone")?.muted ?? true;
      const video = (kind: Kind) =>
        coming.find((one) => one.who === who && one.shown.kind === kind && !one.shown.muted)?.video;
      return {
        who, name, mine: false, muted, speaking: speaking(who, muted), locked: this.#locks.has(who),
        camera: video("camera"), screen: video("screen"),
      };
    })];
  }

  // What we send.

  /** Sends something, also what was turned on before joining. From now on it is ours to stop. */
  send(kind: Kind, track: MediaStreamTrack): void {
    if (this.ended) return track.stop();
    this.#mine.get(kind)?.track.stop();
    const since = performance.now();
    const video = kind === "microphone" ? undefined : new Video(track);
    this.#mine.set(kind, { track, muted: false, video });
    // Pulled out, or the browser took back what it had allowed, or whoever shared their screen
    // pressed the browser's own button.
    track.addEventListener("ended", () => {
      if (this.#mine.get(kind)?.track !== track) return;
      const { muted } = this.#mine.get(kind)!;
      this.#off(kind);
      // Another one may be there, but not for one that never worked.
      const worked = performance.now() - since > 2_000;
      if (kind !== "screen" && !muted && worked) void this.#on(kind).catch(() => {});
    });
    this.#then();
    this.#changed();
  }

  async #on(kind: Kind): Promise<void> {
    // The browser asks the person in between, who may press again.
    if (this.#opening.has(kind) || this.ended) return;
    this.#opening.add(kind);
    try {
      this.send(kind, await OPEN[kind]());
    } catch (error) {
      if (!this.ended) throw error;
    } finally {
      this.#opening.delete(kind);
    }
  }

  /** The camera's light goes out now, not when the server has answered. */
  #off(kind: Kind): void {
    this.#mine.get(kind)?.track.stop();
    if (!this.#mine.delete(kind)) return;
    this.#then();
    this.#changed();
  }

  async microphone(on: boolean): Promise<void> {
    const mine = this.#mine.get("microphone");
    if (!mine) {
      if (!on) return;
      await this.#on("microphone");
      // Some browsers play sound once they may listen.
      if (this.silent) await this.sound();
      return;
    }
    // It stays open, so that the first word after that is heard as well.
    mine.track.enabled = on;
    mine.muted = !on;
    this.#then();
  }

  async camera(on: boolean): Promise<void> {
    if (on) await this.#on("camera");
    else this.#off("camera");
  }

  async share(on: boolean): Promise<void> {
    if (on) await this.#on("screen");
    else this.#off("screen");
  }

  leave(): void {
    this.#end("left");
  }

  #end(why: Ended): void {
    if (this.ended) return;
    this.ended = why;
    this.#say({ say: "leave" });
    this.#hangUp();
    this.#stay();
    for (const timer of this.#timers) clearTimeout(timer);
    for (const { track } of this.#mine.values()) track.stop();
    this.#mine.clear();
    this.#connection?.close();
    this.#sounds.remove();
    this.#sealer.close();
    removeEventListener("pagehide", this.#leaves);
    this.#joined?.no(new Error("it ended"));
    this.onended(why);
  }
}
