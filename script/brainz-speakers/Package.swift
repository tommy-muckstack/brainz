// swift-tools-version: 5.9
// Brainz's speaker separation: a small helper beside brainz-capture, so the
// capture helper stays a plain swiftc build. Uses FluidAudio's on-device
// diarization, the same version My Man ships.
import PackageDescription

let package = Package(
    name: "brainz-speakers",
    platforms: [.macOS("14.2")],
    dependencies: [
        .package(url: "https://github.com/FluidInference/FluidAudio.git", exact: "0.15.1"),
    ],
    targets: [
        .executableTarget(
            name: "brainz-speakers",
            dependencies: [.product(name: "FluidAudio", package: "FluidAudio")],
            path: "Sources/brainz-speakers"
        ),
    ]
)
