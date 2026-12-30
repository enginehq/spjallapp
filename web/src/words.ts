// Every word on the page.

export const words = {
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

/** A day and a time, today without the day. */
export function when(time: number): string {
  const at = new Date(time);
  const today = at.toDateString() === new Date().toDateString();
  const day = today ? {} : ({ weekday: "long", day: "numeric", month: "long" } as const);
  const mine = navigator.language.startsWith("en") ? navigator.language : "en-GB";
  return at.toLocaleString(mine, { hour: "numeric", minute: "2-digit", ...day });
}
