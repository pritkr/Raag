// swift-tools-version: 5.9
// SPDX-License-Identifier: GPL-3.0-or-later
import PackageDescription

let package = Package(
    name: "RaagIosHost",
    platforms: [
        .iOS(.v16),
    ],
    products: [
        .library(
            name: "RaagIosHost",
            targets: ["RaagIosHost"]
        ),
    ],
    targets: [
        .target(
            name: "RaagFFI",
            path: "Sources/RaagFFI",
            publicHeadersPath: "include"
        ),
        .target(
            name: "RaagIosHost",
            dependencies: ["RaagFFI"],
            path: "Sources/RaagIosHost",
            linkerSettings: [
                .linkedFramework("AVFoundation"),
                .linkedFramework("MediaPlayer"),
                .linkedFramework("Security"),
                .linkedFramework("DeviceCheck"),
                .linkedFramework("CarPlay"),
                .linkedFramework("UIKit"),
            ]
        ),
    ]
)
