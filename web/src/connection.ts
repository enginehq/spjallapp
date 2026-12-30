// One connection for voice and video with the call server: what we send in it, and the sections in
// which something of the others comes. As in crates/call/src/connection.rs.
//
// Nothing can be sent or played in it that is not encrypted: whatever sends and whatever receives
// goes through the worker before any offer speaks of it, and for good.

import { type Sealer, sealable } from "./sealer.ts";
import { Video } from "./video.ts";
import { type Kind, type Offer, type Shown, SIZES, type Sends, type Size } from "./wire.ts";

/** Receiving sections of each sort that are there from the beginning. With them the first who come
 * need no larger offer than the one before. */
const AHEAD = 3;
/** In bits per second. */
const VOICE = 48_000;

/** One size that a video is sent in. */
export interface Layer {
  /** How many times smaller than it comes. */
  smaller: number;
  bits: number;
  frames: number;
}

interface Sending {
  kind: Kind;
  transceiver: RTCRtpTransceiver;
  /** From the smallest. How many there are cannot change. */
  layers: Layer[];
  /** Nothing while it is turned off. */
  track?: MediaStreamTrack;
  muted: boolean;
  saidMuted: boolean;
  /** How many of its sizes anybody wants. */
  wanted: number;
  /** The server has it. */
  sent: boolean;
}

interface Section {
  video: boolean;
  transceiver: RTCRtpTransceiver;
  /** For the worker. */
  line: number;
  has?: Something | Before;
}

interface Something {
  who: string;
  shown: Shown;
  /** The first offer that asked for it. */
  asked?: number;
  /** It comes. */
  comes?: Coming;
}

/** Until an offer without it was answered, the server may still send in a section what was there
 * before. This is that offer's number, once it was made. */
interface Before {
  leftOut?: number;
}

/** Something of somebody else that comes. */
export interface Coming {
  who: string;
  shown: Shown;
  mid: string;
  track: MediaStreamTrack;
  /** For whoever shows it, when there is something to see. */
  video?: Video;
}

const isSomething = (has: Section["has"]): has is Something => !!has && "who" in has;

/** The one kind of video that every browser and the app have, with every camera and on every phone,
 * and what repairs it. The app sends nothing else either in a call that browsers can be in. */
function onlyVp8(transceiver: RTCRtpTransceiver): void {
  const all = RTCRtpReceiver.getCapabilities("video")?.codecs ?? [];
  const ours = all.filter(({ mimeType }) => /^video\/(vp8|rtx)$/i.test(mimeType));
  // Older ones cannot choose, and take it by themselves.
  if (ours.length) transceiver.setCodecPreferences?.(ours);
}

/** The sizes to send something in that is so large, from the smallest. */
export function layers(kind: Kind, [width, height]: Size): Layer[] {
  if (kind === "microphone") return [];
  if (kind === "screen") {
    return [
      { smaller: 2, bits: 250_000, frames: 3 },
      { smaller: 1, bits: 5_000_000, frames: 15 },
    ];
  }
  const long = Math.max(width, height);
  const times = long >= 960 ? [4, 2, 1] : long >= 480 ? [2, 1] : [1];
  return times.map((smaller) => {
    const size = long / smaller;
    if (size <= 320) return { smaller, bits: 160_000, frames: 20 };
    if (size <= 640) return { smaller, bits: 450_000, frames: 20 };
    if (size <= 960) return { smaller, bits: 800_000, frames: 25 };
    return { smaller, bits: 1_700_000, frames: 30 };
  });
}

/** The offer, and in it that voices that were lost are sent once more when the server asks. WebRTC
 * does it, and does not offer it by itself. */
export function withRepeats(offer: string): string {
  return offer.replace(/^a=rtpmap:(\d+) opus\/48000\/2\r\n/gm, "$&a=rtcp-fb:$1 nack\r\n");
}

/** With how many bits a second a video begins. A screen needs them at once to be readable, and a
 * camera does not. */
export function beginsWith(kind: Kind, layers: Layer[]): number {
  const most = layers.reduce((sum, { bits }) => sum + bits, 0) * 0.9;
  return kind === "screen" ? most : Math.min(most, 1_000_000);
}

/** The answer, and in it with how many bits a second to begin in the section `mid`: otherwise Chrome
 * begins with very few, and takes seconds to find out that there can be more. */
export function withBeginning(answer: string, mid: string, bits: number): string {
  const says = `x-google-start-bitrate=${Math.round(bits / 1000)}`;
  return answer
    .split(/^(?=m=)/m)
    .map((section) => {
      if (!section.includes(`\r\na=mid:${mid}\r\n`)) return section;
      return section.replace(/^a=rtpmap:(\d+) VP8\/90000\r\n/gim, `$&a=fmtp:$1 ${says}\r\n`);
    })
    .join("");
}

function sizeOf(track: MediaStreamTrack): Size {
  const { width = 1280, height = 720 } = track.getSettings();
  return [width, height];
}

export class Connection {
  readonly pc: RTCPeerConnection;
  /** It found its way at some time. */
  connected = false;
  readonly #sealer: Sealer;
  readonly #me: string;
  readonly #sends: Sending[] = [];
  /** The sections of videos that are not sent any more, which the server was not told yet. */
  #stopped: string[] = [];
  readonly #sections: Section[] = [];
  /** What was asked for and not given: it was gone. Until the server tells something new of who is
   * there, there is no use in asking again. */
  readonly #gone = new Set<number>();
  /** The number of the last offer, and whether its answer has yet to come. */
  #offers = 0;
  #inFlight = false;
  /** Something is to be offered, and with it another way through the network is looked for. */
  #due = true;
  #restart = false;
  /** The first video was begun with. */
  #begun = false;
  /** As it is with the offer whose answer has yet to come. */
  #restarting = false;

  constructor(sealer: Sealer, me: string, onstate: () => void) {
    this.#sealer = sealer;
    this.#me = me;
    this.pc = new RTCPeerConnection({ bundlePolicy: "max-bundle", ...sealable() });
    this.pc.addEventListener("connectionstatechange", onstate);
    for (let i = 0; i < AHEAD; i++) {
      this.#section(false);
      this.#section(true);
    }
  }

  close(): void {
    this.pc.close();
  }

  // What we send.

  /** Sends this and nothing else as that kind, or nothing. */
  async send(kind: Kind, track: MediaStreamTrack | undefined, muted: boolean): Promise<void> {
    const before = this.#sends.find((one) => one.kind === kind && one.track);
    if (before) before.muted = muted;
    if (before?.track === track) return;
    this.#due = true;
    const sizes = track ? layers(kind, sizeOf(track)) : [];
    if (before && (!track || before.layers.length !== sizes.length)) {
      before.transceiver.direction = "inactive";
      if (before.layers.length && before.transceiver.mid !== null) this.#stopped.push(before.transceiver.mid);
      [before.track, before.sent] = [undefined, false];
      await before.transceiver.sender.replaceTrack(null);
    }
    if (!track) return;
    const free = (one: Sending) => one.kind === kind && one.layers.length === sizes.length;
    const sending = this.#sends.find(free) ?? this.#add(kind, track, sizes);
    if (sending.track !== track) {
      const { transceiver } = sending;
      if (!sending.track) [transceiver.direction, sending.wanted] = ["sendonly", sizes.length];
      [sending.track, sending.muted, sending.layers] = [track, muted, sizes];
      await transceiver.sender.replaceTrack(track);
    }
    sending.muted = muted;
    await this.#limit(sending);
  }

  #add(kind: Kind, track: MediaStreamTrack, layers: Layer[]): Sending {
    const sendEncodings: RTCRtpEncodingParameters[] = layers.length
      ? layers.map(({ smaller, bits, frames }, i) => ({
          ...(layers.length > 1 && { rid: SIZES[i] }),
          scaleResolutionDownBy: smaller,
          maxBitrate: bits,
          maxFramerate: frames,
        }))
      : [{ maxBitrate: VOICE }];
    const transceiver = this.pc.addTransceiver(track, { direction: "sendonly", sendEncodings });
    this.#sealer.whose(this.#sealer.line(transceiver.sender, layers.length > 0), this.#me);
    if (layers.length) onlyVp8(transceiver);
    const wanted = layers.length;
    const sending: Sending = {
      kind, transceiver, layers, track, muted: false, saidMuted: false, wanted, sent: false,
    };
    this.#sends.push(sending);
    return sending;
  }

  /** How much of a video is made: no more sizes than anybody wants. */
  async #limit({ kind, transceiver, layers, wanted }: Sending): Promise<void> {
    if (!layers.length) return;
    const parameters = transceiver.sender.getParameters();
    parameters.encodings.forEach((encoding, i) => {
      const { smaller, bits, frames } = layers[i]!;
      encoding.active = i < wanted;
      encoding.scaleResolutionDownBy = smaller;
      [encoding.maxBitrate, encoding.maxFramerate] = [bits, frames];
    });
    // Text that is late can be read; text that is blurred cannot.
    if (kind === "screen") parameters.degradationPreference = "maintain-resolution";
    // Then it makes more than it has to, which is no reason to end the call.
    await transceiver.sender.setParameters(parameters).catch(() => {});
  }

  async wanted(mid: string, sizes: number): Promise<void> {
    const sending = this.#sends.find((one) => one.track && one.transceiver.mid === mid);
    if (!sending) return;
    sending.wanted = sizes;
    await this.#limit(sending);
  }

  /** What was silenced, or not any more, since it was offered. */
  silenced(): { mid: string; muted: boolean }[] {
    // The offer without it may have to wait for the answer to the last one, and until then everybody
    // would be shown a video that nothing comes of.
    const stopped = this.#stopped.splice(0).map((mid) => ({ mid, muted: true }));
    if (this.#inFlight) return stopped;
    const news = this.#sends.filter((one) => one.sent && one.saidMuted !== one.muted);
    return stopped.concat(news.map((one) => {
      one.saidMuted = one.muted;
      return { mid: one.transceiver.mid!, muted: one.muted };
    }));
  }

  // What comes.

  #section(video: boolean): Section {
    const transceiver = this.pc.addTransceiver(video ? "video" : "audio", { direction: "recvonly" });
    const section = { video, transceiver, line: this.#sealer.line(transceiver.receiver, video) };
    if (video) onlyVp8(transceiver);
    this.#sections.push(section);
    return section;
  }

  /** The server said who is there: what it did not give may be there again. */
  lookAgain(): void {
    this.#gone.clear();
  }

  /** Asks for these and nothing else. */
  get(all: { who: string; shown: Shown }[]): void {
    for (const section of this.#sections) {
      const { has } = section;
      if (!isSomething(has)) continue;
      const now = all.find((one) => one.who === has.who && one.shown.number === has.shown.number);
      if (now) {
        has.shown = now.shown;
        if (has.comes) has.comes.shown = now.shown;
        continue;
      }
      // At once, and not only when the server has read that.
      this.#sealer.whose(section.line);
      section.has = {};
      this.#due = true;
    }
    for (const { who, shown } of all) {
      const there = ({ has }: Section) => isSomething(has) && has.shown.number === shown.number;
      if (this.#gone.has(shown.number) || this.#sections.some(there)) continue;
      const video = shown.kind !== "microphone";
      const free = this.#sections.find((section) => section.video === video && !section.has);
      const section = free ?? this.#section(video);
      this.#sealer.whose(section.line, who);
      section.has = { who, shown };
      this.#due = true;
    }
  }

  coming(): Coming[] {
    return this.#sections.flatMap(({ has }) => (isSomething(has) && has.comes ? [has.comes] : []));
  }

  // Offers.

  /** Looks for another way through the network with the next offer. */
  restart(): void {
    this.#restart = this.#due = true;
  }

  /** The web socket is another one: what was offered on the last may not have come, nor its
   * answer. */
  sayAgain(): void {
    this.#stopped = [];
    this.#inFlight = false;
    this.#due = true;
    this.#restart ||= this.#restarting;
    this.#restarting = false;
    for (const { has } of this.#sections) if (has && !isSomething(has)) has.leftOut = undefined;
  }

  /** What to offer now, if anything. One is answered before the next is made. */
  async offer(): Promise<Offer | undefined> {
    if (this.#inFlight || !this.#due) return undefined;
    const { sdp: made = "" } = await this.pc.createOffer({ iceRestart: this.#restart });
    let sdp = withRepeats(made);
    try {
      await this.pc.setLocalDescription({ type: "offer", sdp });
    } catch {
      // Some take only what they made themselves.
      sdp = made;
      await this.pc.setLocalDescription({ type: "offer", sdp });
    }
    const number = ++this.#offers;
    [this.#inFlight, this.#due] = [true, false];
    [this.#restarting, this.#restart] = [this.#restart, false];

    const offer: Offer = { number, sdp, sends: {}, gets: {} };
    for (const one of this.#sends) {
      const { track, transceiver, kind, muted, layers } = one;
      if (!track) continue;
      one.saidMuted = muted;
      const [width, height] = layers.length ? sizeOf(track) : [0, 0];
      const sizes = layers.map(({ smaller }): Size => [
        Math.round(width / smaller),
        Math.round(height / smaller),
      ]);
      offer.sends[transceiver.mid!] = { kind, muted, sizes } satisfies Sends;
    }
    for (const { has, transceiver } of this.#sections) {
      if (isSomething(has)) {
        has.asked ??= number;
        offer.gets[transceiver.mid!] = has.shown.number;
      } else if (has) {
        has.leftOut = number;
      }
    }
    return offer;
  }

  /** Returns what of ours the server does not take. */
  async answered(number: number, sdp: string, gets: string[], refused: string[]): Promise<Kind[]> {
    if (!this.#inFlight || number !== this.#offers) return [];
    const first = this.#begun ? undefined : this.#sends.find((one) => one.track && one.layers.length);
    const mid = first?.transceiver.mid;
    if (first && mid) {
      this.#begun = true;
      sdp = withBeginning(sdp, mid, beginsWith(first.kind, first.layers));
    }
    await this.pc.setRemoteDescription({ type: "answer", sdp });
    this.#inFlight = this.#restarting = false;

    for (const section of this.#sections) {
      const { has, transceiver, video } = section;
      if (isSomething(has)) {
        if (gets.includes(transceiver.mid!)) {
          if (has.comes) continue;
          const { track } = transceiver.receiver;
          const { who, shown } = has;
          has.comes = { who, shown, mid: transceiver.mid!, track, ...(video && { video: new Video(track) }) };
        } else if (has.asked !== undefined) {
          this.#gone.add(has.shown.number);
          this.#sealer.whose(section.line);
          section.has = {};
          this.#due = true;
        }
      } else if (has?.leftOut !== undefined && has.leftOut <= number) {
        section.has = undefined;
      }
    }
    const ours = this.#sends.filter((one) => one.track && one.transceiver.mid !== null);
    for (const one of ours) one.sent = !refused.includes(one.transceiver.mid!);
    return ours.filter((one) => !one.sent).map((one) => one.kind);
  }
}
