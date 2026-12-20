//! Device tokens (docs/PLAN.md 6.1). A device sends `Authorization: Bearer
//! <token>`; the relay keeps only each token's SHA-256 hash, from
//! `RELAY_TOKEN_SHA256`, and compares hashes in constant time. Revoking a
//! device means removing its entry.

use std::fmt;

use sha2::{Digest, Sha256};

/// Random bytes in a token. The token is their hex spelling, 64 characters.
pub const TOKEN_BYTES: usize = 32;

/// The longest bearer token looked at; anything longer is refused unhashed.
const MAX_TOKEN_LEN: usize = 256;

/// Compares two byte strings in time that depends only on their lengths.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    // Keeps the optimiser from turning the loop into an early exit.
    std::hint::black_box(diff) == 0
}

/// SHA-256 of the token's text.
pub fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    s
}

/// 64 hex digits (either case) as 32 bytes.
fn unhex32(s: &str) -> Option<[u8; 32]> {
    fn nibble(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, [hi, lo]) in out.iter_mut().zip(pairs) {
        *slot = (nibble(*hi)? << 4) | nibble(*lo)?;
    }
    Some(out)
}

/// A label names a device in `RELAY_TOKEN_SHA256` and in the logs: 1 to 32
/// letters, digits, `.`, `_` or `-`.
pub fn is_label(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The configured devices.
#[derive(Clone, Default)]
pub struct TokenSet {
    entries: Vec<Entry>,
}

#[derive(Clone)]
struct Entry {
    label: String,
    hash: [u8; 32],
}

/// The device a request's token belongs to. Safe to log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Its place in `RELAY_TOKEN_SHA256`, from 0.
    pub index: usize,
    /// Its label, or `#<index>` for an entry without one.
    pub label: String,
}

/// Why `RELAY_TOKEN_SHA256` can't be read. Entries are counted from 1.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TokenSetError {
    #[error("entry {0} is not 64 hex digits, optionally after a label and a colon (label:hash)")]
    Hash(usize),
    #[error("entry {0} has a bad label: use 1 to 32 letters, digits, '.', '_' or '-'")]
    Label(usize),
}

impl TokenSet {
    /// Reads entries separated by commas or white space. Each is a hex
    /// SHA-256 hash, optionally after a label and a colon:
    /// `owner-phone:9f86d0…,0a1b2c…`.
    pub fn parse(text: &str) -> Result<Self, TokenSetError> {
        let mut entries = Vec::new();
        for (i, item) in text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .enumerate()
        {
            let n = i + 1;
            let (label, hash) = match item.split_once(':') {
                Some((label, hash)) => {
                    if !is_label(label) {
                        return Err(TokenSetError::Label(n));
                    }
                    (label.to_owned(), hash)
                }
                None => (format!("#{i}"), item),
            };
            let hash = unhex32(hash).ok_or(TokenSetError::Hash(n))?;
            entries.push(Entry { label, hash });
        }
        Ok(Self { entries })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The device whose hash matches the token's. Every entry is compared,
    /// match or not, each in constant time.
    pub fn check(&self, token: &str) -> Option<Device> {
        if token.is_empty() || token.len() > MAX_TOKEN_LEN {
            return None;
        }
        let presented = hash_token(token);
        let mut found = None;
        for (index, entry) in self.entries.iter().enumerate() {
            if ct_eq(&presented, &entry.hash) && found.is_none() {
                found = Some(index);
            }
        }
        let index = found?;
        let label = self.entries.get(index)?.label.clone();
        Some(Device { index, label })
    }
}

impl fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.entries.iter().map(|e| &e.label))
            .finish()
    }
}

/// The token in an `Authorization` header value: `Bearer <token>`, the
/// scheme in any case.
pub fn bearer(header: &str) -> Option<&str> {
    let (scheme, token) = header.trim().split_once(' ')?;
    let token = token.trim_start();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() && !token.contains(' '))
        .then_some(token)
}

/// A new device token and the entry that admits it.
pub struct Minted {
    pub label: String,
    /// Shown once, then only the device has it.
    pub token: String,
    /// `<label>:<hex hash>`, for `RELAY_TOKEN_SHA256`.
    pub hash_line: String,
}

impl Minted {
    /// What `pms-relay mint-token` prints.
    pub fn instructions(&self) -> String {
        format!(
            "Device token for {label}. It is shown only this once: enter it in the app's Settings on that device.\n\
             {token}\n\
             \n\
             Add this entry to RELAY_TOKEN_SHA256 on the relay's host (entries are separated by commas):\n\
             {hash_line}\n",
            label = self.label,
            token = self.token,
            hash_line = self.hash_line,
        )
    }
}

/// Why a token could not be made.
#[derive(Debug, thiserror::Error)]
pub enum MintError {
    #[error("bad label {0:?}: use 1 to 32 letters, digits, '.', '_' or '-'")]
    Label(String),
    #[error("the system's random source failed: {0}")]
    Random(String),
}

/// Makes a token from 32 bytes of the system's randomness.
pub fn mint(label: &str) -> Result<Minted, MintError> {
    if !is_label(label) {
        return Err(MintError::Label(label.to_owned()));
    }
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| MintError::Random(e.to_string()))?;
    mint_from(label, &bytes)
}

/// Makes the token whose bytes are `bytes`.
pub fn mint_from(label: &str, bytes: &[u8; TOKEN_BYTES]) -> Result<Minted, MintError> {
    if !is_label(label) {
        return Err(MintError::Label(label.to_owned()));
    }
    let token = hex(bytes);
    let hash_line = format!("{label}:{}", hex(&hash_token(&token)));
    Ok(Minted {
        label: label.to_owned(),
        token,
        hash_line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"", b""));
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"bbc"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"ab", b"abc"));
        let a = [0x5au8; 32];
        for i in 0..32 {
            for bit in 0..8 {
                let mut b = a;
                b[i] ^= 1 << bit;
                assert!(!ct_eq(&a, &b), "byte {i} bit {bit}");
            }
        }
        assert!(ct_eq(&a, &a.clone()));
    }

    #[test]
    fn hex_round_trip() {
        let bytes: [u8; 32] = std::array::from_fn(|i| (i * 37 + 11) as u8);
        let text = hex(&bytes);
        assert_eq!(text.len(), 64);
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(unhex32(&text), Some(bytes));
        assert_eq!(unhex32(&text.to_ascii_uppercase()), Some(bytes));
        assert_eq!(unhex32(&text[..62]), None);
        assert_eq!(unhex32(&format!("{}zz", &text[..62])), None);
    }

    #[test]
    fn sha256_of_the_token_text() {
        // FIPS 180-2's "abc" vector.
        assert_eq!(
            hex(&hash_token("abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn bearer_header() {
        assert_eq!(bearer("Bearer abc"), Some("abc"));
        assert_eq!(bearer("bearer  abc"), Some("abc"));
        assert_eq!(bearer("Basic abc"), None);
        assert_eq!(bearer("Bearer"), None);
        assert_eq!(bearer("Bearer "), None);
        assert_eq!(bearer("Bearer a b"), None);
        assert_eq!(bearer("abc"), None);
    }

    #[test]
    fn token_sets() {
        let one = mint_from("owner-phone", &[1; 32]).unwrap();
        let two = mint_from("spare", &[2; 32]).unwrap();
        let bare = two.hash_line.split_once(':').unwrap().1;
        let set = TokenSet::parse(&format!("{},\n  {bare}", one.hash_line)).unwrap();
        assert_eq!(set.len(), 2);
        assert_eq!(
            set.check(&one.token),
            Some(Device {
                index: 0,
                label: "owner-phone".to_owned()
            })
        );
        assert_eq!(
            set.check(&two.token),
            Some(Device {
                index: 1,
                label: "#1".to_owned()
            })
        );
        assert_eq!(set.check("not-a-token"), None);
        assert_eq!(set.check(""), None);
        assert_eq!(set.check(&"a".repeat(MAX_TOKEN_LEN + 1)), None);
        assert_eq!(format!("{set:?}"), r##"["owner-phone", "#1"]"##);

        assert!(TokenSet::parse("").unwrap().is_empty());
        assert_eq!(TokenSet::parse("abc").unwrap_err(), TokenSetError::Hash(1));
        assert_eq!(
            TokenSet::parse(&format!("{bare},bad label:{bare}")).unwrap_err(),
            TokenSetError::Hash(2)
        );
        assert_eq!(
            TokenSet::parse(&format!("{bare},a/b:{bare}")).unwrap_err(),
            TokenSetError::Label(2)
        );
    }

    #[test]
    fn minted_tokens() {
        let m = mint("owner-phone").unwrap();
        assert_eq!(m.token.len(), 64);
        assert!(
            m.token
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        let (label, hash) = m.hash_line.split_once(':').unwrap();
        assert_eq!(label, "owner-phone");
        assert_eq!(hash, hex(&hash_token(&m.token)));
        assert_ne!(mint("owner-phone").unwrap().token, m.token);
        assert!(matches!(mint("has space"), Err(MintError::Label(_))));
        assert!(matches!(mint(""), Err(MintError::Label(_))));
        assert!(matches!(mint(&"x".repeat(33)), Err(MintError::Label(_))));
    }
}
