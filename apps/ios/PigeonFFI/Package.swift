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
    .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.38.0")
  ],
  targets: [
    .binaryTarget(name: "PigeonFFIBindings", path: "PigeonFFIBindings.xcframework"),
    .target(
      name: "PigeonFFI",
      dependencies: [
        "PigeonFFIBindings",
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
