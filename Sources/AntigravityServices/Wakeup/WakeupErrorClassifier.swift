import AntigravityCore
import Foundation

public struct ClassifiedWakeupError: Sendable, Equatable {
    public let status: VerificationStatus
    public let kind: String // tos_violation | verification_required | subscription_required | auth_expired | quota | temporary | failed
    public let message: String
    public let errorCode: Int?
    public let validationUrl: String?
    public let appealUrl: String?
    public let trajectoryId: String?
}

public enum WakeupErrorClassifier {
    public static let structuredPrefix = "AG_WAKEUP_ERROR_JSON:"

    public static func encodeStructured(
        kind: String,
        message: String,
        errorCode: Int? = nil,
        validationUrl: String? = nil,
        appealUrl: String? = nil,
        trajectoryId: String? = nil
    ) -> String {
        var obj: [String: Any] = [
            "version": 1,
            "kind": kind,
            "message": message
        ]
        if let errorCode { obj["errorCode"] = errorCode }
        if let validationUrl { obj["validationUrl"] = validationUrl }
        if let appealUrl { obj["appealUrl"] = appealUrl }
        if let trajectoryId { obj["trajectoryId"] = trajectoryId }
        if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]) {
            return structuredPrefix + String(decoding: data, as: UTF8.self)
        }
        return message
    }

    public static func classify(rawMessage: String, email: String?) -> ClassifiedWakeupError {
        if rawMessage.hasPrefix(structuredPrefix) {
            let jsonPart = String(rawMessage.dropFirst(structuredPrefix.count))
            if let data = jsonPart.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                let kind = (obj["kind"] as? String ?? "failed").lowercased()
                let msg = (obj["message"] as? String) ?? rawMessage
                let code = obj["errorCode"] as? Int
                let rawVal = obj["validationUrl"] as? String
                let valUrl = rawVal.map { CloudCodeHttpClient.formatGoogleValidationURL($0, email: email) }
                let appeal = obj["appealUrl"] as? String
                let traj = obj["trajectoryId"] as? String
                return finalize(kind: kind, msg: msg, code: code, valUrl: valUrl, appealUrl: appeal, trajId: traj)
            }
        }

        let lower = rawMessage.lowercased()
        // 1. tos_violation (highest priority)
        if lower.contains("tos_violation") || lower.contains("terms_of_service") || lower.contains("violation of terms") || lower.contains("appeal_url") {
            let appeal = extractURL(from: rawMessage, hint: "appeal")
            return finalize(kind: "tos_violation", msg: rawMessage, code: 403, valUrl: nil, appealUrl: appeal, trajId: nil)
        }
        // 2. VALIDATION_REQUIRED / verification_required
        if lower.contains("validation_required") || lower.contains("account_disabled") || lower.contains("verify your account") || lower.contains("validation_url") {
            let v = extractURL(from: rawMessage, hint: "google.com").map { CloudCodeHttpClient.formatGoogleValidationURL($0, email: email) }
            return finalize(kind: "verification_required", msg: rawMessage, code: 403, valUrl: v, appealUrl: nil, trajId: nil)
        }
        // 3. SUBSCRIPTION_REQUIRED
        if lower.contains("subscription_required") || lower.contains("subscription required") {
            return finalize(kind: "subscription_required", msg: rawMessage, code: 403, valUrl: nil, appealUrl: nil, trajId: nil)
        }
        // 4. auth_expired
        if lower.contains("authorization expired") || lower.contains("unauthorized") || lower.contains("unauthenticated") || lower.contains("invalid_grant") || lower.contains("wakeup_acp_auth_required") {
            return finalize(kind: "auth_expired", msg: rawMessage, code: 401, valUrl: nil, appealUrl: nil, trajId: nil)
        }
        // 5. quota / temporary
        if lower.contains("429") || lower.contains("resource_exhausted") {
            return finalize(kind: "quota", msg: rawMessage, code: 429, valUrl: nil, appealUrl: nil, trajId: nil)
        }
        if lower.contains("timeout") || lower.contains("503") || lower.contains("502") || lower.contains("504") {
            return finalize(kind: "temporary", msg: rawMessage, code: 503, valUrl: nil, appealUrl: nil, trajId: nil)
        }
        return finalize(kind: "failed", msg: rawMessage, code: nil, valUrl: nil, appealUrl: nil, trajId: nil)
    }

    private static func finalize(
        kind: String,
        msg: String,
        code: Int?,
        valUrl: String?,
        appealUrl: String?,
        trajId: String?
    ) -> ClassifiedWakeupError {
        let status: VerificationStatus
        switch kind {
        case "tos_violation": status = .tosViolation
        case "verification_required": status = .verificationRequired
        case "auth_expired": status = .authExpired
        default: status = .failed
        }
        return ClassifiedWakeupError(
            status: status,
            kind: kind,
            message: msg,
            errorCode: code,
            validationUrl: valUrl,
            appealUrl: appealUrl,
            trajectoryId: trajId
        )
    }

    private static func extractURL(from text: String, hint: String) -> String? {
        guard let regex = try? NSRegularExpression(pattern: "https?://[^\\s\"'<>]+") else { return nil }
        let ns = text as NSString
        let matches = regex.matches(in: text, range: NSRange(location: 0, length: ns.length))
        for m in matches {
            let u = ns.substring(with: m.range)
            if u.lowercased().contains(hint.lowercased()) { return u }
        }
        return matches.first.map { ns.substring(with: $0.range) }
    }
}
