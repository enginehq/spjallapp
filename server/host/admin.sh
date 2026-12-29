#!/bin/sh
# Runs commands for the chat server, such as:   ./admin.sh "users list-users"
# Chats are away for some seconds: only one program at a time can open the database.
set -eu
cd "$(dirname "$0")"
[ $# -gt 0 ] || set -- help
for command; do
    set -- "$@" --execute "$command"
    shift
done
. ./maintain.sh
trap resume EXIT
pause chat
docker compose run --rm chat --maintenance -O 'logging.filter="error,tuwunel_service::admin=info"' "$@" --execute "server shutdown"
