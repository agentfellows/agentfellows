import Foundation
import Network

struct HTTPRequest {
    let method: String
    let path: String
    let headers: [String: String]  // names lowercased
    let body: Data
}

/// Writes one response on one connection. Every connection serves one request.
final class Responder: @unchecked Sendable {
    private let connection: NWConnection
    init(_ connection: NWConnection) { self.connection = connection }

    private static let reasons = [200: "OK", 400: "Bad Request", 403: "Forbidden", 404: "Not Found", 405: "Method Not Allowed",
                                  413: "Payload Too Large", 429: "Too Many Requests", 500: "Internal Server Error", 503: "Service Unavailable"]

    private func head(_ status: Int, _ headers: [String]) -> Data {
        let lines = ["HTTP/1.1 \(status) \(Responder.reasons[status] ?? "Status")"] + headers + ["Connection: close", "", ""]
        return Data(lines.joined(separator: "\r\n").utf8)
    }

    func json(_ status: Int, _ object: Any) {
        let body = (try? JSONSerialization.data(withJSONObject: object)) ?? Data("{}".utf8)
        var data = head(status, ["Content-Type: application/json", "Content-Length: \(body.count)"])
        data.append(body)
        connection.send(content: data, contentContext: .finalMessage, isComplete: true, completion: .contentProcessed { _ in
            self.connection.cancel()
        })
    }

    func error(_ error: APIError) { json(error.status, error.body) }

    /// Starts a server-sent-events reply, sent in chunks so no length is needed.
    func startEventStream() {
        let data = head(200, ["Content-Type: text/event-stream", "Cache-Control: no-cache", "Transfer-Encoding: chunked"])
        connection.send(content: data, completion: .contentProcessed { _ in })
    }

    /// One event; a name, as the Messages API's events have, goes first.
    func event(_ payload: String, name: String? = nil) {
        let line = name.map { "event: \($0)\n" } ?? ""
        let body = Data("\(line)data: \(payload)\n\n".utf8)
        var chunk = Data(String(body.count, radix: 16).utf8)
        chunk.append(Data("\r\n".utf8)); chunk.append(body); chunk.append(Data("\r\n".utf8))
        connection.send(content: chunk, completion: .contentProcessed { _ in })
    }

    func endEventStream() {
        connection.send(content: Data("0\r\n\r\n".utf8), contentContext: .finalMessage, isComplete: true,
                        completion: .contentProcessed { _ in self.connection.cancel() })
    }
}

/// A small HTTP/1.1 server on the loopback interface only.
final class HTTPServer: @unchecked Sendable {
    private let port: NWEndpoint.Port
    private let handler: @Sendable (HTTPRequest, Responder) async -> Void
    private let queue = DispatchQueue(label: "fella-apple-model.http")
    private let maxBody = 4 * 1024 * 1024

    init(port: UInt16, handler: @escaping @Sendable (HTTPRequest, Responder) async -> Void) {
        self.port = NWEndpoint.Port(rawValue: port)!
        self.handler = handler
    }

    func start() throws {
        let parameters = NWParameters.tcp
        // Binding to 127.0.0.1 keeps other machines out; accept() re-checks the peer.
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: port)
        let listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [self] connection in accept(connection) }
        listener.stateUpdateHandler = { state in
            if case .failed(let error) = state {
                FileHandle.standardError.write(Data("listener failed: \(error)\n".utf8))
                exit(1)
            }
        }
        listener.start(queue: queue)
    }

    private func isLoopback(_ endpoint: NWEndpoint) -> Bool {
        guard case .hostPort(let host, _) = endpoint else { return false }
        switch host {
        case .ipv4(let address): return address.isLoopback
        case .ipv6(let address): return address.isLoopback
        default: return false
        }
    }

    private func accept(_ connection: NWConnection) {
        let responder = Responder(connection)
        guard isLoopback(connection.endpoint) else {
            connection.start(queue: queue)
            responder.error(APIError(status: 403, type: "forbidden", message: "only loopback clients are served"))
            return
        }
        connection.start(queue: queue)
        read(connection, buffer: Data(), responder: responder)
    }

    /// Reads until the headers and the whole body (by Content-Length) are in.
    private func read(_ connection: NWConnection, buffer: Data, responder: Responder) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 64 * 1024) { [self] data, _, isComplete, error in
            var buffer = buffer
            if let data { buffer.append(data) }
            if error != nil { connection.cancel(); return }

            switch parse(buffer) {
            case .request(let request):
                // The Host check stops a web page from reaching us through DNS rebinding.
                let host = (request.headers["host"] ?? "").lowercased()
                let name = host.hasPrefix("[") ? String(host.prefix { $0 != "]" }) + "]" : String(host.prefix { $0 != ":" })
                guard ["", "localhost", "127.0.0.1", "[::1]"].contains(name) else {
                    responder.error(APIError(status: 403, type: "forbidden", message: "unexpected Host header"))
                    return
                }
                let handler = handler
                Task { await handler(request, responder) }
            case .tooLarge:
                responder.error(APIError(status: 413, type: "invalid_request_error", message: "the request is too large"))
            case .bad:
                responder.error(APIError.badRequest("could not read the HTTP request"))
            case .needMore:
                if isComplete { connection.cancel() } else { read(connection, buffer: buffer, responder: responder) }
            }
        }
    }

    private enum Parsed { case request(HTTPRequest), needMore, tooLarge, bad }

    private func parse(_ buffer: Data) -> Parsed {
        guard let split = buffer.range(of: Data("\r\n\r\n".utf8)) else {
            return buffer.count > 64 * 1024 ? .tooLarge : .needMore
        }
        let head = String(decoding: buffer[..<split.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
        let start = head[0].split(separator: " ")
        guard start.count >= 2 else { return .bad }
        var headers: [String: String] = [:]
        for line in head.dropFirst() {
            guard let colon = line.firstIndex(of: ":") else { continue }
            headers[line[..<colon].lowercased()] = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
        }
        let length = Int(headers["content-length"] ?? "0") ?? 0
        if length > maxBody { return .tooLarge }
        let body = buffer[split.upperBound...]
        if body.count < length { return .needMore }
        let path = String(start[1].split(separator: "?", maxSplits: 1)[0])
        return .request(HTTPRequest(method: String(start[0]), path: path, headers: headers, body: Data(body.prefix(length))))
    }
}
