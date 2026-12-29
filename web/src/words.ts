// Every word on the page, in both languages. Icelandic bends names by their place in a sentence,
// which a program cannot do for a name it does not know, so a name always stands in its plain form.

const EN = {
  lang: "en",
  title: "Join a call",
  call: "Call",
  encrypted: "End-to-end encrypted, for whoever has the link.",
  name: "Your name",
  name_help: "The others in the call see it.",
  name_missing: "Write your name first.",
  preview: "How the others will see you",
  join: "Join",
  joining: "Joining…",
  join_again: "Join again",
  again: "Try again",
  until: (when: string) => `The link works until ${when}.`,

  you: "You",
  mute: "Turn microphone off",
  unmute: "Turn microphone on",
  microphone_off: "Microphone is off",
  camera_on: "Turn camera on",
  camera_off: "Turn camera off",
  share: "Share screen",
  share_stop: "Stop sharing",
  leave: "Leave call",
  screen: "Screen",
  controls: "In the call",
  locked: "Cannot be read with this link",
  alone: "Nobody else is here yet",
  joined: (name: string) => `${name} joined`,
  left: (name: string) => `${name} left`,
  sound: "Turn sound on",
  lost_for_now: "The connection was lost. Trying again…",

  no_microphone: "The browser did not allow the microphone. Allow it for this page, next to the address, and try again.",
  no_camera: "The browser did not allow the camera. Allow it for this page, next to the address, and try again.",
  no_screen: "The screen could not be shared. The browser or the computer did not allow it.",
  missing_microphone: "There is no microphone, or another program is using it.",
  missing_camera: "There is no camera, or another program is using it.",

  end_over: "This link is over",
  end_over_help: "It was ended, it ran out, or it was not copied right. Ask whoever sent it for a new one.",
  end_out: "The call is over",
  end_out_help: "Its link has run out. Ask whoever sent it for a new one to go on.",
  end_broken: "This link is not whole",
  end_broken_help: "Its last part is missing. Open the link again, or copy all of it, up to the last letter.",
  end_old: "This browser cannot join",
  end_old_help: "It cannot encrypt a call from end to end, so nothing would keep others from listening. Use a newer Chrome, Edge, Firefox or Safari.",
  end_left: "You left the call",
  end_left_help: "You can come back while the link works.",
  end_lost: "The call was cut off",
  end_lost_help: "The connection was lost and did not come back.",
  end_broken_call: "The call stopped",
  end_broken_call_help: "The part of the page that encrypts it does not run any more. Join again.",
  end_full: "The call is full",
  end_full_help: "Wait until somebody leaves and try again.",
  end_fast: "Too many tries",
  end_fast_help: "Wait a minute and try again.",
  end_failed: "Joining did not work",
  end_failed_help: "Check your connection and try again. Some offices and hotels do not let calls through.",
};

const IS: typeof EN = {
  lang: "is",
  title: "Taka þátt í símtali",
  call: "Símtal",
  encrypted: "Dulkóðað enda á milli, fyrir þá sem hafa hlekkinn.",
  name: "Nafnið þitt",
  name_help: "Hinir í símtalinu sjá það.",
  name_missing: "Skrifaðu fyrst nafnið þitt.",
  preview: "Svona sjá hinir þig",
  join: "Taka þátt",
  joining: "Tengist…",
  join_again: "Koma aftur",
  again: "Reyna aftur",
  until: (when) => `Hlekkurinn gildir til ${when}.`,

  you: "Þú",
  mute: "Slökkva á hljóðnema",
  unmute: "Kveikja á hljóðnema",
  microphone_off: "Slökkt á hljóðnema",
  camera_on: "Kveikja á myndavél",
  camera_off: "Slökkva á myndavél",
  share: "Deila skjá",
  share_stop: "Hætta að deila skjá",
  leave: "Leggja á",
  screen: "Skjár",
  controls: "Í símtalinu",
  locked: "Ekki hægt að lesa með þessum hlekk",
  alone: "Enginn annar er kominn",
  joined: (name) => `${name} er í símtalinu`,
  left: (name) => `${name} fór`,
  sound: "Kveikja á hljóði",
  lost_for_now: "Sambandið rofnaði. Reyni aftur…",

  no_microphone: "Vafrinn leyfði ekki hljóðnemann. Leyfðu hann fyrir þessa síðu, við hliðina á slóðinni, og reyndu aftur.",
  no_camera: "Vafrinn leyfði ekki myndavélina. Leyfðu hana fyrir þessa síðu, við hliðina á slóðinni, og reyndu aftur.",
  no_screen: "Ekki tókst að deila skjánum. Vafrinn eða tölvan leyfði það ekki.",
  missing_microphone: "Enginn hljóðnemi fannst, eða annað forrit er að nota hann.",
  missing_camera: "Engin myndavél fannst, eða annað forrit er að nota hana.",

  end_over: "Þessi hlekkur gildir ekki lengur",
  end_over_help: "Honum var lokað, hann rann út eða var ekki afritaður rétt. Fáðu nýjan hjá þeim sem sendi hann.",
  end_out: "Símtalinu er lokið",
  end_out_help: "Hlekkurinn rann út. Fáðu nýjan hjá þeim sem sendi hann til að halda áfram.",
  end_broken: "Hlekkurinn er ekki heill",
  end_broken_help: "Það vantar aftan á hann. Opnaðu hlekkinn aftur, eða afritaðu hann allan, til síðasta stafs.",
  end_old: "Þessi vafri kemst ekki í símtalið",
  end_old_help: "Hann getur ekki dulkóðað símtal enda á milli og þá gætu aðrir hlustað. Notaðu nýrri Chrome, Edge, Firefox eða Safari.",
  end_left: "Þú fórst úr símtalinu",
  end_left_help: "Þú getur komið aftur á meðan hlekkurinn gildir.",
  end_lost: "Símtalið slitnaði",
  end_lost_help: "Sambandið rofnaði og kom ekki aftur.",
  end_broken_call: "Símtalið stöðvaðist",
  end_broken_call_help: "Sá hluti síðunnar sem dulkóðar það hætti að virka. Komdu aftur í símtalið.",
  end_full: "Símtalið er fullt",
  end_full_help: "Bíddu þar til einhver fer og reyndu aftur.",
  end_fast: "Of margar tilraunir",
  end_fast_help: "Bíddu í mínútu og reyndu aftur.",
  end_failed: "Ekki tókst að tengjast",
  end_failed_help: "Athugaðu nettenginguna og reyndu aftur. Sumar skrifstofur og hótel hleypa símtölum ekki í gegn.",
};

/** The first language in the person's own order that we speak; English when there is none. */
export const words = navigator.languages
  .map((tag) => ({ en: EN, is: IS })[tag.toLowerCase().split("-")[0] as "en" | "is"])
  .find((found) => found) ?? EN;

const DAYS = ["sunnudags", "mánudags", "þriðjudags", "miðvikudags", "fimmtudags", "föstudags", "laugardags"];

/** A day and a time, today without the day. Not every browser knows Icelandic, so it is done here. */
export function when(time: number): string {
  const at = new Date(time);
  if (words === EN) {
    const today = at.toDateString() === new Date().toDateString();
    const day = today ? {} : ({ weekday: "long", day: "numeric", month: "long" } as const);
    const mine = navigator.language.startsWith("en") ? navigator.language : "en-GB";
    return at.toLocaleString(mine, { hour: "numeric", minute: "2-digit", ...day });
  }
  const clock = `${at.getHours()}:${String(at.getMinutes()).padStart(2, "0")}`;
  if (at.toDateString() === new Date().toDateString()) return `kl. ${clock} í dag`;
  return `${DAYS[at.getDay()]} ${at.getDate()}.${at.getMonth() + 1}. kl. ${clock}`;
}
