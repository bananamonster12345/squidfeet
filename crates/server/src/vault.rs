//! Encrypts the secrets of credentials, and removes them from everything that is stored.
//!
//! Each secret has its own random key, and that key is encrypted with the master key, which lives in a file
//! outside the database. Both layers use AES-256-GCM, which also detects changes. The context of a secret,
//! such as its hosts, is bound to it: whoever edits the database cannot point a secret at another host.

use std::{fs, path::Path, sync::Arc};

use anyhow::{Context, ensure};
use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey},
    digest,
};
use base64::{
    Engine,
    prelude::{BASE64_STANDARD_NO_PAD, BASE64_URL_SAFE_NO_PAD},
};
use serde_json::{Map, Value};

pub const HIDDEN: &str = "[hidden]";

#[derive(Clone)]
pub struct Vault(Arc<Master>);

struct Master {
    key: RandomizedNonceKey,
    id: Vec<u8>,
}

pub struct Sealed {
    pub secret: Vec<u8>,
    pub wrapped_key: Vec<u8>,
}

fn cipher(key: &[u8]) -> anyhow::Result<RandomizedNonceKey> {
    RandomizedNonceKey::new(&AES_256_GCM, key).context("a key must have 32 bytes")
}

/// The random nonce comes first in the result.
fn encrypt(key: &RandomizedNonceKey, context: &[u8], plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut data = plain.to_vec();
    let nonce = key.seal_in_place_append_tag(Aad::from(context), &mut data)?;
    Ok([nonce.as_ref().as_slice(), &data].concat())
}

fn decrypt(key: &RandomizedNonceKey, context: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let (nonce, data) = sealed.split_at_checked(NONCE_LEN)?;
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let mut data = data.to_vec();
    let plain = key.open_in_place(nonce, Aad::from(context), &mut data).ok()?;
    Some(plain.to_vec())
}

impl Vault {
    pub fn from_file(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("cannot read the master key {}", path.display()))?;
        Self::from_hex(text.trim()).context("the master key is not valid")
    }

    pub fn from_hex(text: &str) -> anyhow::Result<Self> {
        ensure!(
            text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()),
            "it must have 64 hexadecimal digits"
        );
        let bytes = (0..64)
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()?;
        let id = digest::digest(
            &digest::SHA256,
            &[b"squidfeet master key id", &bytes[..]].concat(),
        );
        Ok(Self(Arc::new(Master {
            key: cipher(&bytes)?,
            id: id.as_ref()[..8].to_vec(),
        })))
    }

    /// Names the master key without revealing it.
    pub fn id(&self) -> &[u8] {
        &self.0.id
    }

    pub fn seal(&self, context: &[u8], secret: &str) -> anyhow::Result<Sealed> {
        let own = rand::random::<[u8; 32]>();
        Ok(Sealed {
            secret: encrypt(&cipher(&own)?, context, secret.as_bytes())?,
            wrapped_key: encrypt(&self.0.key, context, &own)?,
        })
    }

    /// Returns nothing if anything was changed, or if another master key was used.
    pub fn open(&self, context: &[u8], sealed: &Sealed) -> Option<String> {
        let own = decrypt(&self.0.key, context, &sealed.wrapped_key)?;
        String::from_utf8(decrypt(&cipher(&own).ok()?, context, &sealed.secret)?).ok()
    }
}

/// Finds secrets in data that comes back from a service, also in the usual encodings.
pub struct Redactor {
    /// Matched character by character, since a service may encode only some of them.
    secrets: Vec<String>,
    /// Matched as they are, the longest first, or a part of a longer form would remain.
    forms: Vec<String>,
}

impl Redactor {
    pub fn new(secrets: &[&str]) -> Self {
        let mut forms: Vec<String> = secrets
            .iter()
            .flat_map(|secret| {
                [
                    (*secret).to_owned(),
                    // Without padding, so that both variants are found.
                    BASE64_STANDARD_NO_PAD.encode(secret),
                    BASE64_URL_SAFE_NO_PAD.encode(secret),
                    secret.bytes().map(|b| format!("{b:02x}")).collect(),
                ]
            })
            .collect();
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        Self {
            secrets: secrets.iter().map(|&s| s.to_owned()).collect(),
            forms,
        }
    }

    pub fn text(&self, text: &str) -> String {
        let text = self
            .forms
            .iter()
            .fold(text.to_owned(), |text, form| text.replace(form, HIDDEN));
        self.secrets
            .iter()
            .fold(text, |text, secret| hide_escaped(&text, secret.as_bytes()))
    }

    pub fn value(&self, value: Value) -> Value {
        match value {
            Value::String(text) => self.text(&text).into(),
            Value::Array(items) => items.into_iter().map(|v| self.value(v)).collect(),
            Value::Object(fields) => fields
                .into_iter()
                .map(|(k, v)| (self.text(&k), self.value(v)))
                .collect::<Map<_, _>>()
                .into(),
            // A secret can consist of digits only.
            Value::Number(n) if self.secrets.contains(&n.to_string()) => HIDDEN.into(),
            other => other,
        }
    }
}

fn hide_escaped(text: &str, secret: &[u8]) -> String {
    let mut result = String::with_capacity(text.len());
    let (mut copied, mut at) = (0, 0);
    while at < text.len() {
        // A match starts and ends with a whole character, because the secret does.
        match escaped_length(&text.as_bytes()[at..], secret) {
            Some(length) => {
                result += &text[copied..at];
                result += HIDDEN;
                at += length;
                copied = at;
            }
            None => at += 1,
        }
    }
    result + &text[copied..]
}

/// The length of the secret at the start of the text, where each byte may be escaped as in an address or in JSON.
fn escaped_length(text: &[u8], secret: &[u8]) -> Option<usize> {
    let hex = |digits: &[u8]| u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok();
    let mut at = 0;
    for &byte in secret {
        let rest = &text[at..];
        at += match rest {
            [b'%', a, b, ..] if hex(&[*a, *b]) == Some(byte.into()) => 3,
            [b'\\', b'u', digits @ ..] if digits.get(..4).and_then(hex) == Some(byte.into()) => 6,
            [b'\\', next, ..] if *next == byte => 2,
            [b'+', ..] if byte == b' ' => 1,
            [next, ..] if *next == byte => 1,
            _ => return None,
        };
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_right_key_and_context_open_a_secret() {
        let vault = Vault::from_hex(&"ab".repeat(32)).unwrap();
        let sealed = vault.seal(b"api.example.com", "canary").unwrap();
        assert_eq!(vault.open(b"api.example.com", &sealed).as_deref(), Some("canary"));
        assert_eq!(vault.open(b"evil.example", &sealed), None);
        let other = Vault::from_hex(&"cd".repeat(32)).unwrap();
        assert_ne!(vault.id(), other.id());
        assert_eq!(other.open(b"api.example.com", &sealed), None);
        for i in 0..sealed.secret.len() {
            let mut secret = sealed.secret.clone();
            secret[i] ^= 1;
            let changed = Sealed {
                secret,
                wrapped_key: sealed.wrapped_key.clone(),
            };
            assert_eq!(vault.open(b"api.example.com", &changed), None);
        }
        let empty = Sealed {
            secret: vec![],
            wrapped_key: vec![],
        };
        assert_eq!(vault.open(b"", &empty), None);
        for bad in ["", "ab", &"zz".repeat(32), &"é".repeat(32)] {
            assert!(Vault::from_hex(bad).is_err());
        }
    }

    #[test]
    fn a_secret_is_hidden_in_each_usual_form() {
        let secret = "p\"a/s+s w=ö";
        let redactor = Redactor::new(&[secret, "1234567"]);
        let forms = [
            secret.to_owned(),
            json!(secret).to_string(),
            "p%22a%2Fs%2Bs+w%3D%C3%B6".into(),
            "p%22a%2fs%2Bs%20w%3D%C3%B6".into(),
            // Only what an address needs.
            "p%22a/s+s%20w=ö".into(),
            "p\\u0022a\\/s\\u002bs w=ö".into(),
            base64::prelude::BASE64_STANDARD.encode(secret),
            base64::prelude::BASE64_URL_SAFE.encode(secret),
            "702261".to_owned() + "2f732b7320773dc3b6",
        ];
        for form in forms {
            let hidden = redactor.text(&format!("a {form} b"));
            assert!(hidden.contains(HIDDEN), "{form}: {hidden}");
            assert!(hidden.len() <= HIDDEN.len() + 8, "{form}: {hidden}");
        }
        let value = redactor.value(json!({ secret: [secret, 1234567, 5] }));
        assert_eq!(value, json!({ HIDDEN: [HIDDEN, HIDDEN, 5] }));
    }
}
