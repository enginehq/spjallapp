// From opening the link to leaving the call.

import { type LocalAudioTrack, type LocalVideoTrack, TrackEvent, isE2EESupported } from "livekit-client";
import { Call, type Ended, openCamera, openMicrophone } from "./call.ts";
import { type Link, read } from "./keys.ts";
import { type Refusal, Refused, join, look } from "./service.ts";
import { Lobby, Room, say } from "./view.ts";
import { words as w } from "./words.ts";

document.documentElement.lang = w.lang;
document.title = `${w.title} · Spjallapp`;

const REFUSALS: Record<Refusal, [string, string]> = {
  over: [w.end_over, w.end_over_help],
  full: [w.end_full, w.end_full_help],
  "too-fast": [w.end_fast, w.end_fast_help],
  "try-again": [w.end_failed, w.end_failed_help],
};

/** What went wrong with a microphone or a camera, for people. */
function denied(error: unknown, no: string, missing: string): string {
  return error instanceof DOMException && error.name === "NotAllowedError" ? no : missing;
}

let link: Link;
/** Kept for coming back, in this page only. */
let microphone: LocalAudioTrack | undefined;
let camera: LocalVideoTrack | undefined;

function start(): void {
  const found = read(new URL(location.href));
  if (!found) return say(w.end_broken, w.end_broken_help);
  if (!window.isSecureContext || !navigator.mediaDevices || !isE2EESupported()) {
    return say(w.end_old, w.end_old_help);
  }
  link = found;
  void lobby();
}

function refused(error: unknown): void {
  const why = error instanceof Refused ? error.why : "try-again";
  const again = { label: w.again, press: () => void lobby() };
  // A link that is over does not come back.
  say(...REFUSALS[why], why === "over" ? undefined : again);
}

async function lobby(): Promise<void> {
  let until: number;
  try {
    ({ until } = await look(link.id));
  } catch (error) {
    return refused(error);
  }
  const set = () => view.set({ microphone: !!microphone, camera });
  // Each one once at a time: the browser asks the person in between, for as long as that takes.
  const busy = new Set<string>();
  const once = async (what: string, work: () => Promise<void>) => {
    if (busy.has(what)) return;
    busy.add(what);
    view.trouble();
    await work().finally(() => busy.delete(what));
    set();
  };
  let gone = false;
  const view = new Lobby({
    microphone: () =>
      void once("microphone", async () => {
        if (microphone) {
          microphone.stop();
          microphone = undefined;
          return;
        }
        try {
          const opened = await openMicrophone();
          // Allowed only after joining without it: then it is turned on in the call.
          if (gone) return opened.stop();
          microphone = opened;
          // Pulled out, or the browser took back what it had allowed.
          opened.once(TrackEvent.Ended, () => {
            if (microphone !== opened) return;
            microphone = undefined;
            set();
          });
        } catch (error) {
          view.trouble(denied(error, w.no_microphone, w.missing_microphone));
        }
      }),
    camera: () =>
      void once("camera", async () => {
        if (camera) {
          camera.stop();
          camera = undefined;
          return;
        }
        try {
          const opened = await openCamera();
          if (gone) return opened.stop();
          camera = opened;
          opened.once(TrackEvent.Ended, () => {
            if (camera !== opened) return;
            camera = undefined;
            set();
          });
        } catch (error) {
          view.trouble(denied(error, w.no_camera, w.missing_camera));
        }
      }),
    join: (name) =>
      void once("join", async () => {
        view.busy(true);
        try {
          const call = await Call.join(link, await join(link.id, name));
          gone = true;
          view.close();
          talk(call);
        } catch (error) {
          gone = true;
          stop();
          // Not the error itself: it may say more than somebody wants on a shared screen.
          if (!(error instanceof Refused)) console.error("joining did not work");
          refused(error);
        }
      }),
  });
  view.show(until);
  set();
}

function stop(): void {
  microphone?.stop();
  camera?.stop();
  microphone = camera = undefined;
}

function talk(call: Call): void {
  const attempt = async (work: () => Promise<unknown>, no: string, missing: string) => {
    view.trouble();
    try {
      await work();
    } catch (error) {
      view.trouble(denied(error, no, missing));
    }
    if (!call.ended) set();
  };
  const me = () => call.people()[0]!;
  const view = new Room({
    microphone: () =>
      void attempt(() => call.microphone(me().muted), w.no_microphone, w.missing_microphone),
    camera: () => void attempt(() => call.camera(!me().camera), w.no_camera, w.missing_camera),
    share: () => void attempt(() => call.share(!me().screen), w.no_screen, w.no_screen),
    sound: () => void call.sound(),
    leave: () => void call.leave(),
  });
  const set = () => {
    const people = call.people();
    const [mine] = people;
    view.set({
      people,
      lost: call.lost,
      silent: call.silent,
      camera: !!mine?.camera,
      sharing: !!mine?.screen,
    });
  };

  const awake = keepAwake();
  const end = (why: Ended) => {
    awake();
    view.close();
    stop();
    const back = { label: w.join_again, press: () => void lobby() };
    if (why === "over") say(w.end_over, w.end_over_help);
    else if (why === "out") say(w.end_out, w.end_out_help);
    else if (why === "left") say(w.end_left, w.end_left_help, back);
    else if (why === "broken") say(w.end_broken_call, w.end_broken_call_help, back);
    else {
      // The link may have ended while the connection was gone.
      say(w.end_lost, w.end_lost_help, back);
    }
  };
  call.onchange = set;
  call.onnews = (news, name) => view.news(w[news](name));
  call.onended = end;
  view.show();
  set();
  // It may have ended before anybody listened.
  if (call.ended) return end(call.ended);
  const [sound, picture] = [microphone, camera];
  microphone = camera = undefined;
  if (sound) void attempt(() => call.send(sound), w.no_microphone, w.missing_microphone);
  if (picture) void attempt(() => call.send(picture), w.no_camera, w.missing_camera);
}

/** A phone would turn its screen off, and the camera with it. Returns how to let it. */
function keepAwake(): () => void {
  let lock: WakeLockSentinel | undefined;
  let over = false;
  const ask = () => {
    if (document.visibilityState !== "visible") return;
    navigator.wakeLock?.request("screen").then(
      (got) => {
        lock = got;
        // The call ended before the browser had answered.
        if (over) void got.release();
      },
      () => {},
    );
  };
  ask();
  document.addEventListener("visibilitychange", ask);
  return () => {
    over = true;
    document.removeEventListener("visibilitychange", ask);
    void lock?.release();
  };
}

// Another link put into the same tab changes only what is after the #, and loads nothing.
addEventListener("hashchange", () => location.reload());
start();
