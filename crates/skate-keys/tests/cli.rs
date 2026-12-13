//! `skate keys`: what it prints is what `@skate.crypto` reads. Reading
//! a key back is the conformance cases' job (`corpus/features/crypto`,
//! `crypto_signatures`); these check the program's own output.

use std::process::Command;

fn keys(kind: &str) -> (String, String, bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-keys"))
        .arg(kind)
        .output()
        .expect("skate-keys runs");
    (
        String::from_utf8(output.stdout).expect("text"),
        String::from_utf8(output.stderr).expect("text"),
        output.status.success(),
    )
}

#[test]
fn an_encryption_key_is_32_bytes_of_base64() {
    let (out, _, ok) = keys("encryption");
    assert!(ok);
    let key = out.trim_end();
    // 32 bytes are 44 base64 characters, the last one padding.
    assert_eq!(key.len(), 44, "{key}");
    assert!(key.ends_with('=') && !key.ends_with("=="), "{key}");
    // Two runs give two keys.
    assert_ne!(keys("encryption").0, out);
}

#[test]
fn a_signing_key_is_a_private_then_a_public_pem() {
    let (out, err, ok) = keys("signing");
    assert!(ok);
    let private = out
        .find("-----BEGIN PRIVATE KEY-----")
        .expect("a private key");
    let public = out
        .find("-----BEGIN PUBLIC KEY-----")
        .expect("a public key");
    assert!(private < public, "the private key comes first:\n{out}");
    assert!(out.ends_with("-----END PUBLIC KEY-----\n"), "{out}");
    assert!(err.contains("keep it secret"), "{err}");
}

#[test]
fn a_kind_is_required() {
    let (_, err, ok) = keys("");
    assert!(!ok);
    assert!(
        err.contains("encryption") && err.contains("signing"),
        "{err}"
    );
}

// describes: "tools/keys"
#[test]
fn json_is_refused_rather_than_ignored() {
    for kind in ["encryption", "signing"] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-keys"))
            .args([kind, "--format", "json"])
            .output()
            .expect("skate-keys runs");
        let (out, err) = (
            String::from_utf8(output.stdout).expect("text"),
            String::from_utf8(output.stderr).expect("text"),
        );
        // A usage error, and no key made: a script asking for JSON never
        // gets a PEM it would have to tell from a JSON document.
        assert_eq!(output.status.code(), Some(2), "{kind}: {err}");
        assert_eq!(out, "", "{kind}");
        assert_eq!(
            err,
            "error: `skate keys` prints a key as text and has no JSON form: leave out `--format json`\n",
            "{kind}"
        );
    }
}
