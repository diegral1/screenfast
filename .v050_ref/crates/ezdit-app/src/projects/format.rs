//! Project list formatting and boot ordering.
//!
//! Ported from `src/app/projects/{format,boot}.ts`. Recent work gets a relative label; older
//! work a short date. The functions take `now` explicitly so tests are deterministic.

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A compact "when did I last touch this" label for the project list.
///
/// `now_ms` is Unix milliseconds. Damaged timestamps read `Unknown`.
#[must_use]
pub fn format_project_updated(iso: &str, now_ms: i64) -> String {
    let Some(then) = parse_iso8601(iso) else {
        return "Unknown".to_owned();
    };
    let then_ms = then.saturating_mul(1000);
    let delta = (now_ms - then_ms).max(0) / 1000;
    if delta < 45 {
        return "Just now".to_owned();
    }
    if delta < HOUR {
        return format!("{}m ago", (delta / MINUTE).max(1));
    }
    if delta < DAY {
        return format!("{}h ago", delta / HOUR);
    }
    if delta < WEEK {
        return format!("{}d ago", delta / DAY);
    }
    let (year, month, day) = civil_from_days(then.div_euclid(DAY));
    let (now_year, _, _) = civil_from_days(now_ms.div_euclid(1000).div_euclid(DAY));
    let month = MONTHS
        .get(usize::try_from(month.saturating_sub(1)).unwrap_or(0))
        .copied()
        .unwrap_or("Jan");
    if year == now_year {
        format!("{month} {day}")
    } else {
        format!("{month} {day}, {year}")
    }
}

/// Orders projects for boot: last opened first, then the library's newest-first order.
///
/// A stale last-opened id falls back to the list unchanged.
#[must_use]
pub fn order_projects_for_boot<T: Clone>(
    projects: &[T],
    last_id: Option<&str>,
    id_of: impl Fn(&T) -> String,
) -> Vec<T> {
    let Some(last) = last_id else {
        return projects.to_vec();
    };
    let Some(preferred) = projects.iter().find(|project| id_of(project) == last) else {
        return projects.to_vec();
    };
    let mut ordered = Vec::with_capacity(projects.len());
    ordered.push(preferred.clone());
    ordered.extend(
        projects
            .iter()
            .filter(|project| id_of(project) != last)
            .cloned(),
    );
    ordered
}

/// Parses the ISO-8601 timestamps ezdit writes (`2026-12-04T13:05:09Z`).
///
/// Returns Unix seconds. Fractional seconds and offsets are tolerated but not required.
#[must_use]
pub fn parse_iso8601(iso: &str) -> Option<i64> {
    let bytes = iso.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let year: i64 = iso.get(0..4)?.parse().ok()?;
    let month: i64 = iso.get(5..7)?.parse().ok()?;
    let day: i64 = iso.get(8..10)?.parse().ok()?;
    let hour: i64 = iso.get(11..13)?.parse().ok()?;
    let minute: i64 = iso.get(14..16)?.parse().ok()?;
    let second: i64 = iso.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * DAY + hour * HOUR + minute * MINUTE + second)
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`], returning `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_320_800_000; // 2026-12-03T18:00:00Z

    #[test]
    fn matches_the_reference_labels() {
        assert_eq!(
            format_project_updated("2026-12-03T17:59:40Z", NOW),
            "Just now"
        );
        assert_eq!(
            format_project_updated("2026-12-03T17:56:00Z", NOW),
            "4m ago"
        );
        assert_eq!(
            format_project_updated("2026-12-03T15:00:00Z", NOW),
            "3h ago"
        );
        assert_eq!(
            format_project_updated("2026-11-29T18:00:00Z", NOW),
            "4d ago"
        );
        assert_eq!(
            format_project_updated("2026-06-15T12:00:00Z", NOW),
            "Jun 15"
        );
        assert_eq!(
            format_project_updated("2025-06-15T12:00:00Z", NOW),
            "Jun 15, 2025"
        );
        assert_eq!(format_project_updated("not-a-date", NOW), "Unknown");
    }

    #[test]
    fn parses_iso_round_trip() {
        for iso in ["2026-12-04T13:05:09Z", "1970-01-01T00:00:00Z"] {
            let seconds = parse_iso8601(iso).expect("valid timestamp");
            let (year, month, day) = civil_from_days(seconds.div_euclid(DAY));
            assert!(years_match(iso, year));
            assert!(iso.contains(&format!("{month:02}")));
            assert!(iso.contains(&format!("{day:02}")));
        }
        assert_eq!(parse_iso8601("2026-13-01T00:00:00Z"), None);
    }

    fn years_match(iso: &str, year: i64) -> bool {
        iso.get(0..4).and_then(|part| part.parse::<i64>().ok()) == Some(year)
    }

    #[test]
    fn boot_order_prefers_the_last_project_and_keeps_the_rest() {
        let projects = vec!["a", "b", "c"];
        let ordered = order_projects_for_boot(&projects, Some("b"), |id| (*id).to_owned());
        assert_eq!(ordered, ["b", "a", "c"]);
        let fallback = order_projects_for_boot(&projects, Some("missing"), |id| (*id).to_owned());
        assert_eq!(fallback, ["a", "b", "c"]);
        let none = order_projects_for_boot(&projects, None, |id| (*id).to_owned());
        assert_eq!(none, ["a", "b", "c"]);
    }
}
