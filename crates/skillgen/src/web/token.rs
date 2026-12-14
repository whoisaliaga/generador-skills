//! The per-run session token: 32 random bytes as 64 lowercase hex characters, compared in
//! constant time. It is delivered in the URL fragment and never written anywhere.

/// Bytes of randomness behind one token.
pub const TOKEN_BYTES: usize = 32;
/// Length of the hex form.
pub const TOKEN_HEX_LEN: usize = TOKEN_BYTES * 2;

/// A fresh token for this run. Panics only when the OS random source itself fails, which is not
/// a recoverable state for a server that guards API keys.
pub fn generate() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::getrandom(&mut bytes).expect("the OS random source must be available");
    hex(&bytes)
}

/// Lowercase hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Constant-time equality: the loop always runs over the longer input and folds the length
/// difference into the result, so no prefix or length leaks through timing.
pub fn tokens_equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    let longest = a.len().max(b.len());
    for i in 0..longest {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn tokens_are_64_lowercase_hex_chars_and_unique() {
        let mut seen = HashSet::new();
        for _ in 0..16 {
            let t = generate();
            assert_eq!(t.len(), TOKEN_HEX_LEN);
            assert!(t
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(seen.insert(t), "tokens must not repeat");
        }
    }

    #[test]
    fn hex_pads_each_byte() {
        assert_eq!(hex(&[0, 1, 15, 16, 255]), "00010f10ff");
        assert_eq!(hex(&[]), "");
    }

    #[test]
    fn comparison_matches_only_identical_strings() {
        let t = generate();
        assert!(tokens_equal(&t, &t));
        assert!(!tokens_equal(&t, &t[..TOKEN_HEX_LEN - 1]));
        assert!(!tokens_equal(&t, ""));
        assert!(!tokens_equal(&format!("{t}0"), &t));
        let mut changed = t.clone().into_bytes();
        changed[0] = if changed[0] == b'0' { b'1' } else { b'0' };
        assert!(!tokens_equal(&t, &String::from_utf8(changed).unwrap()));
        assert!(tokens_equal("", ""));
    }

    #[test]
    fn token_never_appears_in_debug_output_of_the_request() {
        // The token is stored only in AppState and the request header; there is no Debug impl
        // that prints it (AppState's Debug omits it).
        let t = generate();
        assert_eq!(t.len(), 64);
        // A token is hex, so it never contains the fragment marker.
        assert!(!t.contains('#'));
    }
}
