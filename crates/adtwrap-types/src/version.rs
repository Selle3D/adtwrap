//! The order of application versions, one for every place that asks which is the newer.

use std::cmp::Ordering;

/// Compares two versions part by part (`24.09` before `25.01`, `9.0` before `10.0`). A part
/// that is not a number counts as 0.
pub fn compare(a: &str, b: &str) -> Ordering {
    let key = |s: &str| {
        s.split(['.', '-', '_'])
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    key(a).cmp(&key(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(compare("9.0", "10.0"), Ordering::Less);
        assert_eq!(compare("25.01", "24.09"), Ordering::Greater);
        assert_eq!(compare("1.2", "1.2.1"), Ordering::Less);
        assert_eq!(compare("1.2-3", "1.2.3"), Ordering::Equal);
    }
}
