// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "AntigravityView",
    defaultLocalization: "zh-Hans",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .library(name: "AntigravityCore", targets: ["AntigravityCore"]),
        .library(name: "AntigravityServices", targets: ["AntigravityServices"]),
        .executable(name: "AntigravityView", targets: ["AntigravityView"]),
        .executable(name: "antigravity-view-cli", targets: ["AntigravityCLI"])
    ],
    targets: [
        .target(
            name: "AntigravityCore",
            linkerSettings: [
                .linkedLibrary("sqlite3")
            ]
        ),
        .target(
            name: "AntigravityServices",
            dependencies: ["AntigravityCore"],
            resources: [
                .copy("Resources")
            ],
            linkerSettings: [
                .linkedLibrary("sqlite3"),
                .linkedFramework("Security"),
                .linkedFramework("Network"),
                .linkedFramework("AppKit")
            ]
        ),
        .executableTarget(
            name: "AntigravityView",
            dependencies: ["AntigravityCore", "AntigravityServices"],
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
                .linkedFramework("Charts"),
                .linkedFramework("Vision"),
                .linkedFramework("CoreImage"),
                .linkedFramework("UserNotifications"),
                .linkedFramework("ServiceManagement")
            ]
        ),
        .executableTarget(
            name: "AntigravityCLI",
            dependencies: ["AntigravityCore", "AntigravityServices"]
        ),
        .testTarget(
            name: "AntigravityCoreTests",
            dependencies: ["AntigravityCore"]
        ),
        .testTarget(
            name: "AntigravityServicesTests",
            dependencies: ["AntigravityCore", "AntigravityServices"]
        )
    ]
)
