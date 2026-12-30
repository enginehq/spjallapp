// The microphone, the camera and the screen of whoever sits there.

const only = ([track]: MediaStreamTrack[]): MediaStreamTrack => {
  if (!track) throw new DOMException("nothing was opened", "NotFoundError");
  return track;
};

export async function openMicrophone(): Promise<MediaStreamTrack> {
  const audio = {
    autoGainControl: true,
    echoCancellation: true,
    noiseSuppression: true,
    // Only some know it, and the others pass over it.
    voiceIsolation: true,
  } as MediaTrackConstraints;
  return only((await navigator.mediaDevices.getUserMedia({ audio })).getTracks());
}

export async function openCamera(): Promise<MediaStreamTrack> {
  const video = { width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30 } };
  return only((await navigator.mediaDevices.getUserMedia({ video })).getTracks());
}

export async function openScreen(): Promise<MediaStreamTrack> {
  const asked = {
    // Without the sound of the screen: the app takes only one voice from each person.
    audio: false,
    video: { frameRate: { ideal: 15 } },
    selfBrowserSurface: "exclude",
    surfaceSwitching: "include",
  } as DisplayMediaStreamOptions;
  const track = only((await navigator.mediaDevices.getDisplayMedia(asked)).getVideoTracks());
  // Letters must stay sharp; that they move smoothly matters less.
  track.contentHint = "detail";
  return track;
}
