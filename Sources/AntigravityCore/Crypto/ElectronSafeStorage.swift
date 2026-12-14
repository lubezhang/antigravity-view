import CommonCrypto
import Foundation

/// Decrypts Electron `safeStorage` blobs on macOS (`v10` / `v11` + PBKDF2-HMAC-SHA1 + AES-128-CBC).
public enum ElectronSafeStorage {
    public struct KeychainCandidate: Sendable {
        public let service: String
        public let account: String?
        public init(service: String, account: String?) {
            self.service = service
            self.account = account
        }
    }

    public static let antigravityIdeCandidates: [KeychainCandidate] = [
        .init(service: "Antigravity IDE Safe Storage", account: "Antigravity IDE Key"),
        .init(service: "Antigravity IDE Safe Storage", account: nil),
        .init(service: "Antigravity Safe Storage", account: "Antigravity Key"),
        .init(service: "Antigravity Safe Storage", account: "Antigravity Safe Storage"),
        .init(service: "Antigravity Safe Storage", account: nil)
    ]

    /// Extract raw encrypted bytes from Node Buffer JSON `{"type":"Buffer","data":[...]}`, byte array, base64, or hex.
    public static func decodeStoredBlob(_ raw: String) -> Data? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("{"), let data = trimmed.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let arr = obj["data"] as? [Int] {
            return Data(arr.map { UInt8(clamping: $0) })
        }
        if trimmed.hasPrefix("["), let data = trimmed.data(using: .utf8),
           let arr = try? JSONSerialization.jsonObject(with: data) as? [Int] {
            return Data(arr.map { UInt8(clamping: $0) })
        }
        if let b64 = Data(base64Encoded: trimmed), b64.count > 3 {
            return b64
        }
        if trimmed.count % 2 == 0, trimmed.allSatisfy({ $0.isHexDigit }) {
            var bytes = Data()
            var idx = trimmed.startIndex
            while idx < trimmed.endIndex {
                let next = trimmed.index(idx, offsetBy: 2)
                if let b = UInt8(trimmed[idx..<next], radix: 16) {
                    bytes.append(b)
                }
                idx = next
            }
            if !bytes.isEmpty { return bytes }
        }
        return nil
    }

    /// Decrypt `v10` / `v11` Electron safeStorage ciphertext with the given macOS Keychain password.
    public static func decrypt(blob: Data, password: String) -> Data? {
        guard blob.count > 3 else { return nil }
        let prefix = String(decoding: blob.prefix(3), as: UTF8.self)
        guard prefix == "v10" || prefix == "v11" else { return nil }
        let body = Data(blob.dropFirst(3))
        let iv = Data(repeating: 0x20, count: 16)

        if let key = deriveKey(password: password, iterations: 1003),
           let plain = aes128CBCDecrypt(data: body, key: key, iv: iv) {
            if prefix == "v10" || String(data: plain, encoding: .utf8) != nil {
                return plain
            }
        }
        if prefix == "v11",
           let key = deriveKey(password: password, iterations: 1),
           let plain = aes128CBCDecrypt(data: body, key: key, iv: iv) {
            return plain
        }
        return nil
    }

    /// Encrypt for unit testing and round-trip verification.
    public static func encryptForTesting(plaintext: Data, password: String, version: String = "v10", iterations: UInt32 = 1003) -> Data? {
        guard let key = deriveKey(password: password, iterations: iterations) else { return nil }
        let iv = Data(repeating: 0x20, count: 16)
        guard let encrypted = aes128CBCEncrypt(data: plaintext, key: key, iv: iv) else { return nil }
        var out = Data(version.utf8)
        out.append(encrypted)
        return out
    }

    private static func deriveKey(password: String, iterations: UInt32) -> Data? {
        let salt = Data("saltysalt".utf8)
        let passData = Data(password.utf8)
        var derived = Data(count: 16)
        let status = derived.withUnsafeMutableBytes { derivedPtr in
            salt.withUnsafeBytes { saltPtr in
                passData.withUnsafeBytes { passPtr in
                    CCKeyDerivationPBKDF(
                        CCPBKDFAlgorithm(kCCPBKDF2),
                        passPtr.bindMemory(to: Int8.self).baseAddress,
                        passData.count,
                        saltPtr.bindMemory(to: UInt8.self).baseAddress,
                        salt.count,
                        CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA1),
                        iterations,
                        derivedPtr.bindMemory(to: UInt8.self).baseAddress,
                        16
                    )
                }
            }
        }
        return status == kCCSuccess ? derived : nil
    }

    private static func aes128CBCDecrypt(data: Data, key: Data, iv: Data) -> Data? {
        let outCap = data.count + kCCBlockSizeAES128
        var out = Data(count: outCap)
        var outLength = 0
        let status = out.withUnsafeMutableBytes { outPtr in
            data.withUnsafeBytes { dataPtr in
                key.withUnsafeBytes { keyPtr in
                    iv.withUnsafeBytes { ivPtr in
                        CCCrypt(
                            CCOperation(kCCDecrypt),
                            CCAlgorithm(kCCAlgorithmAES),
                            CCOptions(kCCOptionPKCS7Padding),
                            keyPtr.baseAddress, key.count,
                            ivPtr.baseAddress,
                            dataPtr.baseAddress, data.count,
                            outPtr.baseAddress, outCap,
                            &outLength
                        )
                    }
                }
            }
        }
        guard status == kCCSuccess else { return nil }
        out.count = outLength
        return out
    }

    private static func aes128CBCEncrypt(data: Data, key: Data, iv: Data) -> Data? {
        let outCap = data.count + kCCBlockSizeAES128
        var out = Data(count: outCap)
        var outLength = 0
        let status = out.withUnsafeMutableBytes { outPtr in
            data.withUnsafeBytes { dataPtr in
                key.withUnsafeBytes { keyPtr in
                    iv.withUnsafeBytes { ivPtr in
                        CCCrypt(
                            CCOperation(kCCEncrypt),
                            CCAlgorithm(kCCAlgorithmAES),
                            CCOptions(kCCOptionPKCS7Padding),
                            keyPtr.baseAddress, key.count,
                            ivPtr.baseAddress,
                            dataPtr.baseAddress, data.count,
                            outPtr.baseAddress, outCap,
                            &outLength
                        )
                    }
                }
            }
        }
        guard status == kCCSuccess else { return nil }
        out.count = outLength
        return out
    }
}
