//! SemVer 2.0 compatible calendar versioning (`YYYY.M.MICRO` and `YY.M.MICRO`).

use crate::PluginError;

/// Supported CalVer templates (strictly no leading zeros so outputs are valid SemVer 2.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalVerFormat {
    /// Full 4-digit year, unpadded month, sequential micro: `2026.12.0`.
    FullYear,
    /// 2-digit year (mod 100), unpadded month, sequential micro: `26.12.0`.
    ShortYear,
}

impl CalVerFormat {
    /// Parses `CALVER_FORMAT` (defaults to [`Self::FullYear`]).
    pub fn parse(raw: Option<&str>) -> Result<Self, PluginError> {
        let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::FullYear);
        };
        match value.to_ascii_uppercase().as_str() {
            "YYYY.M.MICRO" | "YYYY.MM.MICRO" => Ok(Self::FullYear),
            "YY.M.MICRO" | "YY.MM.MICRO" => Ok(Self::ShortYear),
            other => Err(PluginError::InvalidConfig {
                key: "CALVER_FORMAT",
                value: other.to_string(),
                expected: "YYYY.M.MICRO or YY.M.MICRO",
            }),
        }
    }

    fn year_part(self, year: i32) -> Result<u64, PluginError> {
        if year < 0 {
            return Err(PluginError::InvalidDate(format!("year {year} is negative")));
        }
        let y = year as u64;
        Ok(match self {
            Self::FullYear => y,
            Self::ShortYear => y % 100,
        })
    }
}

/// Converts days since Unix epoch (`1970-01-01`) into Gregorian `(year, month, day)`.
///
/// Uses Howard Hinnant's `civil_from_days` algorithm so `calver` needs no date crate.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

/// Converts Unix epoch seconds to UTC `(year, month, day)`.
pub fn unix_secs_to_ymd(secs: u64) -> (i32, u32, u32) {
    civil_from_days((secs / 86_400) as i64)
}

/// Parses an explicit `YYYY-MM-DD` date override.
pub fn parse_ymd(raw: &str) -> Result<(i32, u32, u32), PluginError> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split('-');
    let (Some(y_s), Some(m_s), Some(d_s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(PluginError::InvalidDate(format!(
            "expected YYYY-MM-DD, got `{trimmed}`"
        )));
    };
    let year: i32 = y_s
        .parse()
        .map_err(|_| PluginError::InvalidDate(format!("invalid year in `{trimmed}`")))?;
    let month: u32 = m_s
        .parse()
        .map_err(|_| PluginError::InvalidDate(format!("invalid month in `{trimmed}`")))?;
    let day: u32 = d_s
        .parse()
        .map_err(|_| PluginError::InvalidDate(format!("invalid day in `{trimmed}`")))?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 1970 {
        return Err(PluginError::InvalidDate(format!(
            "date out of range in `{trimmed}`"
        )));
    }
    Ok((year, month, day))
}

/// Computes the next SemVer-compatible CalVer version and rationale.
pub fn compute_next(
    current_version: &str,
    ymd: (i32, u32, u32),
    format: CalVerFormat,
) -> Result<(String, String), PluginError> {
    let (cur_major, cur_minor, cur_patch) = parse_core_semver(current_version)?;
    let target_year = format.year_part(ymd.0)?;
    let target_month = u64::from(ymd.1);

    let target_ym = (target_year, target_month);
    let current_ym = (cur_major, cur_minor);

    if target_ym < current_ym {
        return Err(PluginError::ClockSkew {
            current: current_version.to_string(),
            target: format!("{target_year}.{target_month}.0"),
        });
    }

    if target_ym == current_ym {
        let next_patch = cur_patch + 1;
        let next = format!("{target_year}.{target_month}.{next_patch}");
        let rationale = format!("incremented micro for {:04}-{:02}", ymd.0, ymd.1);
        return Ok((next, rationale));
    }

    let next = format!("{target_year}.{target_month}.0");
    let rationale = format!("rolled period forward to {:04}-{:02}", ymd.0, ymd.1);
    Ok((next, rationale))
}

fn parse_core_semver(raw: &str) -> Result<(u64, u64, u64), PluginError> {
    let clean = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let without_build = clean.split_once('+').map_or(clean, |(a, _)| a);
    let core = without_build
        .split_once('-')
        .map_or(without_build, |(a, _)| a);
    let mut parts = core.split('.');
    let (Some(maj_s), Some(min_s), Some(pat_s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(PluginError::InvalidVersion(raw.to_string()));
    };
    let maj = maj_s
        .parse()
        .map_err(|_| PluginError::InvalidVersion(raw.to_string()))?;
    let min = min_s
        .parse()
        .map_err(|_| PluginError::InvalidVersion(raw.to_string()))?;
    let pat = pat_s
        .parse()
        .map_err(|_| PluginError::InvalidVersion(raw.to_string()))?;
    Ok((maj, min, pat))
}
