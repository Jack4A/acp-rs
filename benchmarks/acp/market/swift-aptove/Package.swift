// swift-tools-version: 6.0
import PackageDescription
let package=Package(name:"Bench-aptove",platforms:[.macOS(.v13)],dependencies:[.package(path:"../../../../test-results/sdk-performance/market/sources/swift-aptove")],targets:[.executableTarget(name:"Bench",dependencies:[.product(name:"ACP",package:"swift-aptove"),.product(name:"ACPModel",package:"swift-aptove")])])
