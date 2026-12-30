# The native C libraries

This folder carries the JAZMIN C library (`rust/jazmin-c`) for each system that the module supports, one file per
system, at `natives/<system>/<file>`:

| System       | File                 |
| ------------ | -------------------- |
| linux-x64    | `libjazmin_c.so`     |
| linux-arm64  | `libjazmin_c.so`     |
| macos-x64    | `libjazmin_c.dylib`  |
| macos-arm64  | `libjazmin_c.dylib`  |
| windows-x64  | `jazmin_c.dll`       |

The module embeds this folder with `//go:embed` (`library.go`). On first use it copies the file for the running
system out to a folder of the user's own and loads it from there, so a user needs no C compiler and sets nothing —
exactly as the Java jar does (`docs/design/go.md`, option A).

**The library files themselves are not kept in the repository.** They are binaries, one per system, and they are built
fresh: CI builds them from `rust/jazmin-c` for each system and fills this folder before it builds and tests the module
(`.github/workflows/go-package.yml`), and the owner's release does the same. Only this `README.md` is committed, so the
`//go:embed` directive still compiles in a plain checkout; with no library embedded, the module then loads the one
named by the `JAZMIN_LIBRARY` environment variable instead.

To fill this folder yourself for a local build, build the C library from `rust/jazmin-c` and copy it to
`natives/<system>/<file>` for your system, with the name from the table above.
