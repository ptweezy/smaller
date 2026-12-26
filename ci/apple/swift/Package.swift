// swift-tools-version:5.9
// Uses the XCFramework like an app does. test.sh puts the archive beside this file, under the name xcframework.zip.
import PackageDescription

let package = Package(
	name: "Test",
	platforms: [.macOS(.v11), .macCatalyst(.v14), .iOS(.v14), .tvOS(.v14), .watchOS(.v7), .visionOS(.v1)],
	products: [
		.library(name: "Library", type: .dynamic, targets: ["Library"]),
		.executable(name: "program", targets: ["program"]),
	],
	targets: [
		.binaryTarget(name: "zmash", path: "xcframework.zip"),
		.target(name: "InC", dependencies: ["zmash"]),
		.target(name: "Library", dependencies: ["zmash", "InC"]),
		.executableTarget(name: "program", dependencies: ["Library"]),
	]
)
