#!/bin/sh
# Gets this folder ready:   ./setup.sh [domain [public address]]
# Keeps your values in .env and writes settings/ from templates/. Run it again as often as you like:
# it only adds what is missing in .env, and never changes a secret or the domain.
set -eu
umask 077
cd "$(dirname "$0")"

stop() { echo "setup.sh: $*" >&2; exit 1; }
value() { [ ! -e .env ] || sed -n "s/^$1=//p" .env | tail -n 1; }
random() { LC_ALL=C tr -dc "$1" </dev/urandom | head -c "$2"; }
# The first public address the domain points to, or nothing.
lookup() {
    command -v getent >/dev/null || return 0
    getent ahostsv4 "$1" | awk '{ print $1 }' | while read -r found; do
        if is_public "$found"; then echo "$found"; break; fi
    done
}
is_address() {
    echo "$1" | awk -F. 'NF != 4 { exit 1 } { for (i = 1; i <= 4; i++) if ($i !~ /^[0-9]+$/ || $i > 255) exit 1 }'
}
is_public() {
    is_address "$1" || return 1
    case $1 in
        0.* | 10.* | 127.* | 169.254.* | 192.168.*) return 1 ;;
        172.1[6-9].* | 172.2[0-9].* | 172.3[01].*) return 1 ;;
        100.6[4-9].* | 100.[7-9][0-9].* | 100.1[01][0-9].* | 100.12[0-7].*) return 1 ;;
    esac
}

[ $# -le 2 ] || stop "too much. Use: ./setup.sh [domain [public address]]"
case $(uname -m) in
    x86_64 | amd64) kind=amd64 ;;
    aarch64 | arm64) kind=arm64 ;;
    *) stop "there is no program for this kind of processor, $(uname -m). It must be x86_64 or arm64" ;;
esac
for name in "spjallapp-host-$kind" page/index.html page/page.js page/worker.js page/style.css; do
    [ -s "program/$name" ] ||
        stop "program/$name is missing. Run scripts/program-for-host.sh where the source is, then copy this folder again"
done
[ ! -e .env ] || [ -r .env ] || stop "cannot read .env. Run it as you did the first time (sudo?)"
[ -e .env ] || [ -z "$(ls data/chat 2>/dev/null)" ] ||
    stop "there are chats in data/ but no .env. Put back the .env that belongs to them"

domain=$(value DOMAIN)
[ -n "$domain" ] || [ -z "$(ls data/chat 2>/dev/null)" ] ||
    stop "there are chats in data/ but no domain in .env. Put back the .env that belongs to them"
if [ -n "$domain" ]; then
    [ $# -eq 0 ] || [ "$1" = "$domain" ] ||
        stop "this server is $domain. That cannot change: it is part of everybody's name"
else
    domain=${1-}
    if [ -z "$domain" ]; then
        [ -t 0 ] || stop "which domain? Use: ./setup.sh chat.example.com"
        printf 'Domain of this server, such as chat.example.com: '
        read -r domain
    fi
fi
echo "$domain" | LC_ALL=C grep -Eqx '([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]*[a-z0-9]' &&
    [ ${#domain} -le 230 ] ||
    stop "\"$domain\" is not a domain. Only the name, in small letters, such as chat.example.com"

address=${2-$(value ADDRESS)}
found=$(lookup "$domain")
[ -n "$address" ] || address=$found
if [ -z "$address" ]; then
    [ -t 0 ] || stop "$domain points nowhere yet. Set its DNS record, or use: ./setup.sh $domain 203.0.113.7"
    printf '%s points nowhere yet. Public IPv4 address of this server: ' "$domain"
    read -r address
fi
is_address "$address" || stop "\"$address\" is not an IPv4 address"
case $address in 0.* | 127.*) stop "nobody else can reach $address" ;; esac

# Whom the programs run as. They must be able to read settings/ and write in data/. Without sudo
# nothing can be given to anybody else, so it is whoever runs this, also when .env came from another
# server where that was somebody else.
if [ "$(id -u)" = 0 ]; then
    run_as=$(value RUN_AS)
    [ -n "$run_as" ] || run_as=10001:10001
else
    run_as=$(id -u):$(id -g)
    other=$(find data settings ! -user "$(id -u)" 2>/dev/null | head -n 1)
    [ -z "$other" ] || stop "$other belongs to somebody else. Run this as you did the first time (sudo?)"
fi

# The new .env is looked at first, and takes the old one's place in one step, so that a full disk cannot lose a secret.
trap 'rm -f .env.new' EXIT
if [ -e .env ]; then
    cp -p .env .env.new
    sed -e "s/^ADDRESS=.*/ADDRESS=$address/" -e "s/^RUN_AS=.*/RUN_AS=$run_as/" .env >.env.new
else
    echo "# The secrets of this server. Keep a copy somewhere safe, and show it to nobody." >.env.new
fi
keep() { grep -q "^$1=." .env.new || echo "$1=$2" >>.env.new; }
keep DOMAIN "$domain"
keep ADDRESS "$address"
keep RUN_AS "$run_as"
keep PORT 443
# No letters that look alike: people read it to each other.
keep INVITE_CODE "$(random a-km-np-z2-9 20)"
keep CALL_KEY "API$(random A-Za-z0-9 12)"
keep CALL_SECRET "$(random A-Za-z0-9 48)"
for name in INVITE_CODE CALL_KEY CALL_SECRET; do
    sed -n "s/^$name=//p" .env.new | tail -n 1 | LC_ALL=C grep -Eqx '[A-Za-z0-9_-]{8,64}' ||
        stop "$name in .env may only have letters, digits, - and _, and 8 to 64 of them"
done
port=$(sed -n 's/^PORT=//p' .env.new | tail -n 1)
echo "$port" | LC_ALL=C grep -Eqx '[1-9][0-9]{0,4}' && [ "$port" -le 65535 ] || stop "PORT in .env is no port"
# Let's Encrypt looks at port 443 and no other.
if [ "$port" = 443 ]; then web=$domain elsewhere=false; else web=$domain:$port elsewhere=true; fi
chmod 600 .env.new
mv .env.new .env

# For waking iPhones, see README.md.
apple=$(value APPLE_KEY_ID) team=$(value APPLE_TEAM) app=$(value APPLE_APP)
if [ -n "$apple" ]; then
    for name in "$apple" "$team"; do
        echo "$name" | LC_ALL=C grep -Eqx '[A-Z0-9]{10}' ||
            stop "APPLE_KEY_ID and APPLE_TEAM in .env have to be ten letters and digits each"
    done
    [ -n "$app" ] || app=app.spjall
    echo "$app" | LC_ALL=C grep -Eqx '[A-Za-z0-9.-]+' || stop "APPLE_APP in .env is no app"
    [ -s data/web/apple.p8 ] || stop "data/web/apple.p8 is missing. It belongs to APPLE_KEY_ID in .env"
fi

mkdir -p settings data/chat data/web
for name in tuwunel.toml spjallapp.toml; do
    # Not as arguments: everybody on the machine can see those.
    sed -f /dev/stdin "templates/$name" >"settings/$name.new" <<EOF
s|@DOMAIN@|$domain|g
s|@DOMAIN_PATTERN@|$(echo "$domain" | sed 's/\./[.]/g')|g
s|@ADDRESS@|$address|g
s|@PORT@|$port|g
s|@WEB@|$web|g
s|@ELSEWHERE@|$elsewhere|g
s|@INVITE_CODE@|$(value INVITE_CODE)|g
s|@CALL_KEY@|$(value CALL_KEY)|g
s|@CALL_SECRET@|$(value CALL_SECRET)|g
EOF
    if [ "$name" = spjallapp.toml ] && [ -n "$apple" ]; then
        cat >>"settings/$name.new" <<EOF

[apple]
key = "/var/lib/spjallapp/apple.p8"
key_id = "$apple"
team = "$team"
app = "$app"
EOF
    fi
    mv "settings/$name.new" "settings/$name"
done
if [ "$(id -u)" = 0 ]; then
    chown -R "$run_as" settings data
else
    for name in data/chat data/web; do
        [ -w "$name" ] || stop "nobody may write in $name"
    done
fi

echo "Ready: $web at $address"
[ $elsewhere = false ] || [ -s data/web/certificate.pem ] ||
    echo "It needs data/web/certificate.pem, see \"Another port\" in README.md"
[ -z "$found" ] || [ "$found" = "$address" ] ||
    echo "But the domain points to $found. If that is right: ./setup.sh $domain $found"
echo "Invite code: $(value INVITE_CODE)"
echo "Start it, or start it again with new settings: docker compose up -d --force-recreate"
