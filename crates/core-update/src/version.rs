//! Dragonfly CalVer release version parsing, build-code disambiguation, and ordering.
//!
//! Supported formats (per `RELEASING.md` and `scripts/check-release-tag.sh`):
//! - Regular daily release: `vYY.MM.DD` or `YY.MM.DD`
//! - Emergency hotfix release: `vYY.MM.DD_fixN` or `YY.MM.DD_fixN` (`N >= 1`)
//!
//! Build code disambiguation (for hosts like NSH / HarmonyOS where manifest version stores
//! `"26.12.25"` while build/versionCode stores `2612251` for base, `2612252` for `_fix1`,
//! `2612253` for `_fix2`, etc.):
//! - 6-digit `YYMMDD` or `YYMMDD0` or `YYMMDD1` -> `fix = 0`
//! - 7-digit `YYMMDD2` -> `fix = 1`, `YYMMDD3` -> `fix = 2`, etc.
//! - Explicit `_fixN` in the version string always takes precedence.

use std::fmt;

use core_model::AppError;

/// Parsed Dragonfly CalVer release version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DragonflyVersion {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub fix: u32,
}

impl DragonflyVersion {
    /// Parses a Dragonfly version/tag string with an optional numeric `build_code`.
    pub fn parse(version: &str, build_code: Option<u64>) -> Result<Self, AppError> {
        let trimmed = version.trim();
        if trimmed.is_empty() {
            return Err(AppError::ConfigParse(
                "Empty Dragonfly version string".into(),
            ));
        }

        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);

        let (date_part, explicit_fix) = match without_v.split_once("_fix") {
            Some((date, fix_str)) => {
                if fix_str.is_empty()
                    || fix_str.starts_with('0')
                    || !fix_str.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(AppError::ConfigParse(format!(
                        "Invalid Dragonfly hotfix suffix in version '{trimmed}'"
                    )));
                }
                let fix_num: u32 = fix_str.parse().map_err(|_| {
                    AppError::ConfigParse(format!("Hotfix number overflow in version '{trimmed}'"))
                })?;
                if fix_num == 0 {
                    return Err(AppError::ConfigParse(format!(
                        "Hotfix number must be >= 1 in version '{trimmed}'"
                    )));
                }
                (date, Some(fix_num))
            }
            None => (without_v, None),
        };

        let mut parts = date_part.split('.');
        let yy_str = parts.next().unwrap_or("");
        let mm_str = parts.next().unwrap_or("");
        let dd_str = parts.next().unwrap_or("");
        if parts.next().is_some()
            || yy_str.len() != 2
            || mm_str.len() != 2
            || dd_str.len() != 2
            || !yy_str.bytes().all(|b| b.is_ascii_digit())
            || !mm_str.bytes().all(|b| b.is_ascii_digit())
            || !dd_str.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(AppError::ConfigParse(format!(
                "Invalid Dragonfly CalVer tag '{trimmed}' (expected vYY.MM.DD or vYY.MM.DD_fixN)"
            )));
        }

        let year: u16 = yy_str.parse().map_err(|_| {
            AppError::ConfigParse(format!("Invalid year in Dragonfly version '{trimmed}'"))
        })?;
        let month: u8 = mm_str.parse().map_err(|_| {
            AppError::ConfigParse(format!("Invalid month in Dragonfly version '{trimmed}'"))
        })?;
        let day: u8 = dd_str.parse().map_err(|_| {
            AppError::ConfigParse(format!("Invalid day in Dragonfly version '{trimmed}'"))
        })?;

        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return Err(AppError::ConfigParse(format!(
                "Out-of-range calendar date in Dragonfly version '{trimmed}'"
            )));
        }

        let base_day = (year as u64) * 10_000 + (month as u64) * 100 + (day as u64);
        let fix = match explicit_fix {
            Some(n) => n,
            None => infer_fix_from_build_code(base_day, build_code),
        };

        Ok(Self {
            year,
            month,
            day,
            fix,
        })
    }

    /// Returns the numeric `YYMMDD` date code (e.g. `261225` for `26.12.25`).
    pub fn base_day(self) -> u64 {
        (self.year as u64) * 10_000 + (self.month as u64) * 100 + (self.day as u64)
    }

    /// Returns the canonical GitHub release tag with leading `v` (e.g. `v26.12.25_fix1`).
    pub fn to_tag(self) -> String {
        format!("v{self}")
    }
}

impl fmt::Display for DragonflyVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.fix == 0 {
            write!(f, "{:02}.{:02}.{:02}", self.year, self.month, self.day)
        } else {
            write!(
                f,
                "{:02}.{:02}.{:02}_fix{}",
                self.year, self.month, self.day, self.fix
            )
        }
    }
}

fn infer_fix_from_build_code(base_day: u64, build_code: Option<u64>) -> u32 {
    let Some(code) = build_code else {
        return 0;
    };
    if code == 0 || code == base_day {
        return 0;
    }
    if code / 10 == base_day {
        let rem = code % 10;
        return if rem <= 1 { 0 } else { (rem - 1) as u32 };
    }
    if code / 100 == base_day {
        let rem = code % 100;
        return if rem <= 1 { 0 } else { (rem - 1) as u32 };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_tags_and_compare_ordering() {
        let base = DragonflyVersion::parse("v26.12.25", None).unwrap();
        let fix1 = DragonflyVersion::parse("v26.12.25_fix1", None).unwrap();
        let fix2 = DragonflyVersion::parse("26.12.25_fix2", None).unwrap();
        let next_day = DragonflyVersion::parse("v26.12.26", None).unwrap();
        let next_year = DragonflyVersion::parse("v27.01.01", None).unwrap();

        assert_eq!(base.to_string(), "26.12.25");
        assert_eq!(base.to_tag(), "v26.12.25");
        assert_eq!(fix1.to_string(), "26.12.25_fix1");
        assert_eq!(fix1.to_tag(), "v26.12.25_fix1");

        assert!(base < fix1);
        assert!(fix1 < fix2);
        assert!(fix2 < next_day);
        assert!(next_day < next_year);
    }

    #[test]
    fn build_code_disambiguation_matches_nsh_harmony_and_android() {
        let tag_base = DragonflyVersion::parse("v26.12.25", None).unwrap();
        let tag_fix1 = DragonflyVersion::parse("v26.12.25_fix1", None).unwrap();
        let tag_fix2 = DragonflyVersion::parse("v26.12.25_fix2", None).unwrap();

        assert_eq!(
            DragonflyVersion::parse("26.12.25", Some(261225)).unwrap(),
            tag_base
        );
        assert_eq!(
            DragonflyVersion::parse("26.12.25", Some(2612250)).unwrap(),
            tag_base
        );
        assert_eq!(
            DragonflyVersion::parse("26.12.25", Some(2612251)).unwrap(),
            tag_base
        );
        assert_eq!(
            DragonflyVersion::parse("26.12.25", Some(2612252)).unwrap(),
            tag_fix1
        );
        assert_eq!(
            DragonflyVersion::parse("26.12.25", Some(2612253)).unwrap(),
            tag_fix2
        );
        // Android passes explicit _fix1 alongside versionCode 2612252
        assert_eq!(
            DragonflyVersion::parse("26.12.25_fix1", Some(2612252)).unwrap(),
            tag_fix1
        );
        // Explicit _fix1 wins even if build_code is omitted or mismatched
        assert_eq!(
            DragonflyVersion::parse("26.12.25_fix1", Some(1)).unwrap(),
            tag_fix1
        );
        // Unrelated build_code does not fabricate a fix number
        assert_eq!(
            DragonflyVersion::parse("26.12.25", Some(9999999)).unwrap(),
            tag_base
        );
    }

    #[test]
    fn reject_invalid_version_tags() {
        for bad in [
            "",
            "v1.2.3",
            "26.13.01",
            "26.00.10",
            "26.12.00",
            "26.12.32",
            "v26.12.25_fix0",
            "v26.12.25_fix01",
            "v26.12.25_beta1",
            "v2026.12.25",
            "v26.1.5",
            "v26.12.25.1",
            "v26.12.25_fix",
        ] {
            assert!(
                DragonflyVersion::parse(bad, None).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
    }
}
