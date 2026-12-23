import CryptoKit
import Darwin
import Foundation
import LocalAuthentication
import Security

// Keep in sync with the Rust FFI status codes.
enum TouchIDError: Int32, Error {
    case unavailable = 1
    case cancelled = 2
    case invalidated = 3
    case failed = 4
}

func touchIDReason(english: Bool, enrolling: Bool) -> String {
    if english { return enrolling ? "enable Touch ID for this vault" : "unlock your vault" }
    return enrolling ? "включить Touch ID для базы паролей" : "открыть базу паролей"
}

private final class AuthenticationState: @unchecked Sendable {
    private let lock = NSLock()
    private var context: LAContext?
    private var cancelled = false

    private var english = false

    func reason(enrolling: Bool) -> String {
        lock.lock()
        defer { lock.unlock() }
        return touchIDReason(english: english, enrolling: enrolling)
    }

    func prepare(english: Bool) {
        lock.lock()
        self.english = english
        cancelled = false
        lock.unlock()
    }

    func install(_ fresh: LAContext) throws {
        lock.lock()
        defer { lock.unlock() }
        guard !cancelled else { throw TouchIDError.cancelled }
        guard context == nil else { throw TouchIDError.failed }
        context = fresh
    }

    func checkCancellation() throws {
        lock.lock()
        defer { lock.unlock() }
        if cancelled { throw TouchIDError.cancelled }
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let active = context
        context = nil
        lock.unlock()
        active?.invalidate()
    }

    func finish(_ finished: LAContext) {
        lock.lock()
        let ownsContext = context === finished
        if ownsContext { context = nil }
        lock.unlock()
        if ownsContext { finished.invalidate() }
    }
}

private let authentication = AuthenticationState()

private func status(_ error: Error, usingStoredKey: Bool = false) -> TouchIDError {
    if let error = error as? TouchIDError { return error }
    let nsError = error as NSError
    if nsError.domain == LAError.errorDomain {
        switch nsError.code {
        case LAError.userCancel.rawValue, LAError.appCancel.rawValue,
             LAError.systemCancel.rawValue, LAError.userFallback.rawValue,
             LAError.invalidContext.rawValue:
            return .cancelled
        case LAError.biometryNotAvailable.rawValue, LAError.biometryNotEnrolled.rawValue,
             LAError.biometryLockout.rawValue, LAError.passcodeNotSet.rawValue:
            return .unavailable
        case LAError.authenticationFailed.rawValue:
            return usingStoredKey ? .invalidated : .failed
        default:
            // These macOS errors were introduced in 11.2.
            if #available(macOS 11.2, *),
               nsError.code == LAError.biometryNotPaired.rawValue ||
               nsError.code == LAError.biometryDisconnected.rawValue {
                return .unavailable
            }
            return .failed
        }
    }
    if let underlying = nsError.userInfo[NSUnderlyingErrorKey] as? Error {
        let reason = status(underlying, usingStoredKey: usingStoredKey)
        if reason != .failed { return reason }
    }
    if nsError.domain == NSOSStatusErrorDomain {
        switch OSStatus(truncatingIfNeeded: nsError.code) {
        case errSecUserCanceled: return .cancelled
        case errSecNotAvailable: return .unavailable
        case errSecItemNotFound, errSecInvalidItemRef, errSecInvalidKeyRef,
             errSecDecode, errSecParam, errSecAuthFailed:
            if usingStoredKey { return .invalidated }
        default: break
        }
    }
    return .failed
}

private func checkAvailability(_ context: LAContext) throws {
    guard SecureEnclave.isAvailable else { throw TouchIDError.unavailable }
    var error: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error),
          context.biometryType == .touchID else {
        throw error.map { status($0) } ?? TouchIDError.unavailable
    }
}

private final class PolicyEvaluation: @unchecked Sendable {
    private let completed = DispatchSemaphore(value: 0)
    private var result: Result<Void, TouchIDError> = .failure(.failed)

    func complete(success: Bool, error: Error?) {
        result = success ? .success(()) : .failure(error.map { status($0) } ?? .failed)
        completed.signal()
    }

    func wait() throws {
        completed.wait()
        try result.get()
    }
}

private func withAuthenticatedContext<T>(
    reason: String, _ operation: (LAContext) throws -> T
) throws -> T {
    let context = LAContext()
    context.localizedFallbackTitle = ""
    context.localizedReason = reason
    context.touchIDAuthenticationAllowableReuseDuration = 0
    try authentication.install(context)
    defer { authentication.finish(context) }
    try checkAvailability(context)

    let evaluation = PolicyEvaluation()
    context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason) {
        success, error in evaluation.complete(success: success, error: error)
    }
    try evaluation.wait()
    try authentication.checkCancellation()

    // Secure Enclave operations share this authenticated context. Prevent any additional
    // authentication UI, including fallback to a system password.
    context.interactionNotAllowed = true
    let result = try operation(context)
    try authentication.checkCancellation()
    return result
}

// CryptoKit's dataRepresentation contains the hardware-wrapped Secure Enclave key.
// The JSON envelope contains no plaintext password or exportable private key.
struct PasswordEnvelope: Codable {
    let version: Int
    let enclaveKey: Data
    let ephemeralPublicKey: Data
    let sealed: Data

    static func decode(_ data: Data) throws -> PasswordEnvelope {
        guard let envelope = try? JSONDecoder().decode(Self.self, from: data),
              envelope.version == 1, !envelope.enclaveKey.isEmpty,
              envelope.ephemeralPublicKey.count == 65, envelope.sealed.count >= 28 else {
            throw TouchIDError.invalidated
        }
        return envelope
    }

    func components() throws -> (P256.KeyAgreement.PublicKey, AES.GCM.SealedBox) {
        do {
            return (
                try P256.KeyAgreement.PublicKey(x963Representation: ephemeralPublicKey),
                try AES.GCM.SealedBox(combined: sealed)
            )
        } catch {
            throw TouchIDError.invalidated
        }
    }
}

func passwordKey(_ secret: SharedSecret, binding: Data) -> SymmetricKey {
    secret.hkdfDerivedSymmetricKey(
        using: SHA256.self,
        salt: Data("dev.passmanager.touch-id.v1".utf8),
        sharedInfo: binding,
        outputByteCount: 32
    )
}

private func wipe(_ data: inout Data) {
    data.withUnsafeMutableBytes { buffer in
        if let address = buffer.baseAddress, !buffer.isEmpty {
            // memset_s cannot be optimized away, including with short inline Data values.
            _ = memset_s(address, buffer.count, 0, buffer.count)
        }
    }
}

@_cdecl("pm_touch_id_prepare")
public func pmTouchIDPrepare(_ english: Int32) {
    authentication.prepare(english: english == 1)
}

@_cdecl("pm_touch_id_cancel")
public func pmTouchIDCancel() {
    authentication.cancel()
}

@_cdecl("pm_touch_id_available")
public func pmTouchIDAvailable() -> Int32 {
    autoreleasepool {
        let context = LAContext()
        defer { context.invalidate() }
        context.interactionNotAllowed = true
        do {
            try checkAvailability(context)
            return 0
        } catch {
            return status(error).rawValue
        }
    }
}

@_cdecl("pm_touch_id_seal")
public func pmTouchIDSeal(
    bindingBytes: UnsafeRawPointer, bindingCount: Int,
    passwordBytes: UnsafeRawPointer, passwordCount: Int,
    output: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>, outputCount: UnsafeMutablePointer<Int>
) -> Int32 {
    autoreleasepool {
        do {
            try authentication.checkCancellation()
            let binding = Data(bytes: bindingBytes, count: bindingCount)
            let envelope = try withAuthenticatedContext(reason: authentication.reason(enrolling: true)) { context in
                var controlError: Unmanaged<CFError>?
                guard let control = SecAccessControlCreateWithFlags(
                    nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                    [.biometryCurrentSet, .privateKeyUsage], &controlError
                ) else {
                    if let controlError = controlError { throw controlError.takeRetainedValue() }
                    throw TouchIDError.failed
                }
                let enclave = try SecureEnclave.P256.KeyAgreement.PrivateKey(
                    accessControl: control, authenticationContext: context
                )
                let ephemeralPublicKey = P256.KeyAgreement.PrivateKey().publicKey
                // Exercise the protected key immediately, before enabling unlock. The ephemeral
                // private key is temporary and only its public point is persisted.
                let secret = try enclave.sharedSecretFromKeyAgreement(with: ephemeralPublicKey)
                let key = passwordKey(secret, binding: binding)
                var password = Data(bytes: passwordBytes, count: passwordCount)
                defer { wipe(&password) }
                let box = try AES.GCM.seal(password, using: key, authenticating: binding)
                guard let combined = box.combined else { throw TouchIDError.failed }
                return PasswordEnvelope(
                    version: 1, enclaveKey: enclave.dataRepresentation,
                    ephemeralPublicKey: ephemeralPublicKey.x963Representation,
                    sealed: combined
                )
            }
            let encoded = try JSONEncoder().encode(envelope)
            let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: encoded.count)
            encoded.copyBytes(to: buffer, count: encoded.count)
            output.pointee = buffer
            outputCount.pointee = encoded.count
            return 0
        } catch {
            return status(error).rawValue
        }
    }
}

@_cdecl("pm_touch_id_free_sealed")
public func pmTouchIDFreeSealed(_ buffer: UnsafeMutablePointer<UInt8>) {
    buffer.deallocate()
}

@_cdecl("pm_touch_id_open")
public func pmTouchIDOpen(
    bindingBytes: UnsafeRawPointer, bindingCount: Int,
    blobBytes: UnsafeRawPointer, blobCount: Int,
    output: UnsafeMutablePointer<UInt8>, outputCapacity: Int, outputCount: UnsafeMutablePointer<Int>
) -> Int32 {
    autoreleasepool {
        do {
            try authentication.checkCancellation()
            let binding = Data(bytes: bindingBytes, count: bindingCount)
            let envelope = try PasswordEnvelope.decode(Data(bytes: blobBytes, count: blobCount))
            let (ephemeral, box) = try envelope.components()
            try withAuthenticatedContext(reason: authentication.reason(enrolling: false)) { context in
                let enclave: SecureEnclave.P256.KeyAgreement.PrivateKey
                do {
                    enclave = try SecureEnclave.P256.KeyAgreement.PrivateKey(
                        dataRepresentation: envelope.enclaveKey, authenticationContext: context
                    )
                } catch {
                    let reason = status(error, usingStoredKey: true)
                    throw reason == .failed ? TouchIDError.invalidated : reason
                }
                let secret: SharedSecret
                do {
                    secret = try enclave.sharedSecretFromKeyAgreement(with: ephemeral)
                } catch {
                    throw status(error, usingStoredKey: true)
                }
                let key = passwordKey(secret, binding: binding)
                var password: Data
                do {
                    password = try AES.GCM.open(box, using: key, authenticating: binding)
                } catch {
                    throw TouchIDError.invalidated
                }
                defer { wipe(&password) }
                guard outputCapacity >= password.count else { throw TouchIDError.failed }
                try authentication.checkCancellation()
                password.copyBytes(to: output, count: password.count)
                outputCount.pointee = password.count
            }
            return 0
        } catch {
            return status(error).rawValue
        }
    }
}
