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
    .library(name: "PigeonClientSDK", targets: ["PigeonClientSDK"])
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
    .testTarget(
      name: "PigeonClientSDKTests",
      dependencies: ["PigeonClientSDK"]
    ),
  ]
)
