# Spjallapp

Private chat, group chat and calls in one app, all end-to-end encrypted, with a server you run
yourself. Early: it works on a Mac and an iPhone, has been tried in an Android emulator, and is not for
messages that matter yet.

Chats are [Matrix](https://matrix.org), so the encryption is Matrix's own and not something made up
here. Calls are MatrixRTC. The app sends and receives them with [LiveKit](https://livekit.io)'s Rust
SDK, which has some fixes of ours, through a call server that we wrote ourselves. The windows are drawn
with [Rune](https://github.com/anomalyco/rune).

- `crates/app`: the app, all of the below put together, with the system's notices. The library
  `spjallapp` is the same for all systems; `crates/android` is what Android starts it with.
- `crates/ui`: the windows. They know nothing of Matrix or LiveKit.
- `crates/model`: what goes between the windows and the rest, as plain types.
- `crates/chat`: accounts, chats, devices and the checking of who is who.
- `crates/meet`: calls in chats: who is in one, ringing and keys.
- `crates/call`: one call: capturing, sending, receiving.
- `crates/relay`: the call server, which passes on the encrypted voice, video and screens of everybody
  in a call. It speaks the part of LiveKit's language that our app and page use, so both work with
  LiveKit's server as well.
- `crates/guests`: the service behind links to calls, which people without an account open in a
  browser. `web`: the page they get.
- `crates/host`: those two and the way in from the web with its certificate, as one program for a
  server.
- `site`: https://spjall.app, where the Mac app is downloaded from and looks for new versions.
  `docs/releasing.md` says how one is released.
- `crates/servers`: all servers on one machine, for tests and for trying it.
- `crates/bench`, `crates/spike`: measures a shared screen over made-up bad networks, and a bare
  window around a call. `compare/iroh-live` measures iroh-live the same way, in its own workspace.
- `vendor/livekit`: LiveKit's Rust SDK 0.15.0 with some fixes: the first seconds of a screen are no
  longer sent at 0.3 Mbit/s (`src/rtc_engine/peer_transport.rs`, `start_bitrate_answered`), a track
  that is muted is always switched off, also after a new connection, and the call's server cannot
  switch it on (`src/room/track/mod.rs`, `src/room/mod.rs`), and what is said of the tracks one wants
  is said in order (`src/room/participant/remote_participant.rs`). A track is off until it is
  encrypted (`hold` in `src/room/track/mod.rs`), no offer is made while a sender is only half set up,
  which could have a video arrive as VP8 and then not at all (`hold_offers` in
  `src/rtc_engine/peer_transport.rs`), whoever asks for a new offer while the last one is just being
  finished gets one, without which nothing new ever arrived, and an offer that is never answered
  begins the connection anew (both `src/rtc_engine/rtc_session.rs`), nonsense from the call's server is an error and not the end of the
  app, a microphone or speaker that could not be changed goes on, and a microphone can be off
  while the others are heard (both `src/platform_audio/mod.rs`).
- `vendor/webrtc-sys`: its WebRTC wrapper 0.4.2 with six changes: 3% of lost packets no longer
  chokes the sender (`src/peer_connection_factory.cpp`, `HoldRateOnLossFieldTrials`), an NV12
  picture shown where it is made no longer ends the app and one with ten bits a colour is turned
  into eight (both `src/video_frame_buffer.cpp`), a screen on X11 has the pointer in it
  (`src/desktop_capturer.cpp`), sound can go back to whatever device the system uses
  (`src/audio_device_controller.cpp`), and a microphone that did not stop is told so again
  (`src/adm_proxy.cpp`).
- `vendor/matrix-sdk-base`, `vendor/matrix-sdk-crypto`: two parts of matrix-rust-sdk. In the first,
  what somebody says about being in a call no longer stays unread when their device was not known
  yet. In the second, whoever has two devices can be asked to compare pictures, also when the asking
  comes before the device is known. Nothing that encrypts is touched; `Cargo.toml` says more.
- `vendor/str0m-rust-crypto`: part of str0m, the WebRTC in our call server. It makes the certificate of
  a connection itself, instead of with a large library in C.
- `vendor/str0m`: str0m 0.26.0 itself with two changes. It forgot packets that were lost twice, and
  then a shared screen stood still for three seconds. And its passwords for finding a way could be
  calculated.

## Try it

    scripts/try.sh

That opens the app twice, as Anna and as Bjorn, on servers that only this Mac can reach. macOS asks
for the camera, the microphone and the screen when you first turn each on; after allowing the
screen, quit the app and start it again. Use headphones if both microphones are on. What they wrote
is gone when both are closed.

`scripts/camera-test.sh` takes a picture with each way of using the camera.

## Windows and Linux

    scripts/app-windows.sh    # on this Mac: out/spjallapp.exe
    scripts/app-linux.sh      # on a Linux machine: out/spjallapp-linux-x86_64.tar.gz

Each script says at its top what it needs. The Linux app has only been started on Debian 13 with X11,
up to where one signs in. A machine without a desktop on it needs these for that:
`libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2 mesa-vulkan-drivers libasound2t64 gnome-keyring`.
Neither app has been in a real call yet.

## iPhone and Android

    scripts/app-ios.sh        # on a Mac: out/ios-sim/Spjallapp.app, for the simulator
    scripts/app-ios.sh device # out/ios/Spjallapp.app, for a phone; needs Apple's certificate and profile
    scripts/testflight.sh     # the same for the App Store, and sends it to TestFlight
    scripts/app-android.sh    # out/spjallapp.apk

Each script says at its top what it needs and how to install what it makes. Chats, notices and calls
with made-up pictures have been tried in both. What only a real phone can show has not been: the
camera, the microphone, where the sound comes out, and a call while the phone is locked.

A phone does not tell of messages and calls while the app is closed. That needs a service that wakes
the phone through Apple and Google, which is not made yet.

Everybody in a call says what they can decode, in the names of their tracks, and a video is sent
with the best that all of them have: H.265 while everybody has it, as Macs do. LiveKit has no
hardware encoder on Windows and none for H.265 on most Linux machines, so there a screen is VP9,
made by the processor. `crates/call/src/codecs.rs` decides.

## Calls by link

Somebody with an account can make a link to a call, `https://<server>/call/<id>#<secret>`, and
whoever gets it can join in a browser. Such a call is a room of its own, never a chat's call. All its
keys are made from the secret, which stays on people's devices: browsers do not send what is after
the `#`, and neither does the app. Sound and pictures that are not encrypted are refused by everybody.

What that does not do:

- Whoever has the link can join and listen, and so can whoever they pass it on to. Names in such a
  call are what people wrote themselves, not checked.
- The page comes from the server each time it is opened. A dishonest server could send another page
  that gives away the secret, and hear and see everything in that call. The app has nothing to fear
  from that for its chats, nor for calls by link that nobody is in with a browser.
- The key is the same for as long as the link lasts. Somebody who recorded what went over the network
  and gets hold of the link later can open the recording.
- The secret stays in the history of the browser it was opened in.
- The server sees who made a link and until when it lasts, the names and internet addresses of those
  who join, when, who is speaking and how much is sent. It does not see the secret, sound or pictures.

The page is made with Node 24 or newer, and has one dependency, `livekit-client`:

    cd web
    npm ci
    npm test
    npm run build

## Host it

`server/host/` has everything to run Spjallapp's servers on one small Linux machine with a domain. See
`server/host/README.md`.

## What is kept where

A device keeps its messages, what is half written and an index to search in one folder, all
encrypted, with the key in the system's keychain. Signing out removes all of it. Old messages come
back on a new device with the recovery key, which is shown once and kept by nobody but you. The
search never leaves the device: the server cannot read what it would search in.

The server cannot read messages, files or calls. It does see who is in which chat and when they
write, the names of chats, and reactions: Matrix does not encrypt those yet.

Which microphone, speaker and camera calls use is in the file `devices` beside it, if somebody chose
one. It has the names of those devices and what the system calls them, and nothing else.

## Test it

    scripts/get-server.sh
    (cd web && npm ci && npm test && npm run build)
    cargo test

The tests of `crates/chat` and `crates/meet` start servers of their own, and skip with a word about
it when the servers are not installed. One of them joins a call by link with a real browser without a
window, when Playwright's Chromium or Chrome is there. That browser cannot reach the microphone, the
camera or the speakers. That `crates/host` gets a certificate is only tested with Let's Encrypt's own
test server: `crates/host/tests/host.rs` says how. With `SPJALLAPP_CALLS=livekit` LiveKit's call server
is used instead of ours, to see which of the two a mistake is in.

## Measure it

    cargo build --release
    RUST_LOG=off target/release/spjallapp-bench --codec h265 --net bad-up
    RUST_LOG=off target/release/spjallapp-bench --codec h265 --net bad-up --server livekit

The second one has LiveKit's server in the middle (`brew install livekit`) instead of ours. `--help`
tells the rest. The numbers are only good on a machine that is not busy. Runs at the same
time need `--port`s 200 apart.

## Licence

AGPL-3.0-only, see `LICENSE`. What is under `vendor/` is LiveKit's and the Matrix.org Foundation's, under
Apache-2.0, and str0m's, under MIT, with the changes named above.
