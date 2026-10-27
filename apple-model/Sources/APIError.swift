import Foundation

/// An error that is sent to the client in OpenAI's error shape:
/// `{"error":{"message":...,"type":...,"code":...}}`.
struct APIError: Error {
    let status: Int
    let type: String
    let message: String
    var code: String? = nil

    var body: [String: Any] {
        var inner: [String: Any] = ["message": message, "type": type]
        inner["code"] = code
        return ["error": inner]
    }

    static func badRequest(_ message: String) -> APIError {
        APIError(status: 400, type: "invalid_request_error", message: message)
    }
}
