import CryptoKit
import Foundation

// Standalone test executable. Uses ephemeral software keys solely for exercising
// the envelope's ECDH / HKDF / GCM construction without involving user biometrics.
@main
struct TouchIDTests {
    static func main() throws {
        precondition(touchIDReason(english: false, enrolling: true) == "включить Touch ID для базы паролей")
        precondition(touchIDReason(english: true, enrolling: true) == "enable Touch ID for this vault")
        precondition(touchIDReason(english: false, enrolling: false) == "открыть базу паролей")
        precondition(touchIDReason(english: true, enrolling: false) == "unlock your vault")
        let binding = Data("vault identifier".utf8)
        let password = Data("пароль 🔒".utf8)
        let recipient = P256.KeyAgreement.PrivateKey()
        let ephemeral = P256.KeyAgreement.PrivateKey()
        let sendingSecret = try ephemeral.sharedSecretFromKeyAgreement(with: recipient.publicKey)
        let sendingKey = passwordKey(sendingSecret, binding: binding)
        let ciphertext = try AES.GCM.seal(password, using: sendingKey, authenticating: binding)
        let envelope = PasswordEnvelope(
            version: 1, enclaveKey: Data([1, 2, 3]),
            ephemeralPublicKey: ephemeral.publicKey.x963Representation,
            sealed: ciphertext.combined!
        )
        let encoded = try JSONEncoder().encode(envelope)
        let decoded = try PasswordEnvelope.decode(encoded)
        let (publicKey, sealed) = try decoded.components()
        let receivingSecret = try recipient.sharedSecretFromKeyAgreement(with: publicKey)
        let receivingKey = passwordKey(receivingSecret, binding: binding)
        let plaintext = try AES.GCM.open(sealed, using: receivingKey, authenticating: binding)
        precondition(plaintext == password)

        let alteredBinding = Data("another vault identifier".utf8)
        // Check the AAD independently from HKDF, then check the key derivation.
        precondition((try? AES.GCM.open(sealed, using: receivingKey, authenticating: alteredBinding)) == nil)
        let alteredKey = passwordKey(receivingSecret, binding: alteredBinding)
        precondition((try? AES.GCM.open(sealed, using: alteredKey, authenticating: binding)) == nil)

        var tampered = decoded.sealed
        tampered[tampered.count - 1] ^= 1
        let tamperedBox = try AES.GCM.SealedBox(combined: tampered)
        precondition((try? AES.GCM.open(tamperedBox, using: receivingKey, authenticating: binding)) == nil)
        precondition((try? PasswordEnvelope.decode(Data("invalid".utf8))) == nil)
        let unknownVersion = PasswordEnvelope(
            version: 2, enclaveKey: envelope.enclaveKey,
            ephemeralPublicKey: envelope.ephemeralPublicKey,
            sealed: envelope.sealed
        )
        precondition((try? PasswordEnvelope.decode(JSONEncoder().encode(unknownVersion))) == nil)
        let invalidPublicKey = PasswordEnvelope(
            version: 1, enclaveKey: envelope.enclaveKey,
            ephemeralPublicKey: Data(repeating: 0, count: 65),
            sealed: envelope.sealed
        )
        precondition((try? invalidPublicKey.components()) == nil)
    }
}
