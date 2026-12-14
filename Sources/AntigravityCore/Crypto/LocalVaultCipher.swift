import CryptoKit
import Foundation

/// Subkey derivation & identity fingerprinting for `mfa_vault.sqlite` (matches `cockpit-tools` `LocalVaultCipher`).
public struct LocalVaultCipher: Sendable {
    private let masterKeyData: Data

    public init(masterKeyData: Data) throws {
        guard masterKeyData.count == 32 else {
            throw SecureCryptoError.invalidMasterKey("Expected 32-byte master key")
        }
        self.masterKeyData = masterKeyData
    }

    public init(crypto: SecureAccountCrypto) {
        self.masterKeyData = crypto.masterKeyData
    }

    private func derivedSubkeyData(kind: String) -> Data {
        var input = Data("cockpit-local-vault-encryption:".utf8)
        input.append(Data(kind.utf8))
        let mac = HMAC<SHA256>.authenticationCode(for: input, using: SymmetricKey(data: masterKeyData))
        return Data(mac)
    }

    public func identityBlob(kind: String, secretIdentity: String) -> Data {
        var input = Data(kind.utf8)
        input.append(Data(secretIdentity.utf8))
        let mac = HMAC<SHA256>.authenticationCode(for: input, using: SymmetricKey(data: masterKeyData))
        return Data(mac)
    }

    public func seal<T: Encodable>(_ value: T, kind: String, now: Int64 = Int64(Date().timeIntervalSince1970)) throws -> String {
        let subCrypto = try SecureAccountCrypto(masterKeyData: derivedSubkeyData(kind: kind))
        let data = try subCrypto.sealJSON(value, kind: kind, now: now)
        return String(decoding: data, as: UTF8.self)
    }

    public func open<T: Decodable>(_ type: T.Type, ciphertextJSON: String, kind: String) throws -> T {
        let subCrypto = try SecureAccountCrypto(masterKeyData: derivedSubkeyData(kind: kind))
        let env = try JSONDecoder().decode(SecureAccountEnvelope.self, from: Data(ciphertextJSON.utf8))
        let plain = try subCrypto.open(env, expectedKind: kind)
        return try JSONDecoder().decode(T.self, from: plain)
    }
}
