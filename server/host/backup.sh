#!/bin/sh
# Copies the secrets, all chats and the links to calls to one file:   ./backup.sh [folder]
# Chats are away while it copies, and nobody can make or end a link to a call: the chats' files only
# fit together when nobody writes to them. Calls go on, and those by link can be joined and end on
# time.
set -eu
umask 077
cd "$(dirname "$0")"
folder=${1:-backups}
mkdir -p "$folder"
. ./maintain.sh
# Now, when no other one runs: two of them may have been started in the same second.
while file=$folder/spjalla-$(date +%Y-%m-%d-%H%M%S).tar.gz && [ -e "$file" ]; do sleep 1; done
trap 'rm -rf "$file.part" "$file.links"; resume' EXIT
pause chat
set -- .env data/chat
if [ -d data/guests ]; then
    # Its service goes on, because it closes the calls of links that run out. The file with the links
    # is always whole, as a new one takes its place in one step; tar would complain about that.
    mkdir -p "$file.links/data/guests"
    links=data/guests/links.toml
    [ ! -e $links ] || cp -p $links "$file.links/$links"
    set -- "$@" -C "$file.links" data/guests
fi
tar czf "$file.part" "$@"
mv "$file.part" "$file"
echo "$file"
