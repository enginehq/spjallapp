# Your own Spjallapp server

One Linux server for a family or a small team: chats, files and calls. It runs two programs in
Docker: Tuwunel (accounts and chats), and `spjallapp-host` (the way in from the web with its
certificate, calls, and links to calls for people without an account).

## What you need

- A Linux server with a public IPv4 address. 2 processor cores, 2 GB of memory and 20 GB of disk are
  a good start. Files that people send fill the disk. In a call the server sends everybody's picture
  to everybody else: four people with 2 Mbit/s each make 24 Mbit/s out.
- [Docker Engine](https://docs.docker.com/engine/install/) with `docker compose`. Tried with Docker 29
  on Debian 13.
- A domain name that only this server uses, such as `chat.example.com`. People's names will be
  `@anna:chat.example.com`. **It cannot be changed later.**
- One DNS record: type `A`, from that name to the server's IPv4 address. No `AAAA` record. If your
  DNS company offers to stand in between ("proxy"), turn that off: calls do not go through it.
- Port 443 open, for TCP and for UDP, in the firewall of the server and of the company you rent it
  from. With TCP it is chats, files and starting a call; with UDP it is sound and pictures. On networks
  that block UDP they go over TCP. No other port is needed.
- A clock that is right. Most Linux servers see to that themselves (`timedatectl` tells).

## Start

First, on a computer with this whole repository, [Rust](https://rustup.rs), Node 24 or newer and
[Zig](https://ziglang.org/download), make the program and the page for calls by link. They go into
`program/`:

    rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
    scripts/program-for-host.sh

Then copy this folder to the server. In it:

    sudo ./setup.sh chat.example.com
    sudo docker compose up -d --force-recreate
    sudo docker compose ps

After a minute or two both should be `healthy`. In Spjallapp, make an account with your domain as the
server and the invite code that `setup.sh` printed.

`setup.sh` keeps your values in `.env` and writes `settings/` from `templates/`. You can run it again
at any time. It never changes a secret that is there. To change a setting, change it in `templates/`,
not in `settings/`. Then run the first two commands again.

If you can use Docker without `sudo`, leave out `sudo` everywhere. Do not mix the two.

## Invite people

Send them the domain and the invite code, over something private. Whoever has the code can make an
account.

- A code that works once: `sudo ./admin.sh "token issue --once"`
- See the code again: `sudo ./setup.sh`
- A new code: change `INVITE_CODE` in `.env`, then run the first two commands of "Start" again. The
  old one stops working. Accounts stay.

## Calls by link

Anybody with an account can make a link to a call, `https://chat.example.com/call/…#…`, and send it to
somebody who has none. That person opens it in a browser, writes a name and is in the call. A link
lasts a day, and its maker can end it before that: then everybody is out. It opens one call of its own, never a chat or a chat's calls.

- Whoever has the link can join, listen and look, also somebody it was passed on to. Everybody in the
  call can see who is there, but the names are only what people wrote themselves. Send a link over
  something private, and make a new one for the next call.
- The part after `#` is the key. Browsers do not send it to the server, and Spjallapp does not either.
  It stays in the history of the browser it was opened in.
- **People in a browser have to trust the server; people in the app do not.** The page comes from the
  server each time. Whoever controls the server can send a page that gives away the key, and then hear
  and see that call, with everybody in it. If the server may be against you, use the app and a chat.
- A call by link does not change its key when somebody leaves. Somebody who recorded the encrypted
  call on the way and gets hold of the link later can open the recording.

How many people fit in such a call, how long links may last and how many one person can have is in
`templates/spjallapp.toml`. All links end at once with:

    sudo docker compose stop web
    sudo rm data/web/links.toml
    sudo docker compose start web

That ends the calls in chats too; people can start them again.

## Wake iPhones

An iPhone rings for a call and tells of messages while the app is closed only if this server asks
Apple to wake it. Apple allows that to whoever made the app, with a key from
https://developer.apple.com/account/resources/authkeys (for "Apple Push Notifications service"). So it
works with an app that you built and signed yourself, and not with somebody else's. Put the key in
`data/web/apple.p8` and in `.env`

    APPLE_KEY_ID=the ten letters in the name of the key
    APPLE_TEAM=the ten letters of your team
    APPLE_APP=app.spjall

and run `sudo ./setup.sh` and `sudo docker compose up -d --force-recreate`. Without it everything else
works, and iPhones tell of what is new when the app is opened.

Apple sees that something happened, when, and for which phone. Who it is from, in which chat and what it
says is encrypted for the phone, or not sent at all. This server learns that a call rings and whether
it is with video; the call and the messages stay encrypted for it as before.

## Look after it

`admin.sh` runs a command for the chat server. Chats are away for some seconds each time.

    sudo ./admin.sh "users list-users"
    sudo ./admin.sh "users reset-password anna"

The second one signs Anna out everywhere and prints a new password. Old messages come back only with
Anna's own recovery key. You cannot help with that.

Nobody is admin at first, and nobody has to be. With `admin.sh` you can do all of it. If you want
commands in a chat: `sudo ./admin.sh "users make-user-admin anna"`. That puts a chat about the server
in Anna's list. An admin can remove anybody, so choose a good password.

## Reports

People can report a person or a message in the app. The report comes to you, in the chat about the
server that an admin has, with what they wrote and what was in the message. Of a long one only the
beginning comes. That chat is not encrypted.
Until somebody is admin nobody sees the reports, but they wait there. Look at them now and then if you
have people on your server that you do not know, and answer: the app only says that you got it.

## Remove a person

    sudo ./admin.sh "users deactivate bob"

Bob is signed out, leaves all chats and cannot come back with that name. If Bob knows the invite code,
make a new one. Links to calls that Bob made stay good until they run out; see "Calls by link" to end
them all. What is already on Bob's own devices stays there.

## Back up

    sudo ./backup.sh /somewhere/else

Chats are away while it copies, and nobody can make or end a link; calls go on. What was stopped
before stays stopped.
`backup.sh` and `admin.sh` wait for each other.

The file has all accounts, chats and files, which links to calls there are (not the links themselves),
and the secrets from `.env`. Messages in it are still encrypted, but the secrets are not: keep it
somewhere safe, and not only on this server. Delete old ones yourself.

## Restore

On a new server, first point the DNS record at it. Put this folder there. In it:

    sudo tar xzf spjallapp-2027-01-31-030000.tar.gz
    sudo ./setup.sh chat.example.com 203.0.113.7
    sudo ./admin.sh "users clear-one-time-keys"
    sudo docker compose up -d --force-recreate

with your domain and the new server's address. If the server wakes iPhones or has its own certificate,
put `data/web/apple.p8` and `data/web/certificate.pem` back before the second line: they are not in the
backup. On the same server, first run
`sudo docker compose down` and move the old `data/chat` and `data/web/links.toml` away. Do not leave out the
third line: without it some new messages cannot be read. Whatever was sent after the backup is gone
from the server.

A device that somebody signed in with after the backup was made is not known to the server any more, and
the app then removes all it kept there, as it does for a device that was signed out from afar. Tell
people first, so that they make a recovery key or write down what they need.

Links to calls are as they were when the backup was made. One that was ended after that works again
until its time runs out. If that matters, end them all before the last line:

    sudo rm -f data/web/links.toml

If you use Docker without `sudo`, unpack the backup and run `setup.sh` as the user who runs the server
from now on. Both programs run as that user: `setup.sh` changes `RUN_AS` in `.env`, and stops if
something in `data/` belongs to somebody else. With `sudo`, it gives `settings/` and `data/` to whoever
`RUN_AS` says.

## Update

1. Make a backup.
2. Put the new version of this folder, with a new `program/`, over the old one. `.env` and `data/` stay.
3. `sudo ./setup.sh`, then `sudo docker compose up -d --force-recreate`

The first start can take long. Do not stop it: `sudo docker compose logs -f chat` shows what it does.
Do not go back to an older version with the same data. Restore the backup instead.

The versions are fixed in `compose.yaml`. Look for a new version of this folder now and then, at least
when Tuwunel reports a security hole. Update Linux and Docker too.

## What the server can see

It cannot see what is in messages, files and calls. They are encrypted on people's devices.

It can see, and so can you, and whoever gets into the server or its backups:

- who has an account, their name and picture, their devices, when they are online and from which
  internet address
- who is in which chat, the chat's name, picture and description, and who invited whom
- who sends when, how much, and to which chat; who has received and read how far
- reactions (the thumbs up itself), and which message they belong to
- which chats somebody has pinned, archived or muted, and which messages are starred or pinned, but not
  what is in them
- whom somebody has blocked, and everything in a report: people send those to you, with the message that
  they are about
- who is in which call with whom, when, how long, how much they send, and who is speaking
- who made a link to a call and until when it lasts, and the names that people who opened it wrote,
  and their internet addresses

It can also hold back, delete or lose things. It cannot read along by adding a device to somebody's
account: Spjallapp gives keys only to devices that their owner has approved. People should still compare
their safety codes, because that is what shows whether the server gave them the right person.

Somebody who deletes their account in the app is signed out, leaves all chats, and nobody can take the
name again. What they sent stays with the people they sent it to, and encrypted on the server.

It talks to no other chat servers. Its logs have warnings and errors, not messages. The text of a
deleted message is gone from the server at once, but not from older backups. A file that was sent
with it may stay, encrypted.

## When calls do not connect

If chats work but calls do not, it is almost always the port or the address.

1. `sudo docker compose ps`: both must be `healthy`.
2. `https://chat.example.com/calls/` in a browser must say `OK`.
3. `ADDRESS` in `.env` must be the server's public IPv4 address. If it is not:
   `sudo ./setup.sh chat.example.com 203.0.113.7`, then start again as above.
4. Port 443 must be open for UDP too, which is easy to forget. When it is not, calls work over TCP,
   but sound and pictures stop now and then.
5. Behind a home router: forward port 443 to the server, for TCP and for UDP. When the internet company
   gives you a new address, do step 3 again. If calls only fail at home, the router cannot reach its own
   public address from inside.
6. If it only fails for one person, let them try another network, such as their phone's. Some offices
   and hotels let nothing through but web pages, and look into what goes over port 443. Calls do not
   work there.
7. `sudo docker compose logs --tail 50 web chat` says what went wrong.

If nothing works at all, not even step 2, look at `sudo docker compose logs web`. Most often the
certificate is missing, because the DNS record is wrong or port 443 is closed. It is tried again after a
minute, and then less and less often. `sudo docker compose restart web` tries at once.

A call takes 64 people, and one address may have 128 connections open, which is enough for some thirty
devices behind one router. `docker compose logs web` says when somebody asks for more than any app of
ours does. The program gets 1 GB of memory at most (`mem_limit` in `compose.yaml`), so that chats go on
if somebody finds a way to keep it busy.

With many people in calls, let Linux keep more of what arrives while the program is busy:
`echo net.core.rmem_max=8388608 | sudo tee /etc/sysctl.d/60-spjallapp.conf`, then `sudo sysctl --system`
and `sudo docker compose restart web`.

## Another port

When something else on the machine has port 443, set `PORT=8450` or another one in `.env` and run
`setup.sh` again. Do it before anybody makes an account: their app remembers the port. People then write
`chat.example.com:8450` as the server. Their names do not have the port in them.

Let's Encrypt only gives certificates to port 443, so you have to bring your own. Put the key and the
whole chain in one file, `data/web/certificate.pem`, which `RUN_AS` in `.env` can read. It is seen
within a few seconds, also when you put a new one there. On a machine that
only people in your Tailscale network should reach, that is

    umask 077
    tailscale cert --min-validity 720h --cert-file - --key-file - machine.example.ts.net > new.pem
    mv new.pem data/web/certificate.pem

Do it again when the log asks for it, which is when a third of its time is left: every two months.

## Why there is no TURN server

TURN is for networks that let nothing through but port 443. Here calls can use that port themselves.
