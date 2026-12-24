use serde::{Deserialize, Serialize};
use std::fmt;

/// Semantic version X.Y.Z used for content-block rendition versions and
/// index release tags (spec §3.5 / §3.10). "Latest" is the maximum by this
/// ordering. Nobody types numbers in the product UI; versions are produced
/// by clicking one of three increments on the publish confirm card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Increment {
    /// 大版本: X+1.0.0
    Major,
    /// 小版本: X.Y+1.0
    Minor,
    /// 文字调整: X.Y.Z+1
    Patch,
}

impl SemVer {
    pub fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s
            .strip_prefix('V')
            .or_else(|| s.strip_prefix('v'))
            .unwrap_or(s);
        let mut it = s.split('.');
        let mut next = |what: &str| -> Result<u64, String> {
            it.next()
                .ok_or_else(|| format!("missing {what} in version '{s}'"))?
                .parse::<u64>()
                .map_err(|_| format!("invalid {what} in version '{s}'"))
        };
        let v = SemVer::new(next("major")?, next("minor")?, next("patch")?);
        if it.next().is_some() {
            return Err(format!("too many components in version '{s}'"));
        }
        Ok(v)
    }

    /// Lenient version-number parse used only for read-time
    /// resolution (convergence batch 1, 2026-12-12: the one
    /// parse every "latest formal" pick shares, core and
    /// client alike). Missing trailing segments count as
    /// zero ("2.0" == 2.0.0, "3" == 3.0.0), a leading V/v is
    /// stripped and segments are trimmed; a number that
    /// cannot be understood at all yields None, so one
    /// malformed stored number can never fail an entire
    /// resolution pass (ruling 2026-12-05 23:26). Number
    /// *generation* keeps using the strict `parse`.
    pub fn parse_lenient(number: &str) -> Option<SemVer> {
        let trimmed = number.trim();
        let body = trimmed
            .strip_prefix('V')
            .or_else(|| trimmed.strip_prefix('v'))
            .unwrap_or(trimmed);
        let mut parts = [0u64; 3];
        let mut count = 0usize;
        for segment in body.split('.') {
            if count >= 3 { return None; }
            parts[count] = segment.trim().parse::<u64>().ok()?;
            count += 1;
        }
        if count == 0 { return None; }
        Some(SemVer::new(parts[0], parts[1], parts[2]))
    }

    /// Checked increment: None when the bumped component
    /// would overflow u64. Number generation must use this
    /// and refuse the whole operation — a manual number at
    /// the u64 extreme must never wrap or panic the next
    /// formalize / tag.
    pub fn checked_bumped(self, inc: Increment) -> Option<Self> {
        Some(match inc {
            Increment::Major => SemVer::new(self.major.checked_add(1)?, 0, 0),
            Increment::Minor => SemVer::new(self.major, self.minor.checked_add(1)?, 0),
            Increment::Patch => SemVer::new(self.major, self.minor, self.patch.checked_add(1)?),
        })
    }

    pub fn bumped(self, inc: Increment) -> Self {
        // Saturating fallback for read-side callers that
        // cannot fail; generation paths use checked_bumped.
        self.checked_bumped(inc).unwrap_or(self)
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_order() {
        assert_eq!(SemVer::parse("3.2.0").unwrap(), SemVer::new(3, 2, 0));
        assert_eq!(SemVer::parse("V1.10.0").unwrap(), SemVer::new(1, 10, 0));
        assert!(SemVer::new(3, 2, 0) > SemVer::new(3, 1, 9));
        assert!(SemVer::parse("1.0").is_err());
    }

    #[test]
    fn parse_lenient_matches_the_resolution_caliber() {
        assert_eq!(SemVer::parse_lenient("v1.2.3"), Some(SemVer::new(1, 2, 3)));
        assert_eq!(SemVer::parse_lenient("2.0"), Some(SemVer::new(2, 0, 0)));
        assert_eq!(SemVer::parse_lenient("3"), Some(SemVer::new(3, 0, 0)));
        assert_eq!(SemVer::parse_lenient(" 1 . 2 "), Some(SemVer::new(1, 2, 0)));
        assert_eq!(SemVer::parse_lenient(""), None);
        assert_eq!(SemVer::parse_lenient("1.2.3.4"), None);
        assert_eq!(SemVer::parse_lenient("1.x.0"), None);
    }

    #[test]
    fn bump() {
        let v = SemVer::new(2, 3, 1);
        assert_eq!(v.bumped(Increment::Major), SemVer::new(3, 0, 0));
        assert_eq!(v.bumped(Increment::Minor), SemVer::new(2, 4, 0));
        assert_eq!(v.bumped(Increment::Patch), SemVer::new(2, 3, 2));
        let max = SemVer::new(u64::MAX, u64::MAX, u64::MAX);
        assert_eq!(max.checked_bumped(Increment::Major), None);
        assert_eq!(max.checked_bumped(Increment::Minor), None);
        assert_eq!(max.checked_bumped(Increment::Patch), None);
        assert_eq!(max.bumped(Increment::Patch), max);
    }
}
