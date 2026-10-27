import Foundation
import FoundationModels

/// A tool call the model asked for, ready to be returned to the client.
struct ToolInvocation {
    let name: String
    let argumentsJSON: String
}

/// Collects the calls made during one generation. FoundationModels may call
/// tools from another thread, hence the lock.
final class CallRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [ToolInvocation] = []

    func record(_ call: ToolInvocation) {
        lock.lock(); defer { lock.unlock() }
        calls.append(call)
    }

    var all: [ToolInvocation] {
        lock.lock(); defer { lock.unlock() }
        return calls
    }
}

/// Thrown from a tool's `call` to stop generation: the gateway runs tools,
/// not this process, so the call must be returned and not executed.
struct StopForToolCall: Error {}

/// An OpenAI function tool as a FoundationModels tool. FoundationModels would
/// run it in-process; instead `call` records the arguments and throws, which
/// ends the generation early (the error arrives wrapped in `ToolCallError`).
struct BridgedTool: Tool {
    typealias Arguments = GeneratedContent
    typealias Output = String

    let name: String
    let description: String
    let parameters: GenerationSchema
    let recorder: CallRecorder

    func call(arguments: GeneratedContent) async throws -> String {
        recorder.record(ToolInvocation(name: name, argumentsJSON: arguments.jsonString))
        throw StopForToolCall()
    }
}
