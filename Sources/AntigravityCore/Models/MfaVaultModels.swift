import CryptoKit
import Foundation

public struct MfaVaultEntry: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var label: String
    public var issuer: String?
    public var accountEmail: String?
    public var secret: String // Base32 normalized
    public var digits: Int
    public var period: Int
    public var notes: String?
    public var createdAt: Int64
    public var updatedAt: Int64

    public init(
        id: String = UUID().uuidString.lowercased(),
        label: String,
        issuer: String? = nil,
        accountEmail: String? = nil,
        secret: String,
        digits: Int = 6,
        period: Int = 30,
        notes: String? = nil,
        createdAt: Int64 = Int64(Date().timeIntervalSince1970),
        updatedAt: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.id = id
        self.label = label
        self.issuer = issuer
        self.accountEmail = accountEmail
        self.secret = TotpGenerator.normalizeBase32(secret)
        self.digits = digits
        self.period = period
        self.notes = notes
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }

    public var secretIdentity: String {
        "\(secret)|\(label.lowercased())|\(issuer?.lowercased() ?? "")"
    }
}

public struct MfaCheckpointMeta: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var createdAt: Int64
    public var entryCount: Int
    public var sha256: String
    public var note: String?
}

public enum TotpGenerator {
    public static func normalizeBase32(_ raw: String) -> String {
        raw.uppercased().filter { ("A"..."Z").contains($0) || ("2"..."7").contains($0) }
    }

    public static func decodeBase32(_ input: String) -> Data? {
        let alphabet = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
        var lookup: [Character: UInt8] = [:]
        for (i, ch) in alphabet.enumerated() {
            lookup[ch] = UInt8(i)
        }
        let cleaned = normalizeBase32(input)
        guard !cleaned.isEmpty else { return nil }

        var buffer: UInt32 = 0
        var bitsLeft = 0
        var output = Data()
        for ch in cleaned {
            guard let val = lookup[ch] else { return nil }
            buffer = (buffer << 5) | UInt32(val)
            bitsLeft += 5
            if bitsLeft >= 8 {
                bitsLeft -= 8
                output.append(UInt8((buffer >> bitsLeft) & 0xFF))
            }
        }
        return output.isEmpty ? nil : output
    }

    /// Generate RFC 6238 TOTP code and remaining seconds in current period.
    public static func generate(
        secret: String,
        digits: Int = 6,
        period: Int = 30,
        now: Date = Date()
    ) -> (code: String, remainingSeconds: Int)? {
        guard period > 0, let keyData = decodeBase32(secret) else { return nil }
        let timestamp = Int64(now.timeIntervalSince1970)
        let counter = UInt64(timestamp / Int64(period))
        let remaining = period - Int(timestamp % Int64(period))

        var bigEndianCounter = counter.bigEndian
        let counterData = withUnsafeBytes(of: &bigEndianCounter) { Data($0) }
        let mac = Data(HMAC<Insecure.SHA1>.authenticationCode(for: counterData, using: SymmetricKey(data: keyData)))
        guard mac.count >= 20 else { return nil }
        let offset = Int(mac[mac.count - 1] & 0x0F)
        let truncated =
            (UInt32(mac[offset] & 0x7F) << 24)
            | (UInt32(mac[offset + 1]) << 16)
            | (UInt32(mac[offset + 2]) << 8)
            | UInt32(mac[offset + 3])

        let mod = UInt32(pow(10.0, Double(max(6, min(8, digits)))))
        let otp = truncated % mod
        let formatted = String(format: "%0*u", max(6, min(8, digits)), otp)
        return (formatted, remaining)
    }

    public static func parseOtpauthURI(_ uriString: String) -> MfaVaultEntry? {
        guard let comps = URLComponents(string: uriString.trimmingCharacters(in: .whitespacesAndNewlines)),
              comps.scheme?.lowercased() == "otpauth",
              comps.host?.lowercased() == "totp" else {
            return nil
        }
        let params = Dictionary(uniqueKeysWithValues: (comps.queryItems ?? []).compactMap { item -> (String, String)? in
            guard let v = item.value else { return nil }
            return (item.name.lowercased(), v)
        })
        guard let rawSecret = params["secret"], !normalizeBase32(rawSecret).isEmpty else { return nil }
        let rawPath = comps.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let decodedPath = rawPath.removingPercentEncoding ?? rawPath
        let parts = decodedPath.split(separator: ":", maxSplits: 1).map(String.init)
        let issuer = params["issuer"] ?? (parts.count == 2 ? parts[0] : nil)
        let label = parts.count == 2 ? parts[1].trimmingCharacters(in: .whitespaces) : (decodedPath.isEmpty ? "TOTP" : decodedPath)
        let email = label.contains("@") ? label : nil
        let digits = Int(params["digits"] ?? "") ?? 6
        let period = Int(params["period"] ?? "") ?? 30
        return MfaVaultEntry(label: label, issuer: issuer, accountEmail: email, secret: rawSecret, digits: digits, period: period)
    }

    public static func buildOtpauthURI(_ entry: MfaVaultEntry) -> String {
        let issuer = entry.issuer?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "Antigravity"
        let label = "\(issuer):\(entry.label)".addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? entry.label
        let encIssuer = issuer.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? issuer
        return "otpauth://totp/\(label)?secret=\(entry.secret)&issuer=\(encIssuer)&digits=\(entry.digits)&period=\(entry.period)"
    }
}
