import CryptoKit
import Foundation

/// Envelope compatible byte-for-byte with `cockpit-tools` `SecureAccountEnvelope`.
public struct SecureAccountEnvelope: Codable, Sendable, Equatable {
    public static let currentVersion = 1
    public static let algorithmName = "AES-256-GCM"
    public static let defaultKeyId = "local-secure-account-storage-v1"
    public static let rotationIntervalSeconds: Int64 = 30 * 24 * 60 * 60 // 30 days

    public let version: Int
    public let kind: String
    public let algorithm: String
    public let keyId: String
    public let nonce: String
    public let ciphertext: String
    public let encryptedAt: Int64

    enum CodingKeys: String, CodingKey {
        case version
        case kind
        case algorithm
        case keyId = "key_id"
        case nonce
        case ciphertext
        case encryptedAt = "encrypted_at"
    }

    public init(
        version: Int = Self.currentVersion,
        kind: String,
        algorithm: String = Self.algorithmName,
        keyId: String = Self.defaultKeyId,
        nonce: String,
        ciphertext: String,
        encryptedAt: Int64
    ) {
        self.version = version
        self.kind = kind
        self.algorithm = algorithm
        self.keyId = keyId
        self.nonce = nonce
        self.ciphertext = ciphertext
        self.encryptedAt = encryptedAt
    }

    public func needsRotation(now: Int64 = Int64(Date().timeIntervalSince1970)) -> Bool {
        now - encryptedAt >= Self.rotationIntervalSeconds
    }
}

public enum SecureCryptoError: Error, LocalizedError, Sendable {
    case missingMasterKey(String)
    case invalidMasterKey(String)
    case invalidEnvelope(String)
    case decryptionFailed(String)

    public var errorDescription: String? {
        switch self {
        case .missingMasterKey(let p): return "Master key missing at \(p)"
        case .invalidMasterKey(let m): return "Invalid master key: \(m)"
        case .invalidEnvelope(let m): return "Invalid encrypted envelope: \(m)"
        case .decryptionFailed(let m): return "AES-256-GCM decryption failed: \(m)"
        }
    }
}

public struct SecureAccountCrypto: Sendable {
    public let masterKeyData: Data

    public init(masterKeyData: Data) throws {
        guard masterKeyData.count == 32 else {
            throw SecureCryptoError.invalidMasterKey("Expected 32 bytes, got \(masterKeyData.count)")
        }
        self.masterKeyData = masterKeyData
    }

    /// Load existing key or atomically create a fresh 32-byte key protected by `flock` + `0o600`.
    public static func loadOrCreate(paths: DataPaths) throws -> SecureAccountCrypto {
        try paths.ensureDirectoriesExist()
        return try AtomicFileIO.withFileLock(paths.masterKeyLockFile) {
            try AtomicFileIO.ensureNotSymlink(paths.masterKeyFile)
            if FileManager.default.fileExists(atPath: paths.masterKeyFile.path) {
                return try loadReadOnly(keyURL: paths.masterKeyFile)
            }
            var bytes = [UInt8](repeating: 0, count: 32)
            let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
            let keyData: Data
            if status == errSecSuccess {
                keyData = Data(bytes)
            } else {
                let sym = SymmetricKey(size: .bits256)
                keyData = sym.withUnsafeBytes { Data($0) }
            }
            let encoded = Data((keyData.base64EncodedString() + "\n").utf8)
            try AtomicFileIO.writeAtomic(encoded, to: paths.masterKeyFile, permissions: 0o600, keepBackup: false)
            return try SecureAccountCrypto(masterKeyData: keyData)
        }
    }

    /// Strict read-only loader (never implicitly creates a new key). Used for recovery & `~/.cockpit_tools` import.
    public static func loadReadOnly(keyURL: URL) throws -> SecureAccountCrypto {
        try AtomicFileIO.ensureNotSymlink(keyURL)
        guard FileManager.default.fileExists(atPath: keyURL.path) else {
            throw SecureCryptoError.missingMasterKey(keyURL.path)
        }
        let raw = try String(contentsOf: keyURL, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        guard let decoded = Data(base64Encoded: raw), decoded.count == 32 else {
            throw SecureCryptoError.invalidMasterKey("Key file at \(keyURL.path) is not valid 32-byte Base64")
        }
        return try SecureAccountCrypto(masterKeyData: decoded)
    }

    public func seal(
        plaintext: Data,
        kind: String,
        keyId: String = SecureAccountEnvelope.defaultKeyId,
        now: Int64 = Int64(Date().timeIntervalSince1970)
    ) throws -> SecureAccountEnvelope {
        let key = SymmetricKey(data: masterKeyData)
        let nonce = AES.GCM.Nonce()
        let sealed = try AES.GCM.seal(plaintext, using: key, nonce: nonce)
        var combined = Data(capacity: sealed.ciphertext.count + sealed.tag.count)
        combined.append(sealed.ciphertext)
        combined.append(sealed.tag)
        return SecureAccountEnvelope(
            version: SecureAccountEnvelope.currentVersion,
            kind: kind,
            algorithm: SecureAccountEnvelope.algorithmName,
            keyId: keyId,
            nonce: Data(nonce).base64EncodedString(),
            ciphertext: combined.base64EncodedString(),
            encryptedAt: now
        )
    }

    public func open(_ envelope: SecureAccountEnvelope, expectedKind: String? = nil) throws -> Data {
        guard envelope.version == SecureAccountEnvelope.currentVersion else {
            throw SecureCryptoError.invalidEnvelope("Unsupported version \(envelope.version)")
        }
        guard envelope.algorithm == SecureAccountEnvelope.algorithmName else {
            throw SecureCryptoError.invalidEnvelope("Unsupported algorithm \(envelope.algorithm)")
        }
        if let expectedKind, envelope.kind != expectedKind {
            throw SecureCryptoError.invalidEnvelope("Kind mismatch: expected \(expectedKind), got \(envelope.kind)")
        }
        guard let nonceBytes = Data(base64Encoded: envelope.nonce), nonceBytes.count == 12 else {
            throw SecureCryptoError.invalidEnvelope("Invalid 12-byte nonce")
        }
        guard let combined = Data(base64Encoded: envelope.ciphertext), combined.count >= 16 else {
            throw SecureCryptoError.invalidEnvelope("Invalid ciphertext payload")
        }
        let ct = combined.prefix(combined.count - 16)
        let tag = combined.suffix(16)
        do {
            let key = SymmetricKey(data: masterKeyData)
            let nonce = try AES.GCM.Nonce(data: nonceBytes)
            let box = try AES.GCM.SealedBox(nonce: nonce, ciphertext: ct, tag: tag)
            return try AES.GCM.open(box, using: key)
        } catch {
            throw SecureCryptoError.decryptionFailed(error.localizedDescription)
        }
    }

    public func sealJSON<T: Encodable>(_ value: T, kind: String, now: Int64 = Int64(Date().timeIntervalSince1970)) throws -> Data {
        let plaintext = try JSONEncoder.compactSorted.encode(value)
        let envelope = try seal(plaintext: plaintext, kind: kind, now: now)
        return try JSONEncoder.prettySorted.encode(envelope)
    }

    /// Reads 3 generations of account file formats:
    /// 1. `SecureAccountEnvelope` whole-file AES-256-GCM
    /// 2. Legacy plaintext JSON with optional `token_encrypted` (when `legacyTokenKey` is provided)
    /// 3. Plaintext JSON
    /// Returns decoded payload + whether file should be asynchronously rotated/re-encrypted.
    public func openPayload(
        rawData: Data,
        expectedKind: String,
        legacyTokenCrypto: SecureAccountCrypto? = nil,
        now: Int64 = Int64(Date().timeIntervalSince1970)
    ) throws -> (plaintext: Data, needsRewrite: Bool) {
        if let envelope = try? JSONDecoder().decode(SecureAccountEnvelope.self, from: rawData),
           envelope.algorithm == SecureAccountEnvelope.algorithmName,
           envelope.version == SecureAccountEnvelope.currentVersion {
            let pt = try open(envelope, expectedKind: expectedKind)
            return (pt, envelope.needsRotation(now: now))
        }

        // Check legacy token-only encrypted JSON
        if var dict = (try? JSONSerialization.jsonObject(with: rawData)) as? [String: Any] {
            if let tokenEncObj = dict["token_encrypted"] as? [String: Any],
               let legacyCrypto = legacyTokenCrypto ?? Optional(self) {
                let tokenEnvData = try JSONSerialization.data(withJSONObject: tokenEncObj)
                if let env = try? JSONDecoder().decode(SecureAccountEnvelope.self, from: tokenEnvData),
                   let tokenPlain = try? legacyCrypto.open(env),
                   let tokenJSON = try? JSONSerialization.jsonObject(with: tokenPlain) {
                    dict["token"] = tokenJSON
                    dict.removeValue(forKey: "token_encrypted")
                    let normalized = try JSONSerialization.data(withJSONObject: dict)
                    return (normalized, true)
                }
            }
            return (rawData, true)
        }

        throw SecureCryptoError.invalidEnvelope("Unrecognized file format")
    }
}
