import Foundation

typealias JSON = [String: Any]

struct ToolSpec {
    let name: String
    let description: String
    let parameters: JSON?
}

struct ChatMessage {
    let role: String
    let content: String
    /// Set on assistant messages that called tools.
    let toolCalls: [(id: String, name: String, arguments: String)]
    /// Set on `tool` messages.
    let toolCallId: String?
}

struct ChatRequest {
    let messages: [ChatMessage]
    let tools: [ToolSpec]
    let stream: Bool
    let temperature: Double?
    let maxTokens: Int?

    init(messages: [ChatMessage], tools: [ToolSpec], stream: Bool, temperature: Double?, maxTokens: Int?) {
        self.messages = messages
        self.tools = tools
        self.stream = stream
        self.temperature = temperature
        self.maxTokens = maxTokens
    }

    /// Reads an OpenAI chat completion request. Unknown fields are ignored.
    init(body: Data) throws {
        guard let root = (try? JSONSerialization.jsonObject(with: body)) as? JSON else {
            throw APIError.badRequest("the body is not a JSON object")
        }
        guard let raw = root["messages"] as? [JSON], !raw.isEmpty else {
            throw APIError.badRequest("`messages` must be a non-empty array")
        }
        messages = try raw.map(ChatRequest.message)
        tools = (root["tools"] as? [JSON] ?? []).compactMap { tool in
            guard let function = tool["function"] as? JSON, let name = function["name"] as? String else { return nil }
            return ToolSpec(name: name, description: function["description"] as? String ?? "", parameters: function["parameters"] as? JSON)
        }
        stream = root["stream"] as? Bool ?? false
        temperature = (root["temperature"] as? NSNumber)?.doubleValue
        maxTokens = ((root["max_completion_tokens"] ?? root["max_tokens"]) as? NSNumber)?.intValue
    }

    private static func message(_ m: JSON) throws -> ChatMessage {
        guard let role = m["role"] as? String else { throw APIError.badRequest("a message has no `role`") }
        let calls = (m["tool_calls"] as? [JSON] ?? []).map { call -> (id: String, name: String, arguments: String) in
            let function = call["function"] as? JSON ?? [:]
            return (call["id"] as? String ?? "", function["name"] as? String ?? "", function["arguments"] as? String ?? "{}")
        }
        return ChatMessage(role: role, content: text(of: m["content"]), toolCalls: calls, toolCallId: m["tool_call_id"] as? String)
    }

    /// Content is a string or a list of parts; only text parts are used.
    private static func text(of content: Any?) -> String {
        if let string = content as? String { return string }
        if let parts = content as? [JSON] {
            return parts.compactMap { $0["text"] as? String }.joined(separator: "\n")
        }
        return ""
    }
}
