import Foundation

let modelId = "apple-on-device"

func route(_ request: HTTPRequest, _ responder: Responder) async {
    switch (request.method, request.path) {
    case ("GET", "/health"):
        responder.json(200, ["status": "ok"])
    case ("GET", "/v1/models"):
        responder.json(200, ["object": "list", "data": [["id": modelId, "object": "model", "created": 0, "owned_by": "apple"]]])
    case ("POST", "/v1/chat/completions"):
        await chatCompletions(request, responder)
    case ("POST", "/v1/messages"):
        await messages(request, responder)
    case (_, "/health"), (_, "/v1/models"), (_, "/v1/chat/completions"), (_, "/v1/messages"):
        responder.error(APIError(status: 405, type: "invalid_request_error", message: "method not allowed"))
    default:
        responder.error(APIError(status: 404, type: "invalid_request_error", message: "no such route: \(request.path)"))
    }
}

private func chatCompletions(_ http: HTTPRequest, _ responder: Responder) async {
    do {
        let request = try ChatRequest(body: http.body)
        let generation = try Generation(request)
        let id = "chatcmpl-\(UUID().uuidString.prefix(12).lowercased())"
        let created = Int(Date().timeIntervalSince1970)
        // Tool definitions take room in the prompt too, so count them.
        let toolText = request.tools.map { tool in
            tool.name + tool.description + String(decoding: (try? JSONSerialization.data(withJSONObject: tool.parameters ?? [:])) ?? Data(), as: UTF8.self)
        }.joined()
        let promptTokens = estimateTokens(generation.parts.instructions + generation.parts.prompt + toolText)

        if request.stream && !generation.hasTools {
            await streamText(generation, id: id, created: created, promptTokens: promptTokens, responder)
            return
        }

        let outcome = try await generation.run()
        if request.stream {
            streamOutcome(outcome, id: id, created: created, promptTokens: promptTokens, responder)
        } else {
            responder.json(200, completion(outcome, id: id, created: created, promptTokens: promptTokens))
        }
    } catch {
        responder.error(mapError(error))
    }
}

// MARK: - Response shapes

/// The `usage` object. Counts are estimates; see `estimateTokens`.
private func usage(prompt: Int, completion: Int) -> JSON {
    ["prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion, "estimated": true]
}

private func toolCallObjects(_ calls: [ToolInvocation]) -> [JSON] {
    calls.enumerated().map { index, call in
        ["id": "call_\(index + 1)", "type": "function", "function": ["name": call.name, "arguments": call.argumentsJSON]]
    }
}

private func completionTokens(_ outcome: Outcome) -> Int {
    switch outcome {
    case .text(let text): return estimateTokens(text)
    case .toolCalls(let calls): return calls.reduce(0) { $0 + estimateTokens($1.name + $1.argumentsJSON) }
    }
}

private func completion(_ outcome: Outcome, id: String, created: Int, promptTokens: Int) -> JSON {
    var message: JSON = ["role": "assistant"]
    var finish = "stop"
    switch outcome {
    case .text(let text):
        message["content"] = text
    case .toolCalls(let calls):
        message["content"] = NSNull()
        message["tool_calls"] = toolCallObjects(calls)
        finish = "tool_calls"
    }
    return ["id": id, "object": "chat.completion", "created": created, "model": modelId,
            "choices": [["index": 0, "message": message, "finish_reason": finish]],
            "usage": usage(prompt: promptTokens, completion: completionTokens(outcome))]
}

// MARK: - Streaming

private func chunk(_ id: String, _ created: Int, delta: JSON, finish: String? = nil, usage: JSON? = nil) -> String {
    var object: JSON = ["id": id, "object": "chat.completion.chunk", "created": created, "model": modelId,
                        "choices": [["index": 0, "delta": delta, "finish_reason": finish as Any? ?? NSNull()]]]
    object["usage"] = usage
    return String(decoding: (try? JSONSerialization.data(withJSONObject: object)) ?? Data(), as: UTF8.self)
}

/// Streams a text answer as it is generated. The first snapshot is awaited
/// before the headers go out, so an early failure (such as an over-long
/// prompt) can still be a proper HTTP error.
private func streamText(_ generation: Generation, id: String, created: Int, promptTokens: Int, _ responder: Responder) async {
    var iterator = generation.stream().makeAsyncIterator()
    var sent = ""
    var started = false
    do {
        var next = try await iterator.next()
        responder.startEventStream()
        started = true
        responder.event(chunk(id, created, delta: ["role": "assistant", "content": ""]))
        while let snapshot = next {
            // Snapshots hold the whole text so far; send only what is new.
            if snapshot.hasPrefix(sent), snapshot.count > sent.count {
                responder.event(chunk(id, created, delta: ["content": String(snapshot.dropFirst(sent.count))]))
                sent = snapshot
            } else if !snapshot.hasPrefix(sent) {
                sent = snapshot  // the model rewrote earlier text; nothing sensible to send
            }
            next = try await iterator.next()
        }
        responder.event(chunk(id, created, delta: [:], finish: "stop", usage: usage(prompt: promptTokens, completion: estimateTokens(sent))))
        responder.event("[DONE]")
    } catch {
        let failure = mapError(error)
        if !started {
            responder.error(failure)
            return
        }
        responder.event(String(decoding: (try? JSONSerialization.data(withJSONObject: failure.body)) ?? Data(), as: UTF8.self))
    }
    responder.endEventStream()
}

/// Streams an already finished outcome (used when tools are present).
private func streamOutcome(_ outcome: Outcome, id: String, created: Int, promptTokens: Int, _ responder: Responder) {
    responder.startEventStream()
    responder.event(chunk(id, created, delta: ["role": "assistant", "content": ""]))
    var finish = "stop"
    switch outcome {
    case .text(let text):
        responder.event(chunk(id, created, delta: ["content": text]))
    case .toolCalls(let calls):
        let deltas = toolCallObjects(calls).enumerated().map { index, call -> JSON in
            var call = call; call["index"] = index; return call
        }
        responder.event(chunk(id, created, delta: ["tool_calls": deltas]))
        finish = "tool_calls"
    }
    responder.event(chunk(id, created, delta: [:], finish: finish,
                          usage: usage(prompt: promptTokens, completion: completionTokens(outcome))))
    responder.event("[DONE]")
    responder.endEventStream()
}
