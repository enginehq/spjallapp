# What to add next

What WhatsApp has that Spjallapp could use, what it should not have, and where each setting belongs.
Compared on 30 December 2026: the settings of WhatsApp for the Mac and what is written about its newest
features, against Spjallapp's build 8.

This is a proposal. Nothing in it is built, and neither the order nor what to skip is decided yet. Take
a line out when it is done.

## What is there already

- **Messages:** replies, reactions, editing, deleting, drafts, pictures and files with a caption,
  typing, and marks for sent, received and read.
- **Chats:** private and group chats, invitations, muting, and search in chats and messages.
- **Calls:** voice and video, sharing a screen, links that open in a browser, a window of its own, and
  the choice of camera, microphone and speaker.
- **Safety:** the list of devices, checking who is who, and a recovery key.

## 1. First: missed every day

| What | Today | To know when building it |
|---|---|---|
| Photo library on a phone | The button for files opens only files | Rune has the picker, `Tx::pick_photos`, for iPhone and Android. It gives `FileHandle`s where `attach` in `crates/ui/src/window.rs` takes paths, and on an iPhone the file is gone when the last handle is dropped |
| Taking a photo | Not possible | Rune has nothing for it, so the system's own camera has to be opened by us |
| Voice messages | Cannot be recorded | Record, listen before sending, play in the chat. Asks for the microphone the first time |
| Playing video and sound | "Cannot be played here yet. Save it to play it." | The same player as for voice messages |
| Forwarding | Not possible | Files too, without sending them from the device again if that can be done |
| Pinning and archiving chats | Not possible | Should follow to a person's other devices |
| Missed calls and a list of calls | A missed call leaves nothing to find later | A line in the chat, and a list of all calls |

Start with photos and the camera, then voice messages and playing.

## 2. Before the App Store

TestFlight does without these. The App Store does not.

| What | Why |
|---|---|
| Deleting one's account, in the app | Apple's rule 5.1.1(v), for every app where people can make an account. A page that says how is not enough |
| Blocking a person | Apple's rule 1.2, for apps where people send each other things |
| Reporting a person or a message | The same rule. It needs somebody who reads the reports, and a contact address. The server cannot read messages, so a report has to bring along what it is about, and say so |

Rule 1.2 also asks for a way to filter what is objectionable. How an app that nobody can look into
answers that has to be found out before it is sent in.

## 3. Next

- **Notices:** leave out what the message says, turn the sound off, mute for 1 hour, 8 hours or a week.
  Muting is only on or off today.
- **App lock** with Face ID or Touch ID.
- **Disappearing messages**, chosen for each chat.
- **Photos, files and links** of a chat on a page of their own.
- **Starred messages** for oneself, and **pinned messages** for everybody in a chat.
- **Groups:** set a picture, write a description, make somebody an admin, and suggest names after an @.
  Who is an admin is shown today, but cannot be changed.
- **Quality of photos:** smaller, or as they are.

Small things that were also missing: marking a chat as unread, going straight to the message that names
me, the marks for sent and read in the list of chats, and swiping back from the edge on an iPhone.

## 4. Maybe

Polls, sharing where one is, saving a chat as a file, a page that shows what takes up space, previews of
links, and when somebody was last here.

## Not

Status, channels, communities, AI, a shop for stickers, avatars, a proxy, numbers about the network, and
a choice of "everyone, contacts, nobody" for every little thing. Spjallapp is for private chats and
calls. Hiding one's internet address in calls is not needed either: calls go through our server.

## What these cost in privacy

Say it in the app where it matters, and change the privacy page on the site along with it.

- **Disappearing messages** do not stop anybody from taking a picture of the screen or copying the text.
- **Previews of links:** the device of whoever sends has to open the page, so that site sees its
  address. Never let the server or whoever receives it do that. It needs a switch.
- **When somebody was last here** tells others when one uses the app. Off unless turned on.
- **Pinned chats, starred messages, blocked people:** what Matrix keeps in an account or as the state of
  a chat is not encrypted, so our server could see it. Encrypt it ourselves, or say so.

## Settings

WhatsApp has nearly everything, but it is hard to find. Appearance is in two places, what is about calls
is under Privacy, deleting an account is only explained, and some pages hold one switch.

So each setting has one place:

| Page | What is on it |
|---|---|
| Account | Name, picture, password, sign out, delete account |
| Privacy | Read marks, blocked people, app lock, disappearing messages, recovery key |
| Notifications | What the message says, sound, muted chats |
| Chats | Theme, quality of photos, archived chats, space used |
| Calls | Camera, microphone, speaker |
| Devices | One's devices |
| About | Version, updates, privacy policy, licences |

- Today there are Account, General, Privacy, Devices and Calls (`Part` in `crates/ui/src/window.rs`).
  General goes away when what is on it has moved to Chats and About.
- A page is only there when it has something on it.
- What is about one chat, like muting it, stays in that chat.
- On a phone each is a page of its own; on a computer they are beside the list. Both are there already.

## Where this is from

- WhatsApp: [groups, events and calls](https://blog.whatsapp.com/new-feature-roundup-updates-to-group-chats-events-calls-channels-and-more),
  [missed calls](https://blog.whatsapp.com/new-feature-roundup-missed-call-messages-new-status-stickers-and-more)
- About WhatsApp: [Omnichat](https://blog.omnichat.ai/whatsapp-features/),
  [TechRepublic](https://www.techrepublic.com/article/news-whatsapp-cheat-sheet/),
  [Sammy Guru](https://sammyguru.com/whatsapp-new-features-roundup/)
- Apple: [deleting accounts](https://developer.apple.com/help/app-review/guideline-reference/5-1-1-account-deletion/),
  [the rules for apps](https://developer.apple.com/app-store/review/guidelines/)
