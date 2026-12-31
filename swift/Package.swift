// swift-tools-version: 5.9
// The development package for the JAZMIN Swift binding. It wraps the C interface (rust/jazmin-c) and, from a checkout,
// links the C library this repository builds. The *published* package is a separate matter (design decision 2): it
// carries a binary XCFramework and lives in its own repository (decision 1). This manifest is for building and testing
// the binding here, where the whole monorepo's CI can prove it against the same core and fixtures as every other
// binding.
//
// To build or test from a checkout you must first build the C library and put its header beside the module map:
//   (cd rust && cargo build --release --package jazmin-c)
//   cp rust/jazmin-c/include/jazmin.h swift/Sources/CJazmin/jazmin.h
// then, from swift/:
//   swift test -Xlinker -L"$PWD/../rust/target/release" -Xlinker -rpath -Xlinker "$PWD/../rust/target/release"
// The CI job .github/workflows/swift.yml does exactly this. See swift/README.md.
import PackageDescription

let package = Package(
    name: "Jazmin",
    // Proposed, conservative floors for the owner to confirm (design decision 5); they do not affect the macOS
    // `swift test` this slice runs. Raise or lower them when the deployment targets are settled.
    platforms: [
        .macOS(.v12),
        .iOS(.v15),
    ],
    products: [
        .library(name: "Jazmin", targets: ["Jazmin"]),
    ],
    targets: [
        // The C interface as a Swift module. The module map names the header and asks the linker for -ljazmin_c; the
        // library's directory is supplied with -Xlinker -L at build time (see above). jazmin.h is copied in, not
        // committed, so it never drifts from rust/jazmin-c/include/jazmin.h.
        .systemLibrary(name: "CJazmin", path: "Sources/CJazmin"),
        .target(name: "Jazmin", dependencies: ["CJazmin"]),
        // A test-only C shim over jazmin_test_verify_publisher (the test-roots-only entry for `verify-publisher`). It
        // is not in the public header, so this shim declares it and presents a primitive-only boundary to Swift; the
        // real jazmin.h is copied in beside jztest.c at build time, like Sources/CJazmin/jazmin.h. The conformance job
        // builds the C library with --features test-roots so the symbol is there to link.
        .target(name: "CJazminTestRoots", path: "Sources/CJazminTestRoots"),
        .testTarget(name: "JazminTests", dependencies: ["Jazmin", "CJazminTestRoots"]),
    ]
)
