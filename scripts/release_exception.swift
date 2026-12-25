// SPDX-License-Identifier: Apache-2.0
// The maintainer's own yes to a release that the release stop holds
// (docs/RELEASING.md, "The release stop"). Run by scripts/release-exception.sh.
//
//   swift release_exception.swift key KEYFILE           makes the key once, prints the public half (PEM)
//   swift release_exception.swift sign KEYFILE REASON   signs standard input, prints base64
//
// The key lives in this Mac's Secure Enclave and every signature needs Touch ID, a
// watch or the Mac's password. KEYFILE only names it: it works on no other Mac, and
// not without that answer. `sign` with WENLAN_NO_PROMPT=1 never asks, so it must fail.
import CryptoKit
import Foundation
import LocalAuthentication

func fail(_ text: String) -> Never {
    FileHandle.standardError.write(Data((text + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
guard args.count >= 3 else { fail("usage: key KEYFILE | sign KEYFILE REASON") }
guard SecureEnclave.isAvailable else { fail("no Secure Enclave here: run it on the maintainer's Mac, outside an agent's sandbox") }
let file = URL(fileURLWithPath: args[2])
do {
    switch args[1] {
    case "key":
        if !FileManager.default.fileExists(atPath: file.path) {
            guard let access = SecAccessControlCreateWithFlags(
                nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .userPresence], nil)
            else { fail("could not describe the key") }
            let made = try SecureEnclave.P256.Signing.PrivateKey(accessControl: access)
            try made.dataRepresentation.write(to: file, options: .withoutOverwriting)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        }
        let key = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: Data(contentsOf: file))
        print(key.publicKey.pemRepresentation)
    case "sign" where args.count == 4:
        let context = LAContext()
        context.localizedReason = args[3]
        context.interactionNotAllowed = ProcessInfo.processInfo.environment["WENLAN_NO_PROMPT"] == "1"
        let key = try SecureEnclave.P256.Signing.PrivateKey(
            dataRepresentation: Data(contentsOf: file), authenticationContext: context)
        let text = FileHandle.standardInput.readDataToEndOfFile()
        print(try key.signature(for: text).derRepresentation.base64EncodedString())
    default:
        fail("usage: key KEYFILE | sign KEYFILE REASON")
    }
} catch {
    fail("\(error)")
}
