// The call: joining it, who is in it, and what we send. It knows nothing of how it looks.

import {
  BaseKeyProvider,
  DisconnectReason,
  type LocalTrack,
  LoggerNames,
  type Participant,
  type RemoteTrackPublication,
  Room,
  RoomEvent,
  Track,
  type TrackPublication,
  VideoPresets,
  type VideoTrack,
  createLocalAudioTrack,
  createLocalScreenTracks,
  createLocalVideoTrack,
  getLogger,
} from "livekit-client";
import { at, ends } from "./clock.ts";
import { type Link, keyOf } from "./keys.ts";
import { Locks } from "./locks.ts";
import { Refused, type Seat } from "./service.ts";

export interface Person {
  who: string;
  name: string;
  mine: boolean;
  muted: boolean;
  speaking: boolean;
  /** What they send is not encrypted, or not with this link's key: it is neither heard nor seen. */
  locked: boolean;
  camera?: VideoTrack;
  screen?: VideoTrack;
}

/** "out" is when the time of the link has run out while we were in, "over" when the server closed the
 * call, "broken" when the part of the page that encrypts does not run any more. */
export type Ended = "left" | "out" | "over" | "lost" | "broken";

class Keys extends BaseKeyProvider {
  constructor() {
    super({
      // As the app has it. Keys are never derived from old ones, and one that is wrong for one
      // picture is not thrown away for the next.
      ratchetWindowSize: 0,
      failureTolerance: -1,
      keyringSize: 256,
    });
  }

  async set(link: Link, who: string): Promise<void> {
    const key = await keyOf(link, who);
    const material = await crypto.subtle.importKey("raw", key, "HKDF", false, ["deriveBits", "deriveKey"]);
    this.onSetEncryptionKey(material, who, 0);
  }
}

/** How long the worker may take to begin. */
const WORKER = 10_000;
/** How often those who could not be read are looked at again. */
const LOOK = 2_000;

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
  readonly #keys = new Keys();
  readonly #room: Room;
  readonly #worker: Worker;
  /** Whose keys are in. Nobody is listened to before that. */
  readonly #known = new Set<string>();
  readonly #locks = new Locks();
  readonly #sounds = document.createElement("div");
  /** What is being opened or on its way to the others. LiveKit does not stop it for us before it is
   * there. */
  readonly #coming = new Map<Track.Source, LocalTrack | undefined>();
  readonly #ready: Promise<void>;
  readonly #looking: number;
  /** Stops waiting for the link to run out. */
  #stay: () => void = () => {};

  private constructor(link: Link) {
    this.#link = link;
    this.#worker = new Worker("/call/page/worker.js", { type: "module" });
    this.#ready = new Promise((resolve, reject) => {
      this.#worker.addEventListener("message", ({ data }) => data?.kind === "initAck" && resolve());
      const broken = () => {
        reject(new Error("the worker does not run"));
        this.#cut("broken");
      };
      // Without it everybody would seem to be there, and nobody could be heard or hear us.
      this.#worker.addEventListener("error", broken);
      this.#worker.addEventListener("messageerror", broken);
      setTimeout(() => reject(new Error("the worker does not begin")), WORKER);
    });
    // Whoever joins waits for it, and later nobody does.
    this.#ready.catch(() => {});
    this.#looking = window.setInterval(() => void this.#look(), LOOK);
    // It would tell the console, which other people may read over a shared screen, about everybody.
    // Not with setLogLevel, which leaves notes about it in the browser.
    for (const name of Object.values(LoggerNames)) getLogger(name).setDefaultLevel("error");
    this.#room = new Room({
      // Only as large as it is shown, and only what somebody looks at.
      adaptiveStream: true,
      dynacast: true,
      encryption: { keyProvider: this.#keys, worker: this.#worker },
      publishDefaults: {
        // The one that every browser and the app can read, with every camera and on every phone.
        videoCodec: "vp8",
        videoEncoding: VideoPresets.h720.encoding,
        screenShareEncoding: { maxBitrate: 5_000_000, maxFramerate: 15 },
      },
    });
    this.#sounds.hidden = true;
    document.body.append(this.#sounds);
    this.#listen();
  }

  static async join(link: Link, seat: Seat): Promise<Call> {
    const call = new Call(link);
    const room = call.#room;
    // The server ends it as well, but it may not be there to do so. Joining can take until after the
    // end, so this begins now.
    const end = ends(seat, Date.now());
    if (end !== undefined) call.#stay = at(end, () => call.#cut("out"));
    try {
      await call.#ready;
      await call.#keys.set(link, seat.who);
      // Before connecting, so that nothing is ever sent without.
      await room.setE2EEEnabled(true);
      // Whom to listen to is not for the server to say.
      await room.connect(seat.url, seat.token, { autoSubscribe: false });
      if (room.localParticipant.identity !== seat.who) throw new Error("the server mixed us up");
      for (const person of room.remoteParticipants.values()) await call.#meet(person);
      // Nobody was told yet if it ended in between.
      if (call.ended) throw new Refused("try-again");
    } catch (error) {
      const over = call.ended === "over" || call.ended === "out";
      await call.leave();
      throw over ? new Refused("over") : error;
    }
    return call;
  }

  async #meet(person: Participant): Promise<void> {
    if (!this.#known.has(person.identity)) {
      await this.#keys.set(this.#link, person.identity);
      this.#known.add(person.identity);
    }
    for (const publication of person.trackPublications.values()) this.#take(publication, person);
    this.#changed();
  }

  /** Listens to and looks at something, if it is encrypted. */
  #take(publication: TrackPublication, person: Participant): void {
    if (person.isLocal || !this.#known.has(person.identity)) return;
    (publication as RemoteTrackPublication).setSubscribed(publication.isEncrypted);
  }

  #changed(): void {
    this.silent = !this.#room.canPlaybackAudio;
    this.onchange();
  }

  #listen(): void {
    const changed = () => this.#changed();
    this.#room
      .on(RoomEvent.ParticipantConnected, (person) => {
        void this.#meet(person);
        this.onnews("joined", person.name || "");
      })
      .on(RoomEvent.ParticipantDisconnected, (person) => {
        this.#locks.forget(person.identity);
        this.onnews("left", person.name || "");
        changed();
      })
      .on(RoomEvent.TrackPublished, (publication, person) => {
        this.#take(publication, person);
        changed();
      })
      .on(RoomEvent.TrackSubscribed, (track, publication) => {
        if (!publication.isEncrypted) publication.setSubscribed(false);
        else if (track.kind === Track.Kind.Audio) this.#sounds.append(track.attach());
        changed();
      })
      .on(RoomEvent.TrackUnsubscribed, (track) => {
        for (const element of track.detach()) element.remove();
        changed();
      })
      .on(RoomEvent.EncryptionError, (_, person) => {
        if (!person) return;
        this.#locks.failed(person.identity, performance.now());
        changed();
      })
      .on(RoomEvent.TrackUnpublished, changed)
      .on(RoomEvent.TrackMuted, changed)
      .on(RoomEvent.TrackUnmuted, changed)
      .on(RoomEvent.LocalTrackPublished, changed)
      .on(RoomEvent.LocalTrackUnpublished, changed)
      .on(RoomEvent.ActiveSpeakersChanged, changed)
      .on(RoomEvent.AudioPlaybackStatusChanged, changed)
      .on(RoomEvent.Reconnecting, () => {
        this.lost = true;
        changed();
      })
      .on(RoomEvent.SignalReconnecting, () => {
        this.lost = true;
        changed();
      })
      .on(RoomEvent.Reconnected, () => {
        this.lost = false;
        for (const person of this.#room.remoteParticipants.values()) void this.#meet(person);
        changed();
      })
      .on(RoomEvent.Disconnected, (reason) => {
        if (reason === DisconnectReason.CLIENT_INITIATED) this.#end("left");
        else if (reason === DisconnectReason.ROOM_DELETED) this.#end("over");
        else this.#end("lost");
      });
  }

  /** The camera's light goes out now, not when the server has answered. */
  #stop(): void {
    for (const track of this.#coming.values()) track?.stop();
    for (const { track } of this.#room.localParticipant.trackPublications.values()) track?.stop();
  }

  #end(why: Ended): void {
    if (this.ended) return;
    this.ended = why;
    clearInterval(this.#looking);
    this.#stay();
    this.#stop();
    this.#sounds.remove();
    this.#worker.terminate();
    this.onended(why);
  }

  /** Ends it from here, for another reason than that somebody wants to leave. */
  #cut(why: Ended): void {
    this.#end(why);
    this.#room.disconnect().catch(() => {});
  }

  /** Whether something came out of those who could not be read. */
  async #look(): Promise<void> {
    for (const who of this.#locks.all()) {
      const person = this.#room.remoteParticipants.get(who);
      let came = 0;
      for (const { track } of person?.trackPublications.values() ?? []) {
        for (const one of (await track?.getRTCStatsReport())?.values() ?? []) {
          if (one.type !== "inbound-rtp") continue;
          // What could not be read is made up from the sound before it, and counted as that.
          const sound = (one.totalSamplesReceived - one.concealedSamples) / 48_000;
          came += (one.framesDecoded ?? 0) + (sound || 0);
        }
      }
      this.#locks.looked(who, came);
      if (!this.#locks.has(who)) this.#changed();
    }
  }

  people(): Person[] {
    const { localParticipant, remoteParticipants } = this.#room;
    return [localParticipant, ...remoteParticipants.values()].map((person) => {
      const video = (source: Track.Source) => {
        const publication = person.getTrackPublication(source);
        const track = publication?.videoTrack;
        return publication && track && !publication.isMuted ? track : undefined;
      };
      const plain = [...person.trackPublications.values()].some((one) => !one.isEncrypted);
      return {
        who: person.identity,
        name: person.name ?? "",
        mine: person.isLocal,
        muted: !person.isMicrophoneEnabled,
        speaking: person.isSpeaking && person.isMicrophoneEnabled,
        locked: !person.isLocal && (plain || this.#locks.has(person.identity)),
        camera: video(Track.Source.Camera),
        screen: video(Track.Source.ScreenShare),
      };
    });
  }

  /** Opens something and sends it. Until it is there it is ours to stop, whatever happens. */
  async #send(source: Track.Source, open: () => LocalTrack | Promise<LocalTrack>): Promise<void> {
    // The browser asks the person in between, who may press again.
    if (this.#coming.has(source)) return;
    this.#coming.set(source, undefined);
    let track: LocalTrack | undefined;
    try {
      track = await open();
      this.#coming.set(source, track);
      if (!this.ended) await this.#room.localParticipant.publishTrack(track);
      if (this.ended) track.stop();
    } catch (error) {
      track?.stop();
      if (!this.ended) throw error;
    } finally {
      this.#coming.delete(source);
    }
  }

  /** Whether there is something to turn on and off, or it has to be opened first. */
  #has(source: Track.Source): boolean {
    return !!this.#room.localParticipant.getTrackPublication(source);
  }

  /** Sends something that was turned on before joining. */
  send(track: LocalTrack): Promise<void> {
    return this.#send(track.source, () => track);
  }

  async microphone(on: boolean): Promise<void> {
    if (on && !this.#has(Track.Source.Microphone)) {
      await this.#send(Track.Source.Microphone, openMicrophone);
      // Some browsers play sound once they may listen.
      return this.#room.startAudio().catch(() => {});
    }
    await this.#room.localParticipant.setMicrophoneEnabled(on);
  }

  async camera(on: boolean): Promise<void> {
    if (on && !this.#has(Track.Source.Camera)) return this.#send(Track.Source.Camera, openCamera);
    await this.#room.localParticipant.setCameraEnabled(on);
  }

  async share(on: boolean): Promise<void> {
    if (on) return this.#send(Track.Source.ScreenShare, openScreen);
    await this.#room.localParticipant.setScreenShareEnabled(false);
  }

  /** Only in answer to a press. */
  sound(): Promise<void> {
    return this.#room.startAudio();
  }

  async leave(): Promise<void> {
    this.#stop();
    try {
      await this.#room.disconnect();
    } finally {
      this.#end("left");
    }
  }
}

export const openMicrophone = () => createLocalAudioTrack();
export const openCamera = () => createLocalVideoTrack({ resolution: VideoPresets.h720.resolution });

async function openScreen(): Promise<LocalTrack> {
  const [screen] = await createLocalScreenTracks({
    // Without the sound of the screen: the app takes only one voice from each person.
    audio: false,
    // Letters must stay sharp; that they move smoothly matters less.
    contentHint: "detail",
    selfBrowserSurface: "exclude",
    surfaceSwitching: "include",
  });
  return screen!;
}
