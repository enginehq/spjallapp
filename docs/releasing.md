# Releasing the Mac app

People download it from https://spjall.app, and it brings its own new versions with
[Sparkle](https://sparkle-project.org). It is signed with Engine ehf.'s Developer ID (team MY7DY8QYX5)
and notarized by Apple. `scripts/app-mac.sh` still makes a copy for this Mac only, which has no
Sparkle in it and does not update itself.

## Before the first release from another Mac

- `ASC_KEY_PATH`, `ASC_KEY_ID` and `ASC_ISSUER_ID` say which App Store Connect key to use, or
  `SIGNING_ENV` names a file that sets them.
- The certificate "Developer ID Application: Engine ehf." is in the login keychain.
- The key that signs updates is in `~/.keys/spjallapp-sparkle-ed25519.key`, or where `SPARKLE_KEY`
  says. **It is nowhere else. Without it nobody who has the app can ever get an update, and whoever
  has it can make updates: keep a copy in a safe place.** `release/update-key.pub` is its public half.
- `cf` is signed in to the Cloudflare account Engine Apps, and `bun install` was run in `site`.

## Every release

1. Raise `release/build-number`, always, and `version` in `Cargo.toml` when people should see a new
   number. Commit, and push to `main`.
2. Build it, try `out/release/Spjallapp.app`, and publish it:

       scripts/distribute-mac.sh
       scripts/publish-mac.sh "What changed" --dry-run
       scripts/publish-mac.sh "What changed"

Installed apps look once a day, or when somebody chooses "Check for updates" in the settings, and ask
before they change anything. Publishing refuses a build that is not notarized, is older than what is
out, or was not made of what `main` holds.

Never change the address of the feed or the key in `release/update-key.pub`: the apps that people have
trust only those.

## The source goes along

`matrix-rust-rtc`, which finds out who is in a call, is under the AGPL. Whoever gets the app has a
right to the source of all of it: the site links to the repository, and https://spjall.app/mac/source
leads to exactly what the newest release was made of. `scripts/licences.py` writes the licences of everything else into the app, and stops when a new
dependency has one that nobody has looked at.

## The site

`site` is spjall.app: pages in `public`, in English and Icelandic, and `src/worker.ts`, which hands
out the app and its feed from the bucket `spjallapp-updates`. (`web` is something else: the page that
opens links to calls.)

    cd site
    bun install
    bun run dev      # http://localhost:3000
    bun run test
    bun run deploy

`scripts/site-pictures.sh` takes the pictures of the app again. The text in the keyhole is a real
message, encrypted with Megolm.
