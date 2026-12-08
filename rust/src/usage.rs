// Usage counters (roadmap M3, decision D16): four numbers a day, kept on this PC for 30
// days. No keys, no words, no program names. No clock, no registry, no file access.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let dim = days_in_month(year, month);
        if day < 1 || day > dim {
            return None;
        }
        Some(Self { year, month, day })
    }

    pub fn add_days(self, delta: i64) -> Self {
        let z = days_from_civil(self.year, self.month, self.day) + delta;
        let (y, m, d) = civil_from_days(z);
        Self {
            year: y,
            month: m,
            day: d,
        }
    }
}

pub fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(y) { 29 } else { 28 },
        _ => 0,
    }
}

// Howard Hinnant's proleptic Gregorian calendar conversion.
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = (y as i64) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m_adj = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * m_adj + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + (doe as i64) - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

#[derive(Clone)]
struct Day {
    date: Date,
    version: String,
    words: i32,
    flips: i32,
    toggles: i32,
    restores: i32,
}

pub struct Usage {
    days: Vec<Day>, // oldest first
}

impl Default for Usage {
    fn default() -> Self {
        Self::new()
    }
}

impl Usage {
    pub const KEEP_DAYS: i64 = 30;
    pub const MAX_COUNT: i32 = 99_999_999;
    pub const MAX_VALUES: usize = 64;
    pub const FLUSH_TICKS: i32 = 300;

    pub fn new() -> Self {
        Self { days: Vec::new() }
    }

    pub fn days(&self) -> usize {
        self.days.len()
    }

    pub fn name(day: Date) -> String {
        format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
    }

    fn digits(s: &str) -> Option<i32> {
        let bytes = s.as_bytes();
        if bytes.is_empty() || bytes.len() > 8 {
            return None;
        }
        let mut value = 0i32;
        for &b in bytes {
            if !b.is_ascii_digit() {
                return None;
            }
            value = value * 10 + (b - b'0') as i32;
        }
        Some(value)
    }

    pub fn try_name(name: &str) -> Option<Date> {
        let b = name.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let y = Self::digits(&name[0..4])?;
        let m = Self::digits(&name[5..7])? as u32;
        let d = Self::digits(&name[8..10])? as u32;
        if y < 2000 {
            return None;
        }
        Date::new(y, m, d)
    }

    pub fn is_version(s: &str) -> bool {
        if s.len() < 5 || s.len() > 11 {
            return false;
        }
        let mut count = 0;
        for part in s.split('.') {
            count += 1;
            if part.len() > 3 || Self::digits(part).is_none() {
                return false;
            }
        }
        count == 3
    }

    pub fn load(&mut self, name: &str, data: &str) -> bool {
        let Some(date) = Self::try_name(name) else {
            return false;
        };
        if data.len() > 60 {
            return false;
        }
        let parts: Vec<&str> = data.split(' ').collect();
        if parts.len() != 5 || !Self::is_version(parts[0]) {
            return false;
        }
        let (Some(words), Some(flips), Some(toggles), Some(restores)) = (
            Self::digits(parts[1]),
            Self::digits(parts[2]),
            Self::digits(parts[3]),
            Self::digits(parts[4]),
        ) else {
            return false;
        };
        if self.find(date).is_some() {
            return false;
        }
        self.insert(Day {
            date,
            version: parts[0].to_string(),
            words,
            flips,
            toggles,
            restores,
        });
        true
    }

    fn find(&self, date: Date) -> Option<usize> {
        self.days.iter().position(|d| d.date == date)
    }

    fn insert(&mut self, day: Day) {
        let at = self.days.iter().take_while(|d| d.date < day.date).count();
        self.days.insert(at, day);
    }

    fn sum(have: i32, more: i32) -> i32 {
        if more <= 0 {
            return have;
        }
        let n = (have as i64) + (more as i64);
        if n > Self::MAX_COUNT as i64 {
            Self::MAX_COUNT
        } else {
            n as i32
        }
    }

    pub fn add(
        &mut self,
        today: Date,
        version: &str,
        words: i32,
        flips: i32,
        toggles: i32,
        restores: i32,
    ) {
        if !Self::is_version(version) {
            return;
        }
        if let Some(at) = self.find(today) {
            let d = &mut self.days[at];
            d.version.clear();
            d.version.push_str(version);
            d.words = Self::sum(d.words, words);
            d.flips = Self::sum(d.flips, flips);
            d.toggles = Self::sum(d.toggles, toggles);
            d.restores = Self::sum(d.restores, restores);
        } else {
            self.insert(Day {
                date: today,
                version: version.to_string(),
                words: Self::sum(0, words),
                flips: Self::sum(0, flips),
                toggles: Self::sum(0, toggles),
                restores: Self::sum(0, restores),
            });
        }
    }

    pub fn row(&self, day: Date) -> Option<String> {
        let d = &self.days[self.find(day)?];
        Some(format!(
            "{} {} {} {} {}",
            d.version, d.words, d.flips, d.toggles, d.restores
        ))
    }

    pub fn expire(&mut self, today: Date) -> Vec<String> {
        let first = today.add_days(1 - Self::KEEP_DAYS);
        let last = today.add_days(1);
        let mut gone = Vec::new();
        for i in (0..self.days.len()).rev() {
            let d = self.days[i].date;
            if d >= first && d <= last {
                continue;
            }
            gone.push(Self::name(d));
            self.days.remove(i);
        }
        gone
    }

    pub fn summary(&self, version: &str) -> String {
        let mut sb = String::with_capacity(1600);
        let v = if Self::is_version(version) { version } else { "?" };
        sb.push_str("vietype ");
        sb.push_str(v);
        sb.push_str(", số liệu sử dụng\r\n");
        sb.push_str("Chỉ là số đếm: không có phím, không có chữ, không có tên chương trình.\r\n");
        if self.days.is_empty() {
            sb.push_str("Chưa có số liệu.\r\n");
            return sb;
        }
        sb.push_str("ngày, bản, số chữ, Shift hai lần, Ctrl+Shift, tự trả phím\r\n");
        let mut words = 0i64;
        let mut flips = 0i64;
        for d in &self.days {
            sb.push_str(&format!(
                "{}, {}, {}, {}, {}, {}\r\n",
                Self::name(d.date),
                d.version,
                d.words,
                d.flips,
                d.toggles,
                d.restores
            ));
            words += d.words as i64;
            flips += d.flips as i64;
        }
        sb.push_str(&self.total());
        sb.push_str("\r\n");
        if words > 0 {
            let r = flips * 10000 / words;
            sb.push_str(&format!(
                "Shift hai lần trên 100 chữ: {}.{:02}\r\n",
                r / 100,
                r % 100
            ));
        }
        sb
    }

    pub fn total(&self) -> String {
        if self.days.is_empty() {
            return "Chưa có số liệu.".to_string();
        }
        let mut words = 0i64;
        let mut flips = 0i64;
        let mut toggles = 0i64;
        let mut restores = 0i64;
        for d in &self.days {
            words += d.words as i64;
            flips += d.flips as i64;
            toggles += d.toggles as i64;
            restores += d.restores as i64;
        }
        format!(
            "Tổng {} ngày: {} chữ, {} lần Shift hai lần, {} lần Ctrl+Shift, {} lần tự trả phím.",
            self.days.len(),
            words,
            flips,
            toggles,
            restores
        )
    }
}
