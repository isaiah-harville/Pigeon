// swift-tools-version: 6.2
// SPDX-License-Identifier: MPL-2.0
import PackageDescription

let sdk = Context.packageDirectory.hasSuffix("/sdks/swift") ? "" : "sdks/swift/"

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
      name: "PigeonClientSDKBindings",
      url: "https://github.com/isaiah-harville/Pigeon/releases/download/v3.0.0/PigeonClientSDKBindings.xcframework.zip",
      checksum: "0440d57767f7433014ff5a17dcc4875129a8593c0f260d79d2f621eb52317c21"
    ),
    .target(
      name: "PigeonClientSDK",
      dependencies: ["PigeonClientSDKBindings"],
      path: sdk + "Sources/PigeonClientSDK",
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
      path: sdk + "Sources/PigeonCloudHistory",
      swiftSettings: [
        .swiftLanguageMode(.v6)
      ]
    ),
    .testTarget(
      name: "PigeonClientSDKTests",
      dependencies: ["PigeonClientSDK"],
      path: sdk + "Tests/PigeonClientSDKTests"
    ),
    .testTarget(
      name: "PigeonCloudHistoryTests",
      dependencies: ["PigeonCloudHistory", "PigeonClientSDK"],
      path: sdk + "Tests/PigeonCloudHistoryTests"
    ),
  ]
)
