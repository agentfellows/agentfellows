import Foundation

// Anthropic's Messages API, beside the chat completions one: agent harnesses
// that speak it (through a gateway that passes `/v1/messages` on) reach the
// model with no translating proxy. A request is read into the same
// ChatRequest, so both APIs share one way of prompting the model.

extension ChatRequest {
    /// Reads a Messages request. `system` is a string or a list of text
    /// blocks; a message's content is a string or a list of `text`,
    /// `tool_use` and `tool_result` blocks. Unknown fields and blocks are
    /// ignored.
    init(messagesBody body: Data) throws {
        guard let root = (try? JSONSerialization.jsonObject(with: body)) as? JSON else {
            throw APIError.badRequest("the body is not a JSON object")
        }
        guard let raw = root["messages"] as? [JSON], !raw.isEmpty else {
            throw APIError.badRequest("`messages` must be a non-empty array")
        }
        var messages: [ChatMessage] = []
        let system = blockText(root["system"])
        if !system.isEmpty {
            messages.append(ChatMessage(role: "system", content: system, toolCalls: [], toolCallId: nil))
        }
        for m in raw {
            guard let role = m["role"] as? String else { throw APIError.badRequest("a message has no `role`") }
            messages += chatMessages(role: role, content: m["content"])
        }
        let tools = (root["tools"] as? [JSON] ?? []).compactMap { tool -> ToolSpec? in
            guard let name = tool["name"] as? String else { return nil }
            return ToolSpec(name: name, description: tool["description"] as? String ?? "", parameters: tool["input_schema"] as? JSON)
        }
        self.init(messages: messages, tools: tools, stream: root["stream"] as? Bool ?? false,
                  temperature: (root["temperature"] as? NSNumber)?.doubleValue,
                  maxTokens: (root["max_tokens"] as? NSNumber)?.intValue)
    }
}

/// One Messages message as chat messages: a user's tool results become
/// `tool` messages, before any text of theirs; an assistant's `tool_use`
/// blocks become its tool calls.
private func chatMessages(role: String, content: Any?) -> [ChatMessage] {
    if let text = content as? String {
        return [ChatMessage(role: role, content: text, toolCalls: [], toolCallId: nil)]
    }
    let blocks = content as? [JSON] ?? []
    var out: [ChatMessage] = []
    var texts: [String] = []
    var calls: [(id: String, name: String, arguments: String)] = []
    for block in blocks {
        switch block["type"] as? String {
        case "text":
            if let text = block["text"] as? String { texts.append(text) }
        case "tool_use":
            calls.append((block["id"] as? String ?? "", block["name"] as? String ?? "", jsonString(block["input"] ?? [:])))
        case "tool_result":
            var result = blockText(block["content"])
            if block["is_error"] as? Bool == true { result = "Error: \(result)" }
            out.append(ChatMessage(role: "tool", content: result, toolCalls: [], toolCallId: block["tool_use_id"] as? String))
        default:
            break
        }
    }
    if !texts.isEmpty || !calls.isEmpty {
        out.append(ChatMessage(role: role, content: texts.joined(separator: "\n"), toolCalls: calls, toolCallId: nil))
    }
    return out
}

/// A string, or the text of a list of blocks.
private func blockText(_ value: Any?) -> String {
    if let string = value as? String { return string }
    let blocks = value as? [JSON] ?? []
    return blocks.compactMap { $0["type"] as? String == "text" ? $0["text"] as? String : nil }.joined(separator: "\n")
}

private func jsonString(_ value: Any) -> String {
    guard JSONSerialization.isValidJSONObject(value), let data = try? JSONSerialization.data(withJSONObject: value) else {
        return "{}"
    }
    return String(decoding: data, as: UTF8.self)
}

/// A tool call's arguments as the object a `tool_use` block carries.
private func inputObject(_ arguments: String) -> Any {
    (try? JSONSerialization.jsonObject(with: Data(arguments.utf8))) ?? [String: Any]()
}

func messages(_ http: HTTPRequest, _ responder: Responder) async {
    do {
        let request = try ChatRequest(messagesBody: http.body)
        let generation = try Generation(request)
        let id = "msg_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(24).lowercased())"
        let toolText = request.tools.map { $0.name + $0.description + jsonString($0.parameters ?? [:]) }.joined()
        let promptTokens = estimateTokens(generation.parts.instructions + generation.parts.prompt + toolText)

        if request.stream && !generation.hasTools {
            await streamMessageText(generation, id: id, promptTokens: promptTokens, responder)
            return
        }
        let outcome = try await generation.run()
        if request.stream {
            streamMessageOutcome(outcome, id: id, promptTokens: promptTokens, responder)
        } else {
            responder.json(200, message(outcome, id: id, promptTokens: promptTokens))
        }
    } catch {
        responder.json(mapError(error).status, messagesError(mapError(error)))
    }
}

/// Errors in the Messages API's shape: `{"type":"error","error":{...}}`.
private func messagesError(_ error: APIError) -> JSON {
    ["type": "error", "error": ["type": error.type, "message": error.message]]
}

private func contentBlocks(_ outcome: Outcome) -> (blocks: [JSON], stop: String) {
    switch outcome {
    case .text(let text):
        return ([["type": "text", "text": text]], "end_turn")
    case .toolCalls(let calls):
        let blocks: [JSON] = calls.enumerated().map { index, call in
            ["type": "tool_use", "id": "toolu_\(index + 1)", "name": call.name, "input": inputObject(call.argumentsJSON)]
        }
        return (blocks, "tool_use")
    }
}

private func outputTokens(_ outcome: Outcome) -> Int {
    switch outcome {
    case .text(let text): return estimateTokens(text)
    case .toolCalls(let calls): return calls.reduce(0) { $0 + estimateTokens($1.name + $1.argumentsJSON) }
    }
}

private func message(_ outcome: Outcome, id: String, promptTokens: Int) -> JSON {
    let (blocks, stop) = contentBlocks(outcome)
    return ["id": id, "type": "message", "role": "assistant", "model": modelId, "content": blocks,
            "stop_reason": stop, "stop_sequence": NSNull(),
            "usage": ["input_tokens": promptTokens, "output_tokens": outputTokens(outcome)]]
}

// MARK: - Streaming
//
// A stream is named events: message_start, then for each block a
// content_block_start, its deltas and a content_block_stop, then
// message_delta with the stop reason and the output tokens, and message_stop.

private func send(_ responder: Responder, _ name: String, _ object: JSON) {
    var object = object
    object["type"] = name
    responder.event(jsonString(object), name: name)
}

private func startMessage(_ responder: Responder, id: String, promptTokens: Int) {
    responder.startEventStream()
    send(responder, "message_start", ["message": [
        "id": id, "type": "message", "role": "assistant", "model": modelId, "content": [JSON](),
        "stop_reason": NSNull(), "stop_sequence": NSNull(),
        "usage": ["input_tokens": promptTokens, "output_tokens": 0],
    ] as JSON])
}

private func finishMessage(_ responder: Responder, stop: String, outputTokens: Int) {
    send(responder, "message_delta", ["delta": ["stop_reason": stop, "stop_sequence": NSNull()] as JSON,
                                      "usage": ["output_tokens": outputTokens]])
    send(responder, "message_stop", [:])
    responder.endEventStream()
}

/// Streams a text answer as it is generated. As with chat completions, the
/// first snapshot is awaited before the headers go out, so an early failure
/// is still a proper HTTP error.
private func streamMessageText(_ generation: Generation, id: String, promptTokens: Int, _ responder: Responder) async {
    var iterator = generation.stream().makeAsyncIterator()
    var sent = ""
    var started = false
    do {
        var next = try await iterator.next()
        startMessage(responder, id: id, promptTokens: promptTokens)
        started = true
        send(responder, "content_block_start", ["index": 0, "content_block": ["type": "text", "text": ""]])
        while let snapshot = next {
            // Snapshots hold the whole text so far; send only what is new.
            if snapshot.hasPrefix(sent), snapshot.count > sent.count {
                send(responder, "content_block_delta", ["index": 0, "delta": ["type": "text_delta", "text": String(snapshot.dropFirst(sent.count))]])
                sent = snapshot
            } else if !snapshot.hasPrefix(sent) {
                sent = snapshot  // the model rewrote earlier text; nothing sensible to send
            }
            next = try await iterator.next()
        }
        send(responder, "content_block_stop", ["index": 0])
        finishMessage(responder, stop: "end_turn", outputTokens: estimateTokens(sent))
    } catch {
        let failure = mapError(error)
        if !started {
            responder.json(failure.status, messagesError(failure))
            return
        }
        send(responder, "error", ["error": ["type": failure.type, "message": failure.message]])
        responder.endEventStream()
    }
}

/// Streams an already finished outcome (used when tools are present).
private func streamMessageOutcome(_ outcome: Outcome, id: String, promptTokens: Int, _ responder: Responder) {
    startMessage(responder, id: id, promptTokens: promptTokens)
    let (blocks, stop) = contentBlocks(outcome)
    for (index, block) in blocks.enumerated() {
        if block["type"] as? String == "tool_use" {
            var start = block
            start["input"] = [String: Any]()
            send(responder, "content_block_start", ["index": index, "content_block": start])
            send(responder, "content_block_delta", ["index": index, "delta": ["type": "input_json_delta", "partial_json": jsonString(block["input"] ?? [:])]])
        } else {
            send(responder, "content_block_start", ["index": index, "content_block": ["type": "text", "text": ""]])
            send(responder, "content_block_delta", ["index": index, "delta": ["type": "text_delta", "text": block["text"] ?? ""]])
        }
        send(responder, "content_block_stop", ["index": index])
    }
    finishMessage(responder, stop: stop, outputTokens: outputTokens(outcome))
}
