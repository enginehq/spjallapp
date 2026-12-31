# What scripts/app-linux.sh needs, on a system old enough that the app runs on others too: a program
# wants at least the C library that it was built with. On an ARM machine it builds for x86_64 as well.
#
#   podman build -t spjallapp-linux --build-arg RUST=1.100.1 -f scripts/linux.Containerfile scripts
FROM docker.io/library/debian:12
ARG RUST=stable
ENV DEBIAN_FRONTEND=noninteractive PATH=/root/.cargo/bin:/usr/lib/llvm-21/bin:/usr/bin:/bin
RUN dpkg --add-architecture amd64 && apt-get update -qq \
  && apt-get install -y -qq ca-certificates curl git pkg-config make cmake nasm python3 >/dev/null \
  && curl -fsSL https://apt.llvm.org/llvm-snapshot.gpg.key -o /etc/apt/keyrings/llvm.asc \
  && echo "deb [signed-by=/etc/apt/keyrings/llvm.asc] http://apt.llvm.org/bookworm/ llvm-toolchain-bookworm-21 main" \
    > /etc/apt/sources.list.d/llvm.list \
  && apt-get update -qq \
  && apt-get install -y -qq clang-21 lld-21 llvm-21 libclang-21-dev \
    libstdc++-12-dev libglib2.0-dev libva-dev >/dev/null \
  && apt-get install -y -qq libc6-dev:amd64 libstdc++-12-dev:amd64 libgcc-12-dev:amd64 \
    libglib2.0-dev:amd64 libva-dev:amd64 >/dev/null \
  && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST" \
    -t x86_64-unknown-linux-gnu >/dev/null 2>&1 && rustc -V
ENV CC=clang CXX=clang++
WORKDIR /src
