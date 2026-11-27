//! Convert a poll deadline expressed in the device's local time.

use crate::domain::poll::MAX_POLL_ID;

const DAY_MS: i64 = 86_400_000;

pub(super) fn parse_local(date: &str, time: &str) -> Option<i64> {
    let date = date.as_bytes();
    let time = time.as_bytes();
    if date.len() != 10 || date[2] != b'/' || date[5] != b'/' || time.len() != 5 || time[2] != b':'
    {
        return None;
    }
    let day = decimal(&date[..2])?;
    let month = decimal(&date[3..5])?;
    let year = decimal(&date[6..])?;
    let hour = decimal(&time[..2])?;
    let minute = decimal(&time[3..])?;
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
    {
        return None;
    }

    let fields = [year - 1900, month - 1, day, hour, minute, 0];
    let mut unique = None;
    for is_dst in [-1, 0, 1] {
        let mut local = libc::tm {
            tm_year: year - 1900,
            tm_mon: month - 1,
            tm_mday: day,
            tm_hour: hour,
            tm_min: minute,
            tm_sec: 0,
            tm_isdst: is_dst,
            tm_wday: 0,
            tm_yday: 0,
            tm_gmtoff: 0,
            tm_zone: std::ptr::null(),
        };
        // mktime updates this initialized, exclusively borrowed value in place.
        let seconds = unsafe { libc::mktime(&mut local) };
        let Some(candidate) = seconds.checked_mul(1000) else {
            continue;
        };
        let Some(parts) =
            super::local_parts(candidate).filter(|parts| wall_fields(parts) == fields)
        else {
            // mktime can normalize out-of-range dates and times inside DST gaps.
            continue;
        };
        if unique.is_some_and(|(selected, _)| selected != candidate) {
            return None;
        }
        unique = Some((candidate, parts.tm_gmtoff));
    }

    let (candidate, offset) = unique?;
    // A change in the UTC offset can repeat a time without changing the DST flag.
    for delta in [-DAY_MS, DAY_MS] {
        let Some(nearby) = super::local_parts(candidate + delta) else {
            continue;
        };
        let alternate = candidate + (offset - nearby.tm_gmtoff) * 1000;
        if alternate != candidate
            && super::local_parts(alternate).is_some_and(|parts| wall_fields(&parts) == fields)
        {
            return None;
        }
    }
    (1..=MAX_POLL_ID as i64)
        .contains(&candidate)
        .then_some(candidate)
}

fn decimal(digits: &[u8]) -> Option<i32> {
    digits.iter().try_fold(0, |value, digit| {
        digit
            .is_ascii_digit()
            .then(|| value * 10 + i32::from(digit - b'0'))
    })
}

fn wall_fields(parts: &libc::tm) -> [i32; 6] {
    [
        parts.tm_year,
        parts.tm_mon,
        parts.tm_mday,
        parts.tm_hour,
        parts.tm_min,
        parts.tm_sec,
    ]
}

#[cfg(test)]
mod tests {
    use super::parse_local;

    #[test]
    fn rejects_invalid_dates_and_times() {
        for (date, time) in [
            ("1/12/2026", "20:00"),
            ("2026-12-01", "20:00"),
            ("01/12/+026", "20:00"),
            ("01/12/206９", "20:00"),
            ("01/12/1969", "20:00"),
            ("01/13/2026", "20:00"),
            ("00/12/2026", "20:00"),
            ("31/04/2026", "20:00"),
            ("29/02/2100", "20:00"),
            ("01/12/2026", "1:00"),
            ("01/12/2026", "24:00"),
            ("01/12/2026", "23:60"),
            ("01/12/2026", "23h59"),
        ] {
            assert_eq!(parse_local(date, time), None, "{date} {time}");
        }
    }

    #[test]
    fn resolves_local_time_and_rejects_dst_gaps_and_overlaps() {
        const CHILD: &str = "ZALO_TEST_POLL_TIME_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name =
                format!("{module}::resolves_local_time_and_rejects_dst_gaps_and_overlaps");
            // Set TZ before the child starts so the parent suite can run in parallel.
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("TZ", "EST5EDT,M3.2.0/2,M11.1.0/2")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && !String::from_utf8_lossy(&output.stdout).contains("running 0 tests"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        assert_eq!(parse_local("29/02/2028", "09:30"), Some(1_835_447_400_000));
        assert_eq!(parse_local("08/03/2026", "02:30"), None);
        assert_eq!(parse_local("01/11/2026", "01:30"), None);
        assert_eq!(parse_local("01/11/2026", "02:30"), Some(1_793_518_200_000));
    }
}
