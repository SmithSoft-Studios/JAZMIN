#!/bin/sh
# Builds the JAZMIN C library (rust/jazmin-c), shared and static, for one system and packs the archive a C or C++
# program uses: the header, the libraries, the CMake package and the pkg-config file. The library is the one given out
# — without the function for the test certificates. Run from the repository root with the system and an output folder:
#
#   sh .github/scripts/c-archive.sh linux-x64 cpp/dist
#   docker run --rm -v "$PWD:/io" -w /io quay.io/pypa/manylinux_2_28_x86_64 sh .github/scripts/c-archive.sh linux-x64 cpp/dist
#
# Systems: linux-x64, linux-arm64, macos-x64, macos-arm64, windows-x64. The native system libraries a static link needs
# are taken from `rustc --print native-static-libs`, never guessed, and written into the CMake package and jazmin.pc.
set -eu

system="$1"
outdir="$2"

if ! command -v cargo > /dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
  . "$HOME/.cargo/env"
  (cd rust && rustup toolchain install)
  export RUSTUP_AUTO_INSTALL=0
fi

export CARGO_PROFILE_RELEASE_STRIP=symbols
# Build, and capture the native system libraries a static link needs from the build's own report.
build_log=$(cd rust && RUSTFLAGS="--print native-static-libs" cargo build --release --locked --package jazmin-c 2>&1) || {
  printf '%s\n' "$build_log" >&2
  exit 1
}
printf '%s\n' "$build_log"
native=$(printf '%s\n' "$build_log" | sed -n 's/^note: native-static-libs: //p' | tail -1)
if [ -z "$native" ]; then
  echo "could not read native-static-libs from the build" >&2
  exit 1
fi
echo "native-static-libs: $native"

reldir=rust/target/release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' rust/jazmin-c/Cargo.toml | head -1)

case "$system" in
  windows-*) shared=jazmin_c.dll;         implib=jazmin_c.dll.lib; static=jazmin_c.lib;    shareddir=bin ;;
  macos-*)   shared=libjazmin_c.dylib;    implib=;                 static=libjazmin_c.a;   shareddir=lib ;;
  linux-*)   shared=libjazmin_c.so;       implib=;                 static=libjazmin_c.a;   shareddir=lib ;;
  *) echo "unknown system: $system" >&2; exit 1 ;;
esac

# Linux: it must run where glibc is 2.28, as the Java and Go libraries ask.
case "$system" in linux-*)
  newest=$(objdump -T "$reldir/$shared" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
  echo "newest glibc it asks for: $newest"
  if [ "$(printf '%s\nGLIBC_2.28\n' "$newest" | sort -V | tail -1)" != "GLIBC_2.28" ]; then
    echo "the library needs $newest, later than glibc 2.28" >&2
    exit 1
  fi
esac

# The given-out library has no function for the test certificates.
if grep -a -q jazmin_test_verify_publisher "$reldir/$shared"; then
  echo "the library has the function for the test certificates" >&2
  exit 1
fi

name="jazmin-$version-$system"
stage="$outdir/$name"
rm -rf "$stage"
mkdir -p "$stage/include" "$stage/lib/cmake/jazmin" "$stage/lib/pkgconfig" "$stage/$shareddir"

cp rust/jazmin-c/include/jazmin.h "$stage/include/"
cp cpp/include/jazmin.hpp cpp/include/jazmin_arrow.hpp "$stage/include/"
cp "$reldir/$shared" "$stage/$shareddir/"
cp "$reldir/$static" "$stage/lib/"
[ -n "$implib" ] && cp "$reldir/$implib" "$stage/lib/"

# macOS: the shared library is loaded by its own name under an rpath, so a program that links it finds it beside the
# header in the archive (CMake adds the library's folder to the program's rpath). Without this its install name can be
# the absolute path of the CI build folder, which no other machine has.
case "$system" in macos-*)
  install_name_tool -id "@rpath/$shared" "$stage/$shareddir/$shared"
esac

# Generate the CMake package and pkg-config from the templates, with this system's file names and libraries.
sed -e "s|@JAZMIN_VERSION@|$version|g" \
    -e "s|@JAZMIN_SHARED@|$shared|g" \
    -e "s|@JAZMIN_IMPLIB@|$implib|g" \
    -e "s|@JAZMIN_STATIC@|$static|g" \
    -e "s|@JAZMIN_SHARED_DIR@|$shareddir|g" \
    -e "s|@JAZMIN_NATIVE_STATIC_LIBS@|$native|g" \
    cpp/cmake/jazminConfig.cmake.in > "$stage/lib/cmake/jazmin/jazminConfig.cmake"
sed -e "s|@JAZMIN_VERSION@|$version|g" \
    cpp/cmake/jazminConfigVersion.cmake.in > "$stage/lib/cmake/jazmin/jazminConfigVersion.cmake"
sed -e "s|@JAZMIN_VERSION@|$version|g" \
    -e "s|@JAZMIN_LIBS_PRIVATE@|$native|g" \
    cpp/pkgconfig/jazmin.pc.in > "$stage/lib/pkgconfig/jazmin.pc"

( cd "$outdir" && tar -czf "$name.tar.gz" "$name" )
echo "packed $outdir/$name.tar.gz"
find "$stage" -type f | sort
