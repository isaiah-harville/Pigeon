// swift-tools-version: 6.2
import PackageDescription

let package = Package(
  name: "PigeonFFI",
  platforms: [
    .iOS(.v26),
    .macOS(.v26),
  ],
  products: [
    .library(name: "PigeonFFI", targets: ["PigeonFFI"])
  ],
  dependencies: [
    .package(name: "PigeonClientSDK", path: "../../../sdks/swift"),
    .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.38.0"),
  ],
  targets: [
    .target(
      name: "PigeonFFI",
      dependencies: [
        .product(name: "PigeonClientSDK", package: "PigeonClientSDK"),
        .product(name: "SwiftProtobuf", package: "swift-protobuf"),
      ],
      swiftSettings: [
        .swiftLanguageMode(.v6)
      ]
    ),
    .testTarget(
      name: "PigeonFFITests",
      dependencies: ["PigeonFFI"]
    ),
  ]
)
