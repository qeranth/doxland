use serde::Serializer;
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime, UtcOffset};

pub fn seconds(at: OffsetDateTime) -> String {
    let t = at.to_offset(UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

pub fn millis(at: OffsetDateTime) -> String {
    let t = at.to_offset(UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

pub fn micros(at: OffsetDateTime) -> String {
    let t = at.to_offset(UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.microsecond()
    )
}

pub fn parse(value: &str) -> Option<OffsetDateTime> {
    if value.len() > 40 {
        return None;
    }
    OffsetDateTime::parse(value, &Rfc3339).ok()
}

pub fn ser<S: Serializer>(at: &OffsetDateTime, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&seconds(*at))
}

pub fn ser_opt<S: Serializer>(
    at: &Option<OffsetDateTime>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match at {
        Some(at) => serializer.serialize_str(&seconds(*at)),
        None => serializer.serialize_none(),
    }
}

pub fn ser_micros<S: Serializer>(at: &OffsetDateTime, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&micros(*at))
}

pub fn day(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

pub fn ser_day<S: Serializer>(date: &Date, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&day(*date))
}

pub fn ser_day_opt<S: Serializer>(date: &Option<Date>, serializer: S) -> Result<S::Ok, S::Error> {
    match date {
        Some(date) => serializer.serialize_str(&day(*date)),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;

    #[test]
    fn days_are_iso_dates() {
        assert_eq!(day(date!(2026 - 11 - 08)), "2026-11-08");
        assert_eq!(day(date!(0999 - 01 - 31)), "0999-01-31");
        let encoded = serde_json::to_value(Wrapped {
            day: date!(2026 - 02 - 03),
            seen: None,
        })
        .unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({"day": "2026-02-03", "seen": null})
        );
    }

    #[derive(serde::Serialize)]
    struct Wrapped {
        #[serde(serialize_with = "ser_day")]
        day: Date,
        #[serde(serialize_with = "ser_day_opt")]
        seen: Option<Date>,
    }

    #[test]
    fn formats_in_utc_with_fixed_precision() {
        let at = datetime!(2026-10-31 11:00:00.123456 +02:00);
        assert_eq!(seconds(at), "2026-10-31T09:00:00Z");
        assert_eq!(millis(at), "2026-10-31T09:00:00.123Z");
        assert_eq!(micros(at), "2026-10-31T09:00:00.123456Z");
    }

    #[test]
    fn parses_rfc3339_only() {
        assert_eq!(
            parse("2026-11-01T09:00:00Z"),
            Some(datetime!(2026-11-01 09:00:00 UTC))
        );
        assert!(parse("2026-11-01 09:00:00").is_none());
        assert!(parse("tomorrow").is_none());
    }
}
