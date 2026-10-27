import Foundation

/// What a session needs: instructions, and the one prompt to answer.
struct PromptParts {
    let instructions: String
    let prompt: String
}

/// The model takes one prompt, so earlier turns are folded into it as a
/// labelled transcript. System messages become the session's instructions.
func buildPrompt(from messages: [ChatMessage]) -> PromptParts {
    let instructions = messages.filter { $0.role == "system" || $0.role == "developer" }
        .map(\.content).joined(separator: "\n\n")
    let turns = messages.filter { $0.role != "system" && $0.role != "developer" }

    // A single user message needs no transcript.
    if turns.count == 1, turns[0].role == "user" {
        return PromptParts(instructions: instructions, prompt: turns[0].content)
    }

    // A tool message carries only the id of its call; look the name up.
    var names: [String: String] = [:]
    for message in turns { for call in message.toolCalls { names[call.id] = call.name } }

    var lines: [String] = []
    for message in turns {
        switch message.role {
        case "user":
            lines.append("User: \(message.content)")
        case "assistant":
            if !message.content.isEmpty { lines.append("Assistant: \(message.content)") }
            for call in message.toolCalls {
                lines.append("Assistant called the tool \(call.name) with arguments \(call.arguments)")
            }
        case "tool":
            let name = message.toolCallId.flatMap { names[$0] } ?? "a tool"
            lines.append("Result of the tool \(name): \(message.content)")
        default:
            lines.append("\(message.role): \(message.content)")
        }
    }
    let prompt = """
        This is the conversation so far.

        \(lines.joined(separator: "\n"))

        Reply to the latest message. Use the tool results above where they answer it.
        """
    return PromptParts(instructions: instructions, prompt: prompt)
}

/// FoundationModels reports no token counts here, so usage is estimated at
/// about four characters a token. It is only a guide.
func estimateTokens(_ text: String) -> Int {
    max(1, (text.utf8.count + 3) / 4)
}
