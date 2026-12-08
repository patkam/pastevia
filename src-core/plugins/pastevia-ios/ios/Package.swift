// swift-tools-version:5.3

import PackageDescription

let package = Package(
    name: "tauri-plugin-pastevia-ios",
    platforms: [.iOS(.v13)],
    products: [
        .library(name: "tauri-plugin-pastevia-ios", type: .static, targets: ["tauri-plugin-pastevia-ios"])
    ],
    dependencies: [
        .package(name: "Tauri", path: "../.tauri/tauri-api")
    ],
    targets: [
        .target(name: "tauri-plugin-pastevia-ios", dependencies: [.byName(name: "Tauri")], path: "Sources")
    ]
)
