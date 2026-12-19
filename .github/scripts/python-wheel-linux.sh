#!/bin/sh
# Builds the Linux wheel of the Python package and tests it, inside one of the Python project's build images
# (quay.io/pypa/manylinux_2_28_* or musllinux_1_2_*), which hold an old enough C library and every Python.
# Run from the repository root, with the kind of wheel as the argument:
#
#   docker run --rm -v "$PWD:/io" -w /io quay.io/pypa/manylinux_2_28_x86_64 sh .github/scripts/python-wheel-linux.sh manylinux_2_28
#   docker run --rm -v "$PWD:/io" -w /io quay.io/pypa/musllinux_1_2_x86_64 sh .github/scripts/python-wheel-linux.sh musllinux_1_2
#
# The wheel lands in python/dist. It is then installed into the oldest and the newest Python of the image, and the
# tests and the conformance suite run against the installed package.
set -eu

kind="$1"
oldest=/opt/python/cp39-cp39/bin/python
newest=/opt/python/cp314-cp314/bin/python
maturin_version=1.16.0

if ! command -v cargo > /dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
  . "$HOME/.cargo/env"
  # The toolchain of python/rust-toolchain.toml, in a step of its own and only here. Left to the first cargo call,
  # two installs could run at the same time, which rustup does not support: "detected conflict: 'bin/cargo-clippy'".
  (cd python && rustup toolchain install)
  export RUSTUP_AUTO_INSTALL=0
fi

cd python
"$oldest" -m pip install --disable-pip-version-check --root-user-action=ignore "maturin==$maturin_version"
"$oldest" -m maturin build --release --locked --compatibility "$kind" --interpreter "$oldest" --out dist

for python in "$oldest" "$newest"; do
  venv=$(mktemp -d)
  "$python" -m venv "$venv"
  "$venv/bin/python" -m pip install --disable-pip-version-check --no-index --find-links dist jazmin
  (cd tests && "$venv/bin/python" -m unittest discover)
  (cd examples && "$venv/bin/python" quickstart.py > /dev/null)
  echo "Passed on $("$venv/bin/python" --version) with the $kind wheel"
done
