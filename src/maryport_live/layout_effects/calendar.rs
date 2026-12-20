//! Maryport's simulated clock. Host time, time zone and network state have no role.

use super::{LayoutDaylight, LayoutSeason, MINUTES_PER_DAY, MINUTES_PER_TICK, START_MINUTE};

const DAY: i128 = MINUTES_PER_DAY as i128;
const DAYS_PER_400_YEARS: i128 = 146_097;

/// Absolute UTC minutes from 1 January 2000, expressed at simulation tick zero.
/// Edits move this origin without changing the railway's tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Calendar {
    origin: i128,
    held_tick: Option<u64>,
    seconds_per_tick: u64,
}

impl Default for Calendar {
    fn default() -> Self {
        let start = Date {
            year: 2026,
            month: 3,
            day: 21,
        };
        Self {
            origin: i128::from(start.index()) * DAY + i128::from(START_MINUTE),
            held_tick: None,
            seconds_per_tick: MINUTES_PER_TICK * 60,
        }
    }
}

impl Calendar {
    pub(super) fn timetable() -> Self {
        Self {
            seconds_per_tick: 3,
            ..Self::default()
        }
    }

    fn utc(self, tick: u64) -> i128 {
        let elapsed =
            i128::from(self.held_tick.unwrap_or(tick)) * i128::from(self.seconds_per_tick);
        self.origin + elapsed / 60
    }

    pub(super) fn held(self) -> bool {
        self.held_tick.is_some()
    }

    pub(super) fn set_held(&mut self, held: bool, tick: u64) -> bool {
        if held == self.held() {
            return false;
        }
        // On release, skip elapsed railway ticks and resume at the same instant.
        let instant = self.utc(tick);
        self.held_tick = held.then_some(tick);
        self.origin += instant - self.utc(tick);
        true
    }

    pub(super) fn set_date(&mut self, date: &str, tick: u64) -> Result<bool, String> {
        let selected = Date::parse(date)
            .ok_or_else(|| "Select a valid operating date from 2000 to 2099.".to_owned())?;
        let utc = self.utc(tick);
        let (current, minute, _) = wall_time(utc);
        if current == selected {
            return Ok(false);
        }
        self.set_local_time(selected, minute, utc)
    }

    pub(super) fn set_time(&mut self, minute: u16, tick: u64) -> Result<bool, String> {
        if u64::from(minute) >= MINUTES_PER_DAY {
            return Err("Select a layout time from 00:00 to 23:59.".to_owned());
        }
        let utc = self.utc(tick);
        let (date, current, _) = wall_time(utc);
        if current == minute {
            return Ok(false);
        }
        self.set_local_time(date, minute, utc)
    }

    fn set_local_time(&mut self, selected: Date, minute: u16, utc: i128) -> Result<bool, String> {
        // Only accept an instant that maps back to the requested local time.
        // Try BST first to choose the earlier occurrence in October's repeated hour.
        let local = i128::from(selected.index()) * DAY + i128::from(minute);
        for candidate in [local - 60, local] {
            let (day, time, _) = wall_time(candidate);
            if day == selected && time == minute {
                self.origin += candidate - utc;
                return Ok(true);
            }
        }
        Err("The selected layout time falls in the missing spring hour on this date.".to_owned())
    }

    /// The current clock and the four light events may have different UTC offsets
    /// before the clocks change. All four Maryport events occur after the change.
    pub(super) fn local_time(&self, tick: u64) -> (String, u16, i16, LayoutDaylight, i16) {
        let (date, minute, offset) = wall_time(self.utc(tick));
        let noon_offset = date.offset(720);
        let light = date.daylight(noon_offset);
        (date.iso(), minute, offset, light, noon_offset)
    }
}

fn wall_time(utc: i128) -> (Date, u16, i16) {
    // Reduce even an extreme u64 tick to a bounded Gregorian cycle.
    let day = utc.div_euclid(DAY).rem_euclid(DAYS_PER_400_YEARS) as u32;
    let mut date = Date::from_index(day);
    let minute = utc.rem_euclid(DAY);
    let offset = date.offset(minute);
    let local = minute + i128::from(offset);
    if local >= DAY {
        date = Date::from_index(day + 1);
    }
    (date, (local % DAY) as u16, offset)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Date {
    year: u32,
    month: u32,
    day: u32,
}

fn month_days(year: u32, month: u32) -> u32 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn year_start(year: u32) -> u32 {
    // The first year of this era, 2000, itself contains a leap day.
    let n = year - 2000;
    365 * n + n.div_ceil(4) - n.div_ceil(100) + n.div_ceil(400)
}

impl Date {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        let date = Self {
            year: parts.next()?.parse().ok()?,
            month: parts.next()?.parse().ok()?,
            day: parts.next()?.parse().ok()?,
        };
        if !(2000..=2099).contains(&date.year)
            || !(1..=12).contains(&date.month)
            || !(1..=month_days(date.year, date.month)).contains(&date.day)
            || text != date.iso()
        {
            return None;
        }
        Some(date)
    }

    fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Zero-based day from 2000-01-01, a Saturday.
    fn index(self) -> u32 {
        let months: u32 = (1..self.month).map(|m| month_days(self.year, m)).sum();
        year_start(self.year) + months + self.day - 1
    }

    fn from_index(index: u32) -> Self {
        let mut year = 2000 + index / 366;
        while index >= year_start(year + 1) {
            year += 1;
        }
        let mut day = index - year_start(year) + 1;
        let mut month = 1;
        while day > month_days(year, month) {
            day -= month_days(year, month);
            month += 1;
        }
        Self { year, month, day }
    }

    fn offset(self, utc_minute: i128) -> i16 {
        // Both changes are at 01:00 UTC on the last Sunday of a 31-day month.
        // https://www.gov.uk/when-do-the-clocks-change
        let bst = match self.month {
            4..=9 => true,
            3 | 10 => {
                let since_sunday = (self.index() + 6) % 7;
                let after_change = since_sunday > 0 || utc_minute >= 60;
                let changed = self.day >= 25 + since_sunday && after_change;
                changed == (self.month == 3)
            }
            _ => false,
        };
        if bst { 60 } else { 0 }
    }

    fn daylight(self, offset: i16) -> LayoutDaylight {
        let season = match self.month {
            3..=5 => LayoutSeason::Spring,
            6..=8 => LayoutSeason::Summer,
            9..=11 => LayoutSeason::Autumn,
            _ => LayoutSeason::Winter,
        };
        // Retain the established almanac minutes on the four original presets.
        if self.year == 2026 && self.day == 21 && self.month.is_multiple_of(3) {
            return season.daylight();
        }
        let day = f64::from(self.index());
        let local = |zenith, morning| solar_minute(day, zenith, morning) + offset as u16;
        LayoutDaylight {
            season,
            first_light: local(96.0, true),
            sunrise: local(90.833, true),
            sunset: local(90.833, false),
            last_light: local(96.0, false),
        }
    }
}

/// Estimate each event separately, refining the Sun's position at the event
/// from an initial noon estimate. The J2000 epoch is noon on 1 January 2000.
/// Coordinates <https://www.geonames.org/2642927>
/// Solar coordinates <https://aa.usno.navy.mil/faq/sun_approx>
/// Hour angle <https://gml.noaa.gov/grad/solcalc/solareqns.PDF>
fn solar_minute(day: f64, zenith: f64, morning: bool) -> u16 {
    let latitude = 54.71434_f64.to_radians();
    let longitude = -3.49509;
    let mut utc = 720.0;
    for _ in 0..3 {
        let days = day + (utc - 720.0) / 1440.0;
        let anomaly = (357.529 + 0.98560028 * days).to_radians();
        let mean = (280.459 + 0.98564736 * days).rem_euclid(360.0);
        let correction = 1.915 * anomaly.sin() + 0.020 * (2.0 * anomaly).sin();
        let ecliptic = (mean + correction).to_radians();
        let tilt = (23.439 - 0.00000036 * days).to_radians();
        let right_ascension = (tilt.cos() * ecliptic.sin()).atan2(ecliptic.cos());
        let declination = (tilt.sin() * ecliptic.sin()).asin();
        let equation = (mean - right_ascension.to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
        let cosine = zenith.to_radians().cos() / (latitude.cos() * declination.cos())
            - latitude.tan() * declination.tan();
        let angle = cosine.acos().to_degrees();
        let noon = 720.0 - 4.0 * (longitude + equation);
        utc = noon + if morning { -4.0 * angle } else { 4.0 * angle };
    }
    utc.round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minutes(t: LayoutDaylight) -> [u16; 4] {
        [t.first_light, t.sunrise, t.sunset, t.last_light]
    }

    #[test]
    fn operating_date_crosses_leap_day_and_local_midnight() {
        for (start, next) in [
            ("2000-02-28", "2000-02-29"),
            ("2026-02-28", "2026-03-01"),
            ("2028-02-29", "2028-03-01"),
            ("2026-07-31", "2026-08-01"),
            ("2099-12-31", "2100-01-01"),
        ] {
            let mut clock = Calendar::default();
            clock.set_date(start, 0).unwrap();
            assert_eq!(clock.local_time(44).0, start);
            let (date, minute, ..) = clock.local_time(45);
            assert_eq!(date, next);
            assert_eq!(minute, 0);
        }
    }

    #[test]
    fn changing_the_date_rejects_gaps_and_preserves_an_existing_repeated_hour() {
        // The UK transitions fall on different dates each year.
        let mut clock = Calendar::default();
        let tick = 54; // 01:30
        let before = clock;
        assert!(clock.set_date("2027-03-28", tick).is_err());
        assert_eq!(clock, before);
        assert!(clock.set_date("2027-10-31", tick).unwrap());
        let (_, minute, offset, _, daylight_offset) = clock.local_time(tick);
        assert_eq!((minute, offset, daylight_offset), (90, 60, 0));
        let second = tick + 6;
        let (_, minute, offset, ..) = clock.local_time(second);
        assert_eq!((minute, offset), (90, 0));
        let before = clock;
        assert!(!clock.set_date("2027-10-31", second).unwrap());
        assert_eq!(clock, before);
    }

    #[test]
    fn releasing_a_long_hold_resumes_at_the_edited_instant() {
        let mut clock = Calendar::default();
        assert!(clock.set_held(true, 2));
        assert!(clock.set_date("2026-03-29", 3).unwrap());
        assert!(clock.set_time(50, 4).unwrap());
        let held = clock.local_time(4);
        assert_eq!((held.0.as_str(), held.1, held.2), ("2026-03-29", 50, 0));

        // Even a hold longer than one Gregorian cycle must not add elapsed time.
        let release = u64::MAX - 1;
        assert!(!clock.set_held(true, release));
        assert!(clock.set_held(false, release));
        assert_eq!(clock.local_time(release), held);
        let (date, minute, offset, ..) = clock.local_time(release + 1);
        assert_eq!((date.as_str(), minute, offset), ("2026-03-29", 120, 60));
    }

    #[test]
    fn daily_light_estimates_follow_independent_maryport_tables() {
        // Local minutes from https://sunrisealmanac.com/uk/england/maryport/2026/
        // Include both clock-change days and dates away from the seasonal presets.
        for (date, expected) in [
            ("2026-01-15", [466, 508, 979, 1022]),
            ("2026-03-29", [377, 414, 1185, 1221]),
            ("2026-05-15", [261, 308, 1274, 1321]),
            ("2026-06-15", [220, 276, 1313, 1370]),
            ("2026-10-25", [385, 423, 1013, 1050]),
            ("2026-12-15", [466, 511, 947, 992]),
        ] {
            let mut clock = Calendar::default();
            clock.set_date(date, 0).unwrap();
            let light = clock.local_time(0).3;
            for (minute, reference) in minutes(light).into_iter().zip(expected) {
                assert!(minute.abs_diff(reference) <= 2, "{date} {light:?}");
            }
        }
    }

    #[test]
    fn light_changes_gradually_through_a_full_year_in_utc() {
        let mut clock = Calendar::default();
        clock.set_date("2026-01-01", 0).unwrap();
        let times = |day: u64| {
            let (_, _, _, light, offset) = clock.local_time(day * 144);
            let events = minutes(light);
            assert!(events.windows(2).all(|pair| pair[0] < pair[1]));
            events.map(|minute| minute - offset as u16)
        };
        let mut previous = times(0);
        for day in 1..=365 {
            let today = times(day);
            for (now, prior) in today.into_iter().zip(previous) {
                assert!(now.abs_diff(prior) <= 4, "day {day} {now} vs {prior}");
            }
            previous = today;
        }
    }
}
