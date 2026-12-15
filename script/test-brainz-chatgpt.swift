import Foundation
import Security

// Offline test using an ephemeral signing key. No browser, account, or network access.
@main
struct OAuthTests {
  static func main() throws {
    let callbackPath = "/auth/callback?code=example&state=test"
    let registered = try callback(callbackPath + "&client_id=issued", state: "test", prior: nil)
    precondition(registered.1 == "issued")
    let returning = try callback(callbackPath, state: "test", prior: "issued")
    precondition(returning.1 == "issued")
    for suffix in [
      "&state=test", "&error=access_denied", "&client_id=other", "&client_id=x&client_id=x",
    ] {
      precondition((try? callback(callbackPath + suffix, state: "test", prior: "issued")) == nil)
    }
    precondition((try? callback(callbackPath, state: "wrong", prior: "issued")) == nil)
    precondition((try? callback(callbackPath, state: "test", prior: nil)) == nil)
    let params = [kSecAttrKeyType: kSecAttrKeyTypeRSA, kSecAttrKeySizeInBits: 2048] as CFDictionary
    let privateKey = SecKeyCreateRandomKey(params, nil)!
    let publicKey = SecKeyCopyPublicKey(privateKey)!
    let rsa = SecKeyCopyExternalRepresentation(publicKey, nil)! as Data
    // 2048-bit PKCS #1 public key, leading zero on the modulus and exponent 65537.
    precondition(rsa.count == 270)
    let jwk: Object = [
      "kty": "RSA", "kid": "test", "n": encode(rsa.subdata(in: 9..<265)), "e": "AQAB",
    ]
    let keys: Object = ["keys": [jwk]]
    func signed(_ expiry: Double) throws -> String {
      let header = encode(Data(#"{"alg":"RS256","kid":"test"}"#.utf8))
      let payload = try encode(
        JSONSerialization.data(withJSONObject: [
          "iss": issuer, "exp": expiry, "sub": "user", "aud": "issued", "nonce": "test",
        ]))
      let message = header + "." + payload
      let signature =
        SecKeyCreateSignature(
          privateKey, .rsaSignatureMessagePKCS1v15SHA256, Data(message.utf8) as CFData, nil)!
        as Data
      return message + "." + encode(signature)
    }
    let valid = try signed(Date().timeIntervalSince1970 + 60)
    _ = try verify(valid, keys: keys, client: "issued", nonce: "test")
    precondition((try? verify(valid, keys: keys, client: "issued", nonce: "wrong")) == nil)
    precondition((try? verify(valid, keys: keys, client: "other", nonce: "test")) == nil)
    precondition((try? verify(valid + "AA", keys: keys, client: "issued", nonce: "test")) == nil)
    precondition((try? verify(signed(1), keys: keys, client: "issued", nonce: "test")) == nil)
    var profile = Profile()
    var reply: Object = [
      "access_token": "test", "token_type": "bearer", "expires_in": 3600.0,
      "scope": "openid resource.invoke",
    ]
    precondition((try? profile.accept(reply)) == nil)
    reply["scope"] = "resource.invoke " + planScope
    try profile.accept(reply)
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: file) }
    try profile.save(file)
    let attributes = try FileManager.default.attributesOfItem(atPath: file.path)
    precondition(attributes[.posixPermissions] as? Int == 0o600)
    profile.forgetTokens()
    precondition(profile.access == nil && profile.scopes.isEmpty)
    print("Passed callback, signed identity, expiry, scope, permissions and local sign-out checks.")
  }
}
