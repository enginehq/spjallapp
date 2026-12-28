# Spjalla

Private chat and calls, end-to-end encrypted. Now at phase 0: can Rune and LiveKit carry a call
whose shared screen stays sharp and close to live? So far on Mac only.

- `crates/call`: a call, without any window. Join, publish, watch, capture on Mac.
- `crates/spike`: a Rune window around it.
- `crates/bench`: measures a shared screen over made-up bad networks.
- `compare/iroh-live`: the same measurement with iroh-live in place of LiveKit. Its own workspace.
- `vendor/livekit`: LiveKit's Rust SDK 0.15.0 with one fix: the first seconds of a screen are no
  longer sent at 0.3 Mbit/s (`src/rtc_engine/peer_transport.rs`, `start_bitrate_answered`).
- `vendor/webrtc-sys`: its WebRTC wrapper 0.4.2 with one change: 3% of lost packets no longer
  chokes the sender (`src/peer_connection_factory.cpp`, `HoldRateOnLossFieldTrials`).

## Try it

    brew install livekit
    scripts/try-mac.sh

That opens two windows in one call. macOS asks for the camera, the microphone and the screen when
you first turn each on; after allowing the screen, quit the app and start it again. Use
headphones if both microphones are on.

`scripts/camera-test.sh` takes a picture with each way of using the camera.

The server only listens on this Mac. "Copy invite" copies the call's key too, and whoever has the
key can see and hear the call: send it only over something private.

## Measure it

    cargo build --release
    RUST_LOG=off target/release/spjalla-bench --codec h265 --net bad-up

`--help` tells the rest. The numbers are only good on a machine that is not busy. Runs at the same
time need `--port`s 200 apart.

## Licence

AGPL-3.0-only, see `LICENSE`. What is under `vendor/` is LiveKit's, under Apache-2.0.
