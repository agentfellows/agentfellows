import Foundation
import FoundationModels

/// Why the model cannot be used, in words a person can act on.
func unavailableReason(_ reason: SystemLanguageModel.Availability.UnavailableReason) -> String {
    switch reason {
    case .deviceNotEligible: return "this device is not eligible for Apple Intelligence"
    case .appleIntelligenceNotEnabled: return "Apple Intelligence is not turned on in System Settings"
    case .modelNotReady: return "the model is not ready yet (still downloading?)"
    @unknown default: return "the model is unavailable"
    }
}

/// `check`: prints one JSON line and exits 0 when the model can be used, 1 when not.
func runCheck() -> Never {
    let model = SystemLanguageModel.default
    var line: [String: Any]
    var ok = false
    switch model.availability {
    case .available:
        ok = true
        line = ["available": true, "reason": "", "context_size": model.contextSize]
    case .unavailable(let reason):
        line = ["available": false, "reason": unavailableReason(reason), "context_size": 0]
    }
    let data = try! JSONSerialization.data(withJSONObject: line, options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
    exit(ok ? 0 : 1)
}
