FROM ubuntu:26.04
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git xz-utils patch python3 file gcc g++ make perl gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix cmake meson ninja-build nasm pkg-config clang libclang-dev jq && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.99.1 --target x86_64-pc-windows-gnu && chmod -R a+rwX /opt/cargo /opt/rustup
