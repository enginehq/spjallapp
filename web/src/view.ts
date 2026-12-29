// What stands on the page. It says what was pressed, and does nothing about it.

import type { VideoTrack } from "livekit-client";
import type { Person } from "./call.ts";
import { type Icon, icon } from "./icons.ts";
import { type Place, beside, places } from "./places.ts";
import { when, words as w } from "./words.ts";

type Child = Node | string | undefined | false;

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  given: Record<string, string | boolean | (() => void)> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(given)) {
    if (typeof value === "function") element.addEventListener(name, value);
    else if (value !== false) element.setAttribute(name, value === true ? "" : value);
  }
  element.append(...children.filter((child): child is Node | string => !!child));
  return element;
}

const page = document.querySelector("main")!;

function show(name: string, ...children: Child[]): void {
  page.className = name;
  page.replaceChildren(...children.filter((child): child is Node | string => !!child));
}

/** Initials on a colour of their own, the same as in the app. */
function face(name: string): HTMLElement {
  const spoken = name.split(/\s+/).map((word) => /[\p{L}\p{N}]/u.exec(word)?.[0]).filter((one) => one);
  const letters = (spoken[0] ?? "") + (spoken.length > 1 ? spoken.at(-1) : "");
  const face = h("span", { class: "face", "aria-hidden": "true" }, letters.toUpperCase());
  let sum = 5381;
  for (const byte of new TextEncoder().encode(name)) sum = (Math.imul(sum, 33) ^ byte) >>> 0;
  face.style.setProperty("--hue", String((sum % 12) * 30 + 15));
  return face;
}

/** A round button whose picture and words change with what it would do. */
class Round {
  readonly element: HTMLButtonElement;
  #said = "";
  constructor(press: () => void, kind = "") {
    this.element = h("button", { type: "button", class: `round ${kind}`, click: press });
  }
  set(picture: Icon, label: string, lit = false): this {
    this.element.classList.toggle("lit", lit);
    if (this.#said !== picture + label) {
      this.#said = picture + label;
      this.element.setAttribute("aria-label", label);
      this.element.title = label;
      this.element.replaceChildren(icon(picture));
    }
    return this;
  }
}

/** Keeps one video element on one track, however often it is asked. */
class Picture {
  readonly element = h("video", { playsinline: true, "aria-hidden": "true" });
  #track?: VideoTrack;
  constructor() {
    this.element.muted = true;
  }
  set(track?: VideoTrack): void {
    if (track === this.#track) return;
    this.#track?.detach(this.element);
    this.#track = track;
    track?.attach(this.element);
  }
}

export interface Ahead {
  microphone: boolean;
  camera?: VideoTrack;
}

/** Before the call: a name, and how it will look. */
export class Lobby {
  readonly #name = h("input", {
    id: "name",
    type: "text",
    maxlength: "40",
    autocomplete: "name",
    "aria-describedby": "name-help",
    required: true,
  });
  readonly #help = h("p", { id: "name-help", class: "small" }, w.name_help);
  readonly #trouble = h("p", { class: "trouble", role: "alert" });
  readonly #join = h("button", { type: "submit", class: "main" }, w.join);
  readonly #picture = new Picture();
  readonly #face = h("div", { class: "middle" }, face(""));
  readonly #microphone: Round;
  readonly #camera: Round;

  constructor(asks: { join: (name: string) => void; microphone: () => void; camera: () => void }) {
    this.#microphone = new Round(asks.microphone);
    this.#camera = new Round(asks.camera);
    this.#name.addEventListener("input", () => {
      this.#face.replaceChildren(face(this.#name.value));
      this.#name.removeAttribute("aria-invalid");
      this.#help.textContent = w.name_help;
      this.#help.classList.remove("wrong");
    });
    this.#ahead({ microphone: false });
    this.#form = h("form", { novalidate: true }, h("h1", {}, w.title), h("label", { for: "name" }, w.name),
      this.#name, this.#help, this.#join);
    this.#form.addEventListener("submit", (event) => {
      event.preventDefault();
      const name = this.#name.value.trim();
      if (name) return asks.join(name);
      this.#help.textContent = w.name_missing;
      this.#help.classList.add("wrong");
      this.#name.setAttribute("aria-invalid", "true");
      this.#name.focus();
    });
  }
  readonly #form: HTMLFormElement;

  show(until: number): void {
    show(
      "lobby",
      h("section", { class: "preview", "aria-label": w.preview },
        h("div", { class: "tile" }, this.#face, this.#picture.element),
        h("div", { class: "buttons" }, this.#microphone.element, this.#camera.element)),
      h("div", { class: "side" }, this.#form, this.#trouble,
        h("p", { class: "small lock" }, icon("lock"), h("span", {}, w.encrypted)),
        h("p", { class: "small" }, w.until(when(until)))),
    );
    this.#name.focus();
  }

  #ahead({ microphone, camera }: Ahead): void {
    this.#microphone.set(microphone ? "mic" : "mic-off", microphone ? w.mute : w.unmute, !microphone);
    this.#camera.set(camera ? "camera" : "camera-off", camera ? w.camera_off : w.camera_on, !camera);
    this.#picture.set(camera);
    this.#picture.element.hidden = !camera;
  }

  set(ahead: Ahead): void {
    this.#ahead(ahead);
  }

  busy(on: boolean): void {
    this.#join.disabled = on;
    this.#join.textContent = on ? w.joining : w.join;
  }

  trouble(text = ""): void {
    this.#trouble.textContent = text;
  }

  /** The picture belongs to the call from now on. */
  close(): void {
    this.#picture.set();
  }
}

class Tile {
  readonly element = h("div", { class: "tile", role: "group" });
  readonly #middle = h("div", { class: "middle" });
  readonly #picture = new Picture();
  readonly #plate = h("div", { class: "plate", "aria-hidden": "true" });
  #said = "";

  constructor() {
    this.element.append(this.#middle, this.#picture.element, this.#plate);
  }

  set(person: Person, screen: boolean): void {
    // Under the lock it goes on, unseen: that is how it shows that it can be read again.
    const track = screen ? person.screen : (person.camera ?? (person.locked && person.screen || undefined));
    this.#picture.set(track);
    this.#picture.element.hidden = !track;
    this.element.classList.toggle("locked", person.locked);
    this.element.classList.toggle("speaking", person.speaking && !screen);
    this.element.classList.toggle("screen", screen);
    this.element.classList.toggle("mine", person.mine && !screen);
    const name = person.mine ? w.you : person.name;
    const muted = person.muted && !screen;
    const said = [name, screen && w.screen, muted && w.microphone_off, person.locked && w.locked];
    const label = said.filter((one) => one).join(". ");
    // Only when it is something else, or a screen reader would begin again each time.
    if (label === this.#said) return;
    this.#said = label;
    this.element.setAttribute("aria-label", label);
    const plate: Child[] = [screen ? icon("screen") : muted && icon("mic-off"), h("span", {}, name)];
    this.#plate.replaceChildren(...plate.filter((one): one is Node => !!one));
    const locked = person.locked && h("p", { class: "small lock" }, icon("lock"), h("span", {}, w.locked));
    this.#middle.replaceChildren(face(person.name), ...(locked ? [locked] : []));
  }

  put([left, top, width, height]: Place): void {
    const { style } = this.element;
    [style.left, style.top] = [`${left}px`, `${top}px`];
    [style.width, style.height] = [`${width}px`, `${height}px`];
    style.setProperty("--face", `${Math.min(96, Math.max(28, Math.min(width, height) * 0.4))}px`);
  }

  close(): void {
    this.#picture.set();
    this.element.remove();
  }
}

export interface Shown {
  people: Person[];
  lost: boolean;
  silent: boolean;
  camera: boolean;
  sharing: boolean;
}

/** The call itself. */
export class Room {
  readonly #tiles = h("div", { class: "tiles" });
  readonly #all = new Map<string, Tile>();
  readonly #note = h("p", { class: "note", role: "status" });
  readonly #news = h("p", { class: "unseen", role: "status" });
  readonly #trouble = h("p", { class: "trouble", role: "alert" });
  readonly #sound: HTMLButtonElement;
  readonly #microphone: Round;
  readonly #camera: Round;
  readonly #share: Round;
  readonly #leave: Round;
  readonly #watch = new ResizeObserver(() => this.#place());
  #forget = 0;
  #screens = 0;

  constructor(asks: {
    microphone: () => void;
    camera: () => void;
    share: () => void;
    sound: () => void;
    leave: () => void;
  }) {
    this.#microphone = new Round(asks.microphone);
    this.#camera = new Round(asks.camera);
    this.#share = new Round(asks.share);
    this.#leave = new Round(asks.leave, "leave").set("hang-up", w.leave);
    this.#sound = h("button", { type: "button", class: "main", click: asks.sound }, w.sound);
    // Phones cannot share their screen from a page.
    this.#share.element.hidden = !navigator.mediaDevices.getDisplayMedia;
  }

  show(): void {
    show(
      "call",
      h("h1", { class: "unseen" }, w.call),
      this.#note,
      this.#news,
      this.#tiles,
      this.#trouble,
      this.#sound,
      h("div", { class: "buttons", role: "group", "aria-label": w.controls },
        this.#microphone.element, this.#camera.element, this.#share.element, this.#leave.element),
    );
    this.#watch.observe(this.#tiles);
    this.#microphone.element.focus();
  }

  set(shown: Shown): void {
    const me = shown.people[0];
    this.#microphone.set(me?.muted ? "mic-off" : "mic", me?.muted ? w.unmute : w.mute, me?.muted);
    this.#camera.set(shown.camera ? "camera" : "camera-off", shown.camera ? w.camera_off : w.camera_on);
    this.#share.set("screen", shown.sharing ? w.share_stop : w.share, shown.sharing);
    this.#sound.hidden = !shown.silent;
    const note = shown.lost ? w.lost_for_now : shown.people.length < 2 ? w.alone : "";
    if (this.#note.textContent !== note) this.#note.textContent = note;

    // One's own screen in one's own window would show itself, over and over.
    const screens = shown.people.filter((person) => person.screen && !person.mine && !person.locked);
    const before = [this.#all.size, this.#screens];
    this.#screens = screens.length;
    const wanted: [string, Person, boolean][] = [
      ...screens.map((person): [string, Person, boolean] => [`${person.who} screen`, person, true]),
      ...shown.people.map((person): [string, Person, boolean] => [person.who, person, false]),
    ];
    for (const [id, tile] of this.#all) {
      if (wanted.some(([one]) => one === id)) continue;
      tile.close();
      this.#all.delete(id);
    }
    const elements = wanted.map(([id, person, screen]) => {
      const tile = this.#all.get(id) ?? new Tile();
      this.#all.delete(id);
      this.#all.set(id, tile);
      tile.set(person, screen);
      return tile.element;
    });
    // Moved only when the order is another one: a video that is moved stands still for a moment.
    const moved = elements.some((element, i) => this.#tiles.children[i] !== element);
    if (moved) this.#tiles.replaceChildren(...elements);
    // Whoever is left stands in the same order, and has more room.
    if (moved || before[0] !== elements.length || before[1] !== screens.length) this.#place();
  }

  #place(): void {
    const { clientWidth: width, clientHeight: height } = this.#tiles;
    const n = this.#all.size;
    const at = this.#screens ? beside(n - 1, width, height) : places(n, width, height);
    [...this.#all.values()].forEach((tile, i) => tile.put(at[i]!));
  }

  /** For whoever cannot see it. */
  news(text: string): void {
    this.#news.textContent = text;
  }

  trouble(text = ""): void {
    clearTimeout(this.#forget);
    this.#trouble.textContent = text;
    if (text) this.#forget = window.setTimeout(() => this.trouble(), 12_000);
  }

  close(): void {
    this.#watch.disconnect();
    clearTimeout(this.#forget);
    for (const tile of this.#all.values()) tile.close();
    this.#all.clear();
  }
}

/** Why there is no call, and what can be done. */
export function say(title: string, help: string, button?: { label: string; press: () => void }): void {
  const heading = h("h1", { tabindex: "-1" }, title);
  const press = button && h("button", { type: "button", class: "main", click: button.press }, button.label);
  show("words", h("div", { class: "side" }, heading, h("p", {}, help), press));
  // What a screen reader stood on is gone.
  heading.focus();
}
