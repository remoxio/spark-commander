//! Filters typed among the names: `ext:pdf size:>10mb dm:7d type:image file: folder:`.

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use std::time::SystemTime;

/// What the typed filters ask for; the rest of the text stays names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Typed {
    /// The names without the filters.
    pub names: String,
    /// Lower case, without the dot.
    pub extensions: Vec<String>,
    /// Bytes: more than, less than.
    pub size: (Option<u64>, Option<u64>),
    /// Changed at or after, and before.
    pub since: Option<SystemTime>,
    pub until: Option<SystemTime>,
    /// Some(true) files only, Some(false) folders only.
    pub files: Option<bool>,
    /// Tags each must have, lower case.
    pub tags: Vec<String>,
}

/// Words that are no filter, and a value not understood, stay names; an error says which.
pub fn parse(text: &str) -> Result<Typed, String> {
    let mut typed = Typed::default();
    let mut names = Vec::new();
    for word in text.split(' ').filter(|word| !word.is_empty()) {
        let Some((key, value)) = word.split_once(':') else {
            names.push(word);
            continue;
        };
        let bad = || crate::t!("search.error.typed", text = word);
        match key.to_ascii_lowercase().as_str() {
            "ext" => typed.extensions.extend(value.split(',').filter(|e| !e.is_empty()).map(|e| e.trim_start_matches('.').to_lowercase())),
            "type" => typed.extensions.extend(kind(value).ok_or_else(bad)?.iter().map(|e| e.to_string())),
            "size" => {
                let (more, less) = size(value).ok_or_else(bad)?;
                typed.size = (more.or(typed.size.0), less.or(typed.size.1));
            }
            "dm" => {
                let (since, until) = changed(value).ok_or_else(bad)?;
                typed.since = since.or(typed.since);
                typed.until = until.or(typed.until);
            }
            "tag" => typed.tags.extend(value.split(',').filter(|tag| !tag.is_empty()).map(str::to_lowercase)),
            "file" if value.is_empty() => typed.files = Some(true),
            "folder" if value.is_empty() => typed.files = Some(false),
            _ => names.push(word),
        }
    }
    typed.names = names.join(" ");
    Ok(typed)
}

/// `>10mb`, `<1k`, `5mb` (about it: within a tenth), or `empty`.
fn size(value: &str) -> Option<(Option<u64>, Option<u64>)> {
    let value = value.to_ascii_lowercase();
    if value == "empty" {
        return Some((None, Some(1)));
    }
    let (op, number) = match value.chars().next()? {
        '>' | '<' => value.split_at(1),
        _ => ("", value.as_str()),
    };
    let digits = number.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(number.len());
    let amount: f64 = number[..digits].parse().ok()?;
    let unit = match number[digits..].trim_end_matches('b').trim_end_matches('i') {
        "" => 1u64,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return None,
    };
    let bytes = (amount * unit as f64) as u64;
    Some(match op {
        ">" => (Some(bytes), None),
        "<" => (None, Some(bytes)),
        _ => (Some(bytes - bytes / 10), Some(bytes + bytes / 10 + 1)),
    })
}

/// `7d` `2w` `3m` `1y` `12h` back from now; `today`, `yesterday`; a day `2026-11-12`, a month `2026-11`, a year `2026`.
fn changed(value: &str) -> Option<(Option<SystemTime>, Option<SystemTime>)> {
    let now = Local::now();
    let midnight = |day: NaiveDate| -> Option<SystemTime> { Local.from_local_datetime(&day.and_hms_opt(0, 0, 0)?).earliest().map(Into::into) };
    let today = now.date_naive();
    match value.to_ascii_lowercase().as_str() {
        "today" => return Some((midnight(today), None)),
        "yesterday" => return Some((midnight(today.pred_opt()?), midnight(today))),
        _ => {}
    }
    let parts: Vec<&str> = value.split('-').collect();
    let number = |text: &str| text.parse::<u32>().ok();
    match parts[..] {
        [year, month, day] if year.len() == 4 => {
            let day = NaiveDate::from_ymd_opt(number(year)? as i32, number(month)?, number(day)?)?;
            return Some((midnight(day), midnight(day.succ_opt()?)));
        }
        [year, month] if year.len() == 4 => {
            let first = NaiveDate::from_ymd_opt(number(year)? as i32, number(month)?, 1)?;
            let next = first.checked_add_months(chrono::Months::new(1))?;
            return Some((midnight(first), midnight(next)));
        }
        [year] if year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()) => {
            let first = NaiveDate::from_ymd_opt(number(year)? as i32, 1, 1)?;
            return Some((midnight(first), midnight(first.with_year(first.year() + 1)?)));
        }
        _ => {}
    }
    let count: i64 = value[..value.len().checked_sub(1)?].parse().ok()?;
    let back = match value.chars().last()?.to_ascii_lowercase() {
        'h' => Duration::hours(count),
        'd' => Duration::days(count),
        'w' => Duration::weeks(count),
        'm' => Duration::days(30 * count),
        'y' => Duration::days(365 * count),
        _ => return None,
    };
    Some((Some((now - back).into()), None))
}

/// The extensions of `type:`.
fn kind(value: &str) -> Option<&'static [&'static str]> {
    Some(match value.to_ascii_lowercase().as_str() {
        "image" | "picture" | "photo" => &[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif", "jxl", "svg", "ico", "raw", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "psd",
        ],
        "video" => &["mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "mpg", "mpeg", "flv", "3gp", "ts", "m2ts", "mts", "ogv", "vob"],
        "audio" | "music" => &["mp3", "flac", "wav", "aac", "m4a", "ogg", "oga", "opus", "wma", "aiff", "ape", "mka"],
        "document" | "doc" => &[
            "pdf", "doc", "docx", "odt", "rtf", "txt", "md", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp", "epub", "pages", "numbers", "key",
        ],
        "archive" => &["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "cab", "deb", "rpm", "dmg"],
        "code" => &[
            "rs", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "py", "js", "ts", "tsx", "jsx", "rb", "php", "swift", "sh", "ps1", "sql", "html", "css", "json", "toml", "yaml", "yml", "xml",
        ],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_filters_and_keeps_the_rest_as_names() {
        let typed = parse("report ext:pdf,.DOCX size:>10mb folder:x file:").unwrap();
        assert_eq!(typed.names, "report folder:x");
        assert_eq!(typed.extensions, ["pdf", "docx"]);
        assert_eq!(typed.size, (Some(10 << 20), None));
        assert_eq!(typed.files, Some(true));
        assert!(parse("type:image").unwrap().extensions.contains(&"heic".to_owned()));
        assert_eq!(parse("size:<1.5k").unwrap().size, (None, Some(1536)));
        assert_eq!(parse("size:10").unwrap().size, (Some(9), Some(12)));
        assert_eq!(parse("plain words").unwrap(), Typed { names: "plain words".into(), ..Typed::default() });
    }

    #[test]
    fn reads_when_changed() {
        let day = |y, m, d| Local.from_local_datetime(&NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(0, 0, 0).unwrap()).unwrap().into();
        let month = parse("dm:2026-11").unwrap();
        assert_eq!((month.since, month.until), (Some(day(2026, 11, 1)), Some(day(2026, 12, 1))));
        let one = parse("dm:2026-02-28").unwrap();
        assert_eq!((one.since, one.until), (Some(day(2026, 2, 28)), Some(day(2026, 3, 1))));
        let year = parse("dm:2025").unwrap();
        assert_eq!((year.since, year.until), (Some(day(2025, 1, 1)), Some(day(2026, 1, 1))));
        let week = parse("dm:7d").unwrap();
        let ago = SystemTime::now().duration_since(week.since.unwrap()).unwrap().as_secs();
        assert!((7 * 86400 - 5..=7 * 86400 + 5).contains(&ago));
    }

    #[test]
    fn says_which_filter_it_could_not_read() {
        assert!(parse("size:big").is_err());
        assert!(parse("dm:soon").is_err());
        assert!(parse("type:nonsense").is_err());
    }
}
