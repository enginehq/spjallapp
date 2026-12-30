#!/bin/sh
# Builds what server/host needs besides the chat server: the program for Linux on both kinds of
# processors, and the page for calls by link. Any computer with Rust, Node and Zig can make them. Zig
# is only there as a C compiler that knows Linux: rustls encrypts with aws-lc, which is written in C.
#   rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
#   brew install zig        (or https://ziglang.org/download)
# Where zig wants to be told a version: ZIG="zig 0.15.2" scripts/program-for-host.sh
set -eu
cd "$(dirname "$0")/.."
out=$PWD/server/host/program
zig=${ZIG:-zig}
$zig version >/dev/null || { echo "Zig is missing" >&2; exit 1; }
(cd web && npm ci && npm test && npm run build)
rm -rf "$out/page"
cp -R web/dist "$out/page"
tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
printf '#!/bin/sh\nexec %s ar "$@"\n' "$zig" >"$tools/ar"
for kind in x86_64:amd64 aarch64:arm64; do
  cpu=${kind%:*}
  target=$cpu-unknown-linux-musl
  # It is also told the target as Rust calls it, which Zig does not know. And without the last one it
  # looks for mistakes with something that is not there.
  cat >"$tools/cc-$cpu" <<EOF
#!/bin/sh
for one; do
  shift
  case \$one in --target=*) ;; *) set -- "\$@" "\$one" ;; esac
done
exec $zig cc -target $cpu-linux-musl -fno-sanitize=undefined "\$@"
EOF
  chmod +x "$tools"/*
  # Rust's own linker: a Mac has none for Linux.
  env "CC_${cpu}_unknown_linux_musl=$tools/cc-$cpu" "AR_${cpu}_unknown_linux_musl=$tools/ar" \
    RUSTFLAGS="-C linker=rust-lld -C link-self-contained=yes -C target-feature=+crt-static -C strip=debuginfo" \
    cargo build --release --locked -p spjallapp-host --target "$target"
  cp "${CARGO_TARGET_DIR:-target}/$target/release/spjallapp-host" "$out/spjallapp-host-${kind#*:}"
done
# Whoever runs the program in the container must be able to read them.
chmod -R a+rX "$out"
ls -l "$out"
