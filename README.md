# Spjallapp

Private chat, group chat and calls in one app, all end-to-end encrypted, with a server you run
yourself. Early: it works on a Mac and an iPhone, has been tried in an Android emulator, and is not for
messages that matter yet.

Chats are [Matrix](https://matrix.org), so the encryption is Matrix's own and not something made up
here. Who is in a call, and everybody's keys for it, is MatrixRTC. Voice and video go over
[WebRTC](https://webrtc.org), Google's own library, through a call server that we wrote ourselves and in
words of our own, so other Matrix apps cannot join these calls. The windows are drawn with
[Rune](https://github.com/anomalyco/rune).

- `crates/app`: the app, all of the below put together, with the system's notices. The library
  `spjallapp` is the same for all systems; `crates/android` is what Android starts it with.
- `crates/notice`: the part of the app that an iPhone starts for a notice while the app is closed, to
  write in who it is from and what it says.
- `crates/ui`: the windows. They know nothing of Matrix or WebRTC.
- `crates/model`: what goes between the windows and the rest, as plain types.
- `crates/chat`: accounts, chats, devices and the checking of who is who.
- `crates/read`: takes documents apart for the windows to draw, where the system has no view for them.
- `crates/meet`: calls in chats: who is in one, ringing and keys.
- `crates/call`: one call: capturing, sending, receiving, and staying in it when the line breaks.
- `crates/relay`: the call server, which passes on the encrypted voice, video and screens of everybody
  in a call. The chat server and `crates/guests` manage it in the words of LiveKit's server, which are
  those that the chat server knows.
- `crates/wire`: what those two say to each other. `web/src/wire.ts` is the same for the page.
- `crates/guests`: the service behind links to calls, which people without an account open in a
  browser. `web`: the page they get.
- `crates/host`: those two and the way in from the web with its certificate, as one program for a
  server.
- `site`: https://spjall.app, where the apps are downloaded from and look for new versions.
  `docs/releasing.md` says how one is released.
- `docs/plan.md`: what could be added next, what should not be, and where each setting belongs.
- `crates/servers`: all servers on one machine, for tests and for trying it.
- `crates/bench`, `crates/spike`: measures a shared screen over made-up bad networks, and a bare
  window around a call. `compare/iroh-live` measures iroh-live the same way, in its own workspace.
- `vendor/webrtc-sys`: what LiveKit wraps Google's WebRTC with, 0.4.2, with six changes: 3% of lost packets no longer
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

Each script says at its top what it needs. The Linux app has been tried on Debian 13 with X11: chats,
documents, the lock and bringing its own new version. A machine without a desktop on it needs these for
that: `libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2 mesa-vulkan-drivers libasound2t64 gnome-keyring`.
The Windows app has been built, and nobody has tried it on Windows yet. Neither app has been in a real
call.

## iPhone and Android

    scripts/app-ios.sh        # on a Mac: out/ios-sim/Spjallapp.app, for the simulator
    scripts/app-ios.sh device # out/ios/Spjallapp.app, for a phone; needs Apple's certificate and profile
    scripts/testflight.sh     # the same for the App Store, and sends it to TestFlight
    scripts/app-android.sh    # out/spjallapp.apk

Each script says at its top what it needs and how to install what it makes. On Android, chats,
documents, notices, taking pictures and calls with made-up pictures have been tried, all in an emulator.
What only a real phone can show has not been: its microphone, where the sound comes out, and how much
battery it takes to stay connected.

An iPhone tells of messages and calls while the app is closed when the server may ask Apple to wake
it: see "Wake iPhones" in `server/host/README.md`. The phone itself writes in who a message is from
and what it says, with a copy of the keys that the app keeps for that (`crates/chat/src/peek.rs`). An
Android phone hears of them itself: a small part of the app stays connected, and shows a notice that it
does (`crates/app/src/waiting.rs`).

Everybody in a call says what they can decode, and a video is sent
with the best that all of them have: H.265 while everybody has it, as Macs do. This WebRTC has no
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

The page is made with Node 24 or newer, and has nothing in it that is not ours:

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
write, what has arrived and was read, the names, pictures and descriptions of chats, reactions, which
messages are starred or pinned, and who is blocked: Matrix does not encrypt those yet. A report about a
message brings what is in it, or the beginning of a long one, to whoever runs the server, and the app
says so.

An iPhone or a Mac can lock the app with a face, a finger or its own code. That keeps out somebody who
holds the unlocked device, and is not another encryption: the key stays in the keychain as before.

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
test server: `crates/host/tests/host.rs` says how.

## Measure it

    cargo build --release
    RUST_LOG=off target/release/spjallapp-bench --codec h265 --net bad-up

`--help` tells the rest. The numbers are only good on a machine that is not busy. Runs at the same time
need `--port`s 200 apart.

## Licence

AGPL-3.0-only, see `LICENSE`. What is under `vendor/` is LiveKit's and the Matrix.org Foundation's, under
Apache-2.0, and str0m's, under MIT, with the changes named above.
