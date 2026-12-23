// swift-tools-version: 6.2
// SPDX-License-Identifier: MPL-2.0
import PackageDescription

let package = Package(
  name: "PigeonClientSDK",
  platforms: [
    .iOS(.v26),
    .macOS(.v26),
  ],
  products: [
    .library(name: "PigeonClientSDK", targets: ["PigeonClientSDK"]),
    .library(name: "PigeonCloudHistory", targets: ["PigeonCloudHistory"]),
  ],
  targets: [
    .binaryTarget(
      name: "PigeonClientSDKBindings", path: "PigeonClientSDKBindings.xcframework"),
    .target(
      name: "PigeonClientSDK",
      dependencies: ["PigeonClientSDKBindings"],
      swiftSettings: [
        .swiftLanguageMode(.v6)
      ],
      linkerSettings: [
        .linkedLibrary("sqlite3")
      ]
    ),
    .target(
      name: "PigeonCloudHistory",
      dependencies: ["PigeonClientSDK"],
      swiftSettings: [
        .swiftLanguageMode(.v6)
      ]
    ),
    .testTarget(
      name: "PigeonClientSDKTests",
      dependencies: ["PigeonClientSDK"]
    ),
    .testTarget(
      name: "PigeonCloudHistoryTests",
      dependencies: ["PigeonCloudHistory", "PigeonClientSDK"]
    ),
  ]
)
