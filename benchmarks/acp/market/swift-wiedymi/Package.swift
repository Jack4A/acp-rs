// swift-tools-version: 6.0
import PackageDescription
let package=Package(name:"Bench-wiedymi",platforms:[.macOS(.v13)],dependencies:[.package(path:"../../../../test-results/sdk-performance/market/sources/swift-wiedymi")],targets:[.executableTarget(name:"Bench",dependencies:[.product(name:"ACP",package:"swift-wiedymi"),.product(name:"ACPModel",package:"swift-wiedymi")])])
