import Foundation
import FoundationModels

/// What one generation produced.
enum Outcome {
    case text(String)
    case toolCalls([ToolInvocation])
}

/// A started generation. Streaming is only for plain text; with tools the
/// whole answer is computed first, because a tool call can arrive at any point.
struct Generation {
    let session: LanguageModelSession
    let recorder: CallRecorder
    let parts: PromptParts
    let options: GenerationOptions
    let hasTools: Bool

    init(_ request: ChatRequest) throws {
        guard case .available = SystemLanguageModel.default.availability else {
            if case .unavailable(let reason) = SystemLanguageModel.default.availability {
                throw APIError(status: 503, type: "model_unavailable", message: "Apple's on-device model is unavailable: \(unavailableReason(reason))")
            }
            throw APIError(status: 503, type: "model_unavailable", message: "Apple's on-device model is unavailable")
        }
        let recorder = CallRecorder()
        self.recorder = recorder
        let tools: [any Tool] = try request.tools.map {
            BridgedTool(name: $0.name, description: $0.description,
                        parameters: try SchemaBuilder.arguments(of: $0.parameters, tool: $0.name), recorder: recorder)
        }
        hasTools = !tools.isEmpty
        parts = buildPrompt(from: request.messages)
        let instructions = parts.instructions.isEmpty ? nil : parts.instructions
        session = LanguageModelSession(model: .default, tools: tools, instructions: instructions)
        options = GenerationOptions(temperature: request.temperature, maximumResponseTokens: request.maxTokens)
    }

    /// Runs to the end. A recorded tool call wins over text.
    func run() async throws -> Outcome {
        do {
            let response = try await session.respond(to: parts.prompt, options: options)
            let calls = recorder.all
            return calls.isEmpty ? .text(response.content) : .toolCalls(calls)
        } catch {
            // The tool threw to stop us; the error comes back wrapped.
            let calls = recorder.all
            if !calls.isEmpty { return .toolCalls(calls) }
            throw mapError(error)
        }
    }

    /// Text snapshots as they grow (each holds the whole text so far).
    func stream() -> AsyncThrowingStream<String, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    for try await snapshot in session.streamResponse(to: parts.prompt, options: options) {
                        continuation.yield(snapshot.content)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: mapError(error))
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

/// Maps the framework's errors to OpenAI-style ones a client can act on.
func mapError(_ error: Error) -> APIError {
    if let api = error as? APIError { return api }
    guard let failure = error as? LanguageModelSession.GenerationError else {
        return APIError(status: 500, type: "server_error", message: "\(error)")
    }
    switch failure {
    case .exceededContextWindowSize:
        return APIError(status: 400, type: "context_length_exceeded", message: "The prompt and answer do not fit the model's context window (\(SystemLanguageModel.default.contextSize) tokens). Send less text.", code: "context_length_exceeded")
    case .guardrailViolation:
        return APIError(status: 400, type: "content_filter", message: "Apple's safety guardrails refused this request.", code: "content_filter")
    case .refusal:
        return APIError(status: 400, type: "content_filter", message: "The model declined to answer.", code: "content_filter")
    case .assetsUnavailable:
        return APIError(status: 503, type: "model_unavailable", message: "The model's assets are not available (still downloading?).")
    case .rateLimited:
        return APIError(status: 429, type: "rate_limit_exceeded", message: "The system is rate limiting the on-device model; try again shortly.")
    case .concurrentRequests:
        return APIError(status: 429, type: "rate_limit_exceeded", message: "The on-device model is busy with another request.")
    case .unsupportedLanguageOrLocale:
        return APIError(status: 400, type: "invalid_request_error", message: "The model does not support this language or locale.")
    default:
        return APIError(status: 500, type: "server_error", message: "\(failure)")
    }
}
