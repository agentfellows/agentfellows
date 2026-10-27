import Foundation

// fella-apple-model: serves Apple's on-device model as an OpenAI-compatible API.

func usageAndExit() -> Never {
    FileHandle.standardError.write(Data("""
        usage: fella-apple-model check
               fella-apple-model serve [--addr 127.0.0.1:11435]

        """.utf8))
    exit(2)
}

/// Accepts `127.0.0.1:PORT`, `localhost:PORT` or a bare port. Anything that is
/// not loopback is refused, because the model should not be reachable from outside.
func parseAddress(_ text: String) -> UInt16? {
    let parts = text.split(separator: ":", omittingEmptySubsequences: false)
    guard let last = parts.last, let port = UInt16(last) else { return nil }
    if parts.count > 1 && !["127.0.0.1", "localhost"].contains(String(parts.dropLast().joined(separator: ":"))) { return nil }
    return port
}

let arguments = Array(CommandLine.arguments.dropFirst())
switch arguments.first {
case "check":
    runCheck()
case "serve":
    var address = "127.0.0.1:11435"
    if let flag = arguments.firstIndex(of: "--addr") {
        guard flag + 1 < arguments.count else { usageAndExit() }
        address = arguments[flag + 1]
    }
    guard let port = parseAddress(address) else {
        FileHandle.standardError.write(Data("--addr must be a loopback address such as 127.0.0.1:11435\n".utf8))
        exit(2)
    }
    do {
        try HTTPServer(port: port, handler: { await route($0, $1) }).start()
    } catch {
        FileHandle.standardError.write(Data("cannot listen: \(error)\n".utf8))
        exit(1)
    }
    print("fella-apple-model listening on 127.0.0.1:\(port)")
    fflush(stdout)
    dispatchMain()  // keeps the process alive for the listener's callbacks
default:
    usageAndExit()
}
