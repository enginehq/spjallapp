# What to add next

What WhatsApp has that Spjallapp could use, what it should not have, and where each setting belongs.
Compared on 30 December 2026: the settings of WhatsApp for the Mac and what is written about its newest
features, against Spjallapp's build 8.

What was built since is under "What is there already". The rest is a proposal, and neither the order nor
what to skip is decided yet. Take a line out when it is done.

## What is there already

- **Messages:** replies, reactions, editing, deleting, forwarding, drafts, pictures and files with a
  caption, typing, and marks for sent, received and read. Starred for oneself, pinned for everybody.
- **Photos and sound:** the photo library on a phone, the camera on a phone, and playing videos and sounds in
  the app. Several photos and videos go in one message (MSC4274), with a page for all of them.
- **Looks:** light, dark or as the system is, a colour, and what is behind the chat, on each device.
- **Sidebar:** the list of chats can be hidden (ctrl-cmd-S on a Mac, Ctrl+B elsewhere) or drawn
  narrower and wider by its edge, down to faces only. Each device keeps its own. Without its field,
  search is a box over the window (cmd-K).
- **Chats:** private and group chats, invitations, pinning, archiving, search in chats and messages, and
  the photos, files and links of a chat on a page of their own.
- **Groups:** a picture, a description, admins, and names after an @.
- **Notices:** muting for 1 hour, 8 hours, a week or for good, no sound, and no words of the message.
- **Calls:** voice and video, sharing a screen, links that open in a browser, a window of its own, the
  choice of camera, microphone and speaker, and a list of all calls with those that were missed.
- **Safety:** the list of devices, checking who is who, a recovery key, a lock for the app, and blocking
  and reporting people.
- **Documents:** PDF, web pages, text, Word, Excel and PowerPoint open in the app.
- **While the app is closed:** messages and calls reach an iPhone through Apple, and an Android phone
  through a connection of its own, see below.
- **Account:** changing the name, picture and password, and deleting it.

## 1. First: missed every day

| What | Today | To know when building it |
|---|---|---|
| Voice messages | Cannot be recorded | Record, listen before sending, play in the chat. Asks for the microphone the first time. The player is there |

## 2. Before the App Store

Deleting one's account (Apple's rule 5.1.1(v)), and blocking and reporting (rule 1.2) are in the app. What
is left of rule 1.2 is not code: somebody has to read the reports, and there has to be a contact address
that people find in the app or on the site.

Rule 1.2 also asks for a way to filter what is objectionable. How an app that nobody can look into
answers that has to be found out before it is sent in.

## 3. Next

- **Disappearing messages**, chosen for each chat.
- **Quality of photos:** smaller, or as they are.

Small things that were also missing: marking a chat as unread, going straight to the message that names
me, finding several photos by what was said with them (the SDK does not look there), the marks for sent and read in the list of chats, and swiping back from the edge on an iPhone. And
the place where it was taken stays in a HEIC photo that is sent as a file: it is only taken out of JPEG
photos and videos.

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
  a chat is not encrypted, so our server can see it. The privacy page says so. Better would be to encrypt
  it ourselves.

## Settings

WhatsApp has nearly everything, but it is hard to find. Appearance is in two places, what is about calls
is under Privacy, deleting an account is only explained, and some pages hold one switch.

So each setting has one place:

| Page | What is on it |
|---|---|
| Account | Name, picture, password, sign out, delete account |
| Privacy | Read marks, blocked people, app lock, disappearing messages, recovery key |
| Notifications | What the message says, sound, muted chats |
| Chats | Theme, colour, chat background, documents, quality of photos, archived chats, space used |
| Calls | Camera, microphone, speaker |
| Devices | One's devices |
| About | Version, updates, privacy policy, licences |

- They are there like this now, without what is not built yet (`Part` in `crates/ui/src/window.rs`).
- A page is only there when it has something on it.
- What is about one chat, like muting it, stays in that chat.
- On a phone each is a page of its own; on a computer they are beside the list. Both are there already.

## Documents in the app

PDF, web pages, text, Word, Excel and PowerPoint open in the app, unless that is turned off in
Settings → Chats. Saving is always in the menu of the message and on the page itself.

- A file is from somebody else. It must not run anything, and nobody may learn that it was opened, or
  from where. So a page is shown without scripts and fetches nothing (`crates/app/src/reader.rs`).
- The Finder's own viewer fetches what a web page asks for. On a Mac it only gets Word and the like, and
  only files that begin as such files do.
- Word and the like are read from a copy that is deleted when the page is closed.
- Windows, Linux and Android have no view of their own that could be trusted with a file from somebody
  else. There `crates/read` takes it apart, in Rust, and the window draws what it says. Such a page looks
  less like the original: charts, formats of numbers in Excel and pictures in old PowerPoint files are
  left out.

## What each system does its own way

The windows and what they can do are the same everywhere. What the system has to help with is not:

| | Mac | iPhone | Windows | Linux | Android |
|---|---|---|---|---|---|
| Lock for the app | Touch ID or password | Face ID, Touch ID or code | Windows Hello, once it is set up | The password one logs in with | Finger, face or code |
| Messages and calls while the window is closed | The app goes on | Apple wakes it | The app goes on | The app goes on | The app goes on, with a notice that it does |
| New versions | Sparkle | TestFlight | The app itself | The app itself | The app itself; Android asks once |

- **Android gets nothing through Google.** It would learn who gets messages and when, and phones without
  Google would get none. Instead a small part of the app stays connected (`Waiting.kt`,
  `crates/app/src/waiting.rs`), for which Android wants a notice to be there all the time.
- **New versions outside of the Mac** are described by `latest.txt` on the site, signed with the key that
  Sparkle uses (`crates/app/src/newer.rs`). Whoever has the site can keep them from people, and nothing
  worse. Android also wants them signed with the same key as the first one.

## Where this is from

- WhatsApp: [groups, events and calls](https://blog.whatsapp.com/new-feature-roundup-updates-to-group-chats-events-calls-channels-and-more),
  [missed calls](https://blog.whatsapp.com/new-feature-roundup-missed-call-messages-new-status-stickers-and-more)
- About WhatsApp: [Omnichat](https://blog.omnichat.ai/whatsapp-features/),
  [TechRepublic](https://www.techrepublic.com/article/news-whatsapp-cheat-sheet/),
  [Sammy Guru](https://sammyguru.com/whatsapp-new-features-roundup/)
- Apple: [deleting accounts](https://developer.apple.com/help/app-review/guideline-reference/5-1-1-account-deletion/),
  [the rules for apps](https://developer.apple.com/app-store/review/guidelines/)
