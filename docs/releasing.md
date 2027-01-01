# Releasing the app

The Mac first, the others after it.

People download the Mac app from https://spjall.app, and it brings its own new versions with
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

Installed apps look once a day, or when somebody chooses "Check for Updates…" in the menu, and ask
before they change anything. Publishing refuses a build that is not notarized, is older than what is
out, or was not made of what `main` holds.

Never change the address of the feed or the key in `release/update-key.pub`: the apps that people have
trust only those.

## Windows, Android and Linux

They look for new versions themselves, once a day or when somebody asks in Settings → About, and trust
the same key as the Mac app (`crates/app/src/newer.rs`). They have the same number as the Mac's, from
`release/build-number`. Everything is built on this Mac; what each needs is at the top of its own script,
`scripts/app-*.sh`.

    scripts/distribute-others.sh windows android linux-x86_64 linux-aarch64
    scripts/publish-others.sh windows "What changed" --dry-run
    scripts/publish-others.sh windows "What changed"

and the same for each of the others. An app that somebody builds with `scripts/app-*.sh` has no number
and looks for nothing.

- **Android** takes a new version only when the same key has signed it as the one that is there.
  `SPJALLAPP_KEYSTORE` names the file with that key and `SPJALLAPP_KEYSTORE_PASS` its password. **Without
  them nobody who has the app can ever get an update: keep a copy in a safe place.** Never publish one
  that was signed with the key for trying.
  Engine's is `~/.keys/spjallapp-android.jks`, with the password beside it in
  `spjallapp-android.properties`.
- **Windows** programs are signed with Engine's certificate from Certum (`scripts/sign-windows.sh`). Its
  key is in Certum's cloud: sign in to SimplySign Desktop with the code from your phone before you build.
  Windows may still warn of a new program until enough people have it.
- **Linux** gets a `.tar.gz` for `~/.local`, and new versions replace the program in it.

Before one is published for the first time its link leads nowhere: publish first, and put the link on the
site afterwards.

## The source goes along

`matrix-rust-rtc`, which finds out who is in a call, is under the AGPL. Whoever gets the app has a
right to the source of all of it: the site links to the repository, and https://spjall.app/mac/source
leads to exactly what the newest release was made of, as `/windows/source` and so on do.
`scripts/licences.py` writes down the licences of everything else, and stops when a new dependency has
one that nobody has looked at.

## The site

`site` is spjall.app: pages in `public`, and `src/worker.ts`, which hands
out the apps and what they read about new versions from the bucket `spjallapp-updates`. (`web` is something else: the page that
opens links to calls.)

    cd site
    bun install
    bun run dev      # http://localhost:3000
    bun run test
    bun run deploy

`scripts/site-pictures.sh` takes the pictures of the app again. The text in the keyhole is a real
message, encrypted with Megolm.
