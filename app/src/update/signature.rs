//! Whether a release's checksum list is the one its maker signed.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};

/// The public half of the release key (Ed25519, SPKI DER, base64). The private
/// half is kept away from GitHub. PlayBot checks the same signature.
const KEY: &str = "MCowBQYDK2VwAyEAjdeVOxPuvuHw0cXXLOwiISWGoinrC7nf4lOIyrhMzt4=";

pub(super) fn release_key() -> Option<VerifyingKey> {
    // The raw key is the end of the DER.
    VerifyingKey::from_bytes(STANDARD.decode(KEY).ok()?.last_chunk()?).ok()
}

/// What the signature covers. The tag is part of it, so that a list only counts for its own release.
fn signed(tag: &str, sums: &[u8]) -> Vec<u8> {
    [format!("Cameo Craft {tag}\n").as_bytes(), sums].concat()
}

/// The text of `sums` when `signature`, as in SHA256SUMS.txt.sig, is `key`'s for this list in release `tag`.
pub(super) fn confirmed<'a>(tag: &str, sums: &'a [u8], signature: &[u8], key: &VerifyingKey) -> Option<&'a str> {
    let signature = STANDARD.decode(signature.trim_ascii()).ok()?;
    key.verify_strict(&signed(tag, sums), &Signature::from_slice(&signature).ok()?).ok()?;
    str::from_utf8(sums).ok()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use ed25519_dalek::{Signer as _, SigningKey};

    /// The files of the real 0.7.0 release.
    pub const SUMS: &[u8] = include_bytes!("testdata/SHA256SUMS.txt");
    pub const SIGNATURE: &[u8] = include_bytes!("testdata/SHA256SUMS.txt.sig");

    /// A key made for the tests.
    pub fn test_key() -> SigningKey { SigningKey::from_bytes(&[7; 32]) }

    pub fn sign(key: &SigningKey, tag: &str, sums: &[u8]) -> Vec<u8> {
        format!("{}\n", STANDARD.encode(key.sign(&signed(tag, sums)).to_bytes())).into_bytes()
    }

    #[test]
    fn the_real_release_is_confirmed() {
        let key = release_key().unwrap();
        assert_eq!(confirmed("v0.7.0", SUMS, SIGNATURE, &key), str::from_utf8(SUMS).ok());
    }

    #[test]
    fn any_other_tag_list_or_key_is_not() {
        let key = release_key().unwrap();
        for tag in ["v0.7.1", "v0.6.0", "0.7.0", "V0.7.0", "v0.7.0\n", ""] {
            assert_eq!(confirmed(tag, SUMS, SIGNATURE, &key), None, "{tag:?}");
        }
        let text = str::from_utf8(SUMS).unwrap();
        for list in [text.replacen('9', "8", 1), text.trim_end().into(), text.replace('\n', "\r\n"), format!("{text}\n"), String::new()] {
            assert_eq!(confirmed("v0.7.0", list.as_bytes(), SIGNATURE, &key), None, "{list:?}");
        }
        let other = test_key();
        let signature = sign(&other, "v0.7.0", SUMS);
        assert_eq!(confirmed("v0.7.0", SUMS, &signature, &key), None, "another key's signature");
        assert!(confirmed("v0.7.0", SUMS, &signature, &other.verifying_key()).is_some());
    }

    #[test]
    fn a_malformed_signature_confirms_nothing() {
        let key = release_key().unwrap();
        let text = str::from_utf8(SIGNATURE).unwrap().trim();
        let short = STANDARD.encode(&STANDARD.decode(text).unwrap()[..63]);
        for signature in ["", "\n", "not base64!", "<html>Not Found</html>", &text[..text.len() - 4], &short, &format!("{text}{text}"), &STANDARD.encode([0; 64])] {
            assert_eq!(confirmed("v0.7.0", SUMS, signature.as_bytes(), &key), None, "{signature}");
        }
    }
}
