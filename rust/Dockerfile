# A reproducible toolchain image for the JAZMIN Rust core and C interface, for a machine without a local toolchain
# (a cloud session, CI, or a new checkout). It holds only the tools; the source is mounted at run time.
#
# aws-lc-rs is pinned with its prebuilt-nasm feature, so the build needs CMake and a C compiler but not NASM.
# The pinned toolchain (rust/rust-toolchain.toml, 1.100.1) matches this base image, so nothing is downloaded.
#
#   docker build -t jazmin-rust rust/
#
# Run with the source mounted read-only and the build directory kept inside the container (not on the mounted
# volume), so a bind mount does not slow the build down:
#
#   docker run --rm -v "$PWD":/work:ro -e CARGO_TARGET_DIR=/tmp/target jazmin-rust \
#     bash -lc 'cd /work/rust && cargo test --locked'

FROM rust:1.100.1-bookworm

RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake clang \
 && rm -rf /var/lib/apt/lists/*

RUN rustup component add rustfmt clippy

WORKDIR /work
