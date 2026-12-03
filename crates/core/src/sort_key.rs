//! Keys for manual order that allow inserting anywhere without renumbering.
//!
//! A key is a fraction between 0 and 1, written as base62 digits after the
//! point: "V" is about 0.5, "0V" about 0.008. Keys compare as plain bytes (the
//! database column uses the "C" collation), never end in "0", and there is
//! always room for another key between two different keys.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = 62;

fn value(digit: u8) -> usize {
    DIGITS
        .iter()
        .position(|&d| d == digit)
        .expect("sort keys contain only base62 digits")
}

/// Whether `key` is a valid sort key.
pub fn is_valid(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|b| DIGITS.contains(&b)) && !key.ends_with('0')
}

/// A key between `before` and `after`. `None` stands for the start or end.
///
/// # Panics
/// When `before` isn't smaller than `after`, or a key is invalid.
pub fn between(before: Option<&str>, after: Option<&str>) -> String {
    let a = before.unwrap_or("");
    if let Some(b) = after {
        assert!(a < b, "sort keys out of order: {a:?} >= {b:?}");
        assert!(is_valid(b), "invalid sort key {b:?}");
    }
    if !a.is_empty() {
        assert!(is_valid(a), "invalid sort key {a:?}");
    }
    midpoint(a.as_bytes(), after.map(str::as_bytes))
}

fn midpoint(a: &[u8], b: Option<&[u8]>) -> String {
    if let Some(b) = b {
        // Skip the common prefix; "a" counts as padded with zeros.
        let mut n = 0;
        while n < b.len() && a.get(n).copied().unwrap_or(b'0') == b[n] {
            n += 1;
        }
        if n > 0 {
            let prefix: String = b[..n].iter().map(|&c| c as char).collect();
            return prefix + &midpoint(a.get(n..).unwrap_or(&[]), Some(&b[n..]));
        }
    }
    let digit_a = a.first().map_or(0, |&d| value(d));
    let digit_b = b.and_then(|b| b.first()).map_or(BASE, |&d| value(d));
    if digit_b - digit_a > 1 {
        let mid = (digit_a + digit_b).div_ceil(2);
        return (DIGITS[mid] as char).to_string();
    }
    // Adjacent digits: keep "a"'s digit and go one level deeper.
    match b {
        Some(b) if b.len() > 1 => (b[0] as char).to_string(),
        _ => {
            let rest = midpoint(a.get(1..).unwrap_or(&[]), None);
            format!("{}{rest}", DIGITS[digit_a] as char)
        }
    }
}

/// `count` keys in increasing order, all between `before` and `after`,
/// spread out so later insertions stay short.
pub fn many_between(before: Option<&str>, after: Option<&str>, count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    let middle = between(before, after);
    let left = count / 2;
    let mut keys = many_between(before, Some(&middle), left);
    keys.push(middle.clone());
    keys.extend(many_between(Some(&middle), after, count - left - 1));
    keys
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn keys_go_between_their_neighbours() {
        assert_eq!(between(None, None), "V");
        let first = between(None, Some("V"));
        assert!(first.as_str() < "V");
        let last = between(Some("V"), None);
        assert!(last.as_str() > "V");
        let close = between(Some("a"), Some("b"));
        assert!("a" < close.as_str() && close.as_str() < "b", "{close}");
        let closer = between(Some("a"), Some(&close));
        assert!("a" < closer.as_str() && closer.as_str() < close.as_str());
    }

    #[test]
    fn many_keys_are_sorted_and_short() {
        let keys = many_between(None, None, 1000);
        assert_eq!(keys.len(), 1000);
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert!(keys.iter().all(|k| is_valid(k)));
        assert!(
            keys.iter().all(|k| k.len() <= 3),
            "1000 keys fit in 3 digits"
        );
    }

    #[test]
    fn repeated_inserts_at_the_front_stay_valid() {
        let mut first = between(None, None);
        for _ in 0..500 {
            let next = between(None, Some(&first));
            assert!(next < first && is_valid(&next));
            first = next;
        }
    }

    fn arb_key() -> impl Strategy<Value = String> {
        "[0-9A-Za-z]{0,6}[1-9A-Za-z]"
    }

    proptest! {
        #[test]
        fn a_key_always_fits_between_two_keys(x in arb_key(), y in arb_key()) {
            prop_assume!(x != y);
            let (a, b) = if x < y { (x, y) } else { (y, x) };
            let mid = between(Some(&a), Some(&b));
            prop_assert!(a < mid && mid < b, "{} < {} < {}", a, mid, b);
            prop_assert!(is_valid(&mid));
        }

        #[test]
        fn keys_fit_at_both_ends(x in arb_key()) {
            let before = between(None, Some(&x));
            let after = between(Some(&x), None);
            prop_assert!(before < x && x < after);
            prop_assert!(is_valid(&before) && is_valid(&after));
        }

        #[test]
        fn many_keys_fit_between_two_keys(x in arb_key(), y in arb_key(), count in 0usize..50) {
            prop_assume!(x != y);
            let (a, b) = if x < y { (x, y) } else { (y, x) };
            let keys = many_between(Some(&a), Some(&b), count);
            prop_assert_eq!(keys.len(), count);
            let mut all = vec![a.clone()];
            all.extend(keys);
            all.push(b.clone());
            prop_assert!(all.windows(2).all(|w| w[0] < w[1]));
        }
    }
}
