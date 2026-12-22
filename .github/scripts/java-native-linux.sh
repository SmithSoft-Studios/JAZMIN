#!/bin/sh
# Builds the C library (rust/jazmin-c) that goes inside the Java library's jar, for Linux, inside one of the Python
# project's build images, which hold an old enough C library (glibc 2.28). Run from the repository root, with the
# name of the system as the argument:
#
#   docker run --rm -v "$PWD:/io" -w /io quay.io/pypa/manylinux_2_28_x86_64 sh .github/scripts/java-native-linux.sh linux-x64
#   docker run --rm -v "$PWD:/io" -w /io quay.io/pypa/manylinux_2_28_aarch64 sh .github/scripts/java-native-linux.sh linux-arm64
#
# The library lands in java/natives/<system>/libjazmin_c.so. It is the library as it is given out: without the
# function for the test certificates, and without its table of names for debuggers.
set -eu

system="$1"

if ! command -v cargo > /dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
  . "$HOME/.cargo/env"
  # The toolchain of rust/rust-toolchain.toml, in a step of its own: see python-wheel-linux.sh.
  (cd rust && rustup toolchain install)
  export RUSTUP_AUTO_INSTALL=0
fi

export CARGO_TARGET_DIR=/tmp/jazmin-target
export CARGO_PROFILE_RELEASE_STRIP=symbols
(cd rust && cargo build --release --locked --package jazmin-c)
library="$CARGO_TARGET_DIR/release/libjazmin_c.so"

# It must run where glibc is 2.28: no function of a later one.
newest=$(objdump -T "$library" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
echo "The newest glibc it asks for: $newest"
if [ "$(printf '%s\nGLIBC_2.28\n' "$newest" | sort -V | tail -1)" != "GLIBC_2.28" ]; then
  echo "The library needs $newest, which is later than glibc 2.28" >&2
  exit 1
fi
if grep -a -q jazmin_test_verify_publisher "$library"; then
  echo "The library has the function for the test certificates" >&2
  exit 1
fi
test "$(nm -D "$library" | grep -c ' T jazmin_')" -ge 30

mkdir -p "java/natives/$system"
cp "$library" "java/natives/$system/libjazmin_c.so"
ls -l "java/natives/$system"
