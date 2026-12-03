use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Number, Value};
use time::OffsetDateTime;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber, span};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::LogLevel;
use crate::timefmt;

pub const FIELD_MAX_BYTES: usize = 1024;
pub const FIELDS_MAX: usize = 48;
pub const REFUSAL_WINDOW: Duration = Duration::from_secs(10);
pub const REFUSAL_SUBJECTS_MAX: usize = 16_384;
const REFUSAL_KEY_MAX: usize = 160;

#[derive(Debug, Default)]
pub struct RefusalLog {
    seen: Mutex<HashMap<String, (Instant, u64)>>,
}

impl RefusalLog {
    pub fn admit(&self, class: &str, subject: &str, now: Instant) -> Option<u64> {
        let mut key = String::with_capacity(class.len() + subject.len() + 1);
        key.push_str(class);
        key.push('|');
        key.push_str(subject);
        key.truncate(REFUSAL_KEY_MAX);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((since, held)) = seen.get_mut(&key) {
            if now.saturating_duration_since(*since) < REFUSAL_WINDOW {
                *held = held.saturating_add(1);
                return None;
            }
            let suppressed = *held;
            *since = now;
            *held = 0;
            return Some(suppressed);
        }
        if seen.len() >= REFUSAL_SUBJECTS_MAX {
            seen.retain(|_, (since, _)| now.saturating_duration_since(*since) < REFUSAL_WINDOW);
        }
        if seen.len() < REFUSAL_SUBJECTS_MAX {
            seen.insert(key, (now, 0));
        }
        Some(0)
    }
}

pub fn refusals() -> &'static RefusalLog {
    static LOG: LazyLock<RefusalLog> = LazyLock::new(RefusalLog::default);
    &LOG
}

pub fn bounded(text: &str) -> String {
    if text.len() <= FIELD_MAX_BYTES {
        return text.to_owned();
    }
    let mut end = FIELD_MAX_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[derive(Debug, Default)]
struct Fields(Map<String, Value>);

impl Fields {
    fn put(&mut self, field: &Field, value: Value) {
        if self.0.len() < FIELDS_MAX || self.0.contains_key(field.name()) {
            self.0.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for Fields {
    fn record_f64(&mut self, field: &Field, value: f64) {
        if let Some(number) = Number::from_f64(value) {
            self.put(field, Value::Number(number));
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::Number(value.into()));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::Number(value.into()));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::Bool(value));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, Value::String(bounded(value)));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, Value::String(bounded(&format!("{value:?}"))));
    }
}

#[derive(Debug, Clone, Copy)]
pub struct JsonLayer {
    service: &'static str,
}

impl<S> Layer<S> for JsonLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(fields);
        }
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let mut extensions = span.extensions_mut();
            if let Some(fields) = extensions.get_mut::<Fields>() {
                values.record(fields);
            }
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let mut line = Map::new();
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                if let Some(fields) = span.extensions().get::<Fields>() {
                    for (key, value) in &fields.0 {
                        line.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        for (key, value) in fields.0 {
            let key = if key == "message" {
                "msg".to_owned()
            } else {
                key
            };
            line.insert(key, value);
        }
        line.entry("msg")
            .or_insert_with(|| Value::String(event.metadata().name().to_owned()));
        line.insert(
            "ts".to_owned(),
            Value::String(timefmt::millis(OffsetDateTime::now_utc())),
        );
        line.insert(
            "level".to_owned(),
            Value::String(level_name(*event.metadata().level()).to_owned()),
        );
        line.insert("service".to_owned(), Value::String(self.service.to_owned()));
        if let Ok(mut bytes) = serde_json::to_vec(&Value::Object(line)) {
            bytes.push(b'\n');
            if std::io::stderr().lock().write_all(&bytes).is_err() {
                metrics::counter!("doxland_core_log_write_errors_total").increment(1);
            }
        }
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

pub fn init(level: LogLevel) -> bool {
    let level = match level {
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
    };
    let filter = Targets::new()
        .with_target("doxland_core", level)
        .with_target("doxland_store", level)
        .with_default(LevelFilter::WARN.min(level));
    tracing_subscriber::registry()
        .with(JsonLayer { service: "core" }.with_filter(filter))
        .try_init()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_flood_writes_one_line_per_subject_and_window_with_a_count() {
        let log = RefusalLog::default();
        let start = Instant::now();
        assert_eq!(log.admit("paste_read", "a1", start), Some(0));
        for step in 1..=40 {
            assert_eq!(
                log.admit(
                    "paste_read",
                    "a1",
                    start + Duration::from_millis(step * 200)
                ),
                None
            );
        }
        assert_eq!(log.admit("paste_read", "b2", start), Some(0));
        assert_eq!(log.admit("search", "a1", start), Some(0));
        assert_eq!(
            log.admit(
                "paste_read",
                "a1",
                start + REFUSAL_WINDOW + Duration::from_secs(1)
            ),
            Some(40)
        );
        assert_eq!(
            log.admit("paste_read", "a1", start + REFUSAL_WINDOW * 3),
            Some(0)
        );
        let full = RefusalLog::default();
        for n in 0..REFUSAL_SUBJECTS_MAX {
            assert_eq!(full.admit("all", &n.to_string(), start), Some(0));
        }
        assert_eq!(full.admit("all", "late", start), Some(0));
        assert_eq!(full.admit("all", "late", start), Some(0));
        assert_eq!(full.admit("all", "later", start + REFUSAL_WINDOW), Some(0));
        assert_eq!(full.admit("all", "later", start + REFUSAL_WINDOW), None);
        assert!(full.seen.lock().unwrap().len() <= REFUSAL_SUBJECTS_MAX);
    }

    #[test]
    fn long_values_are_cut_at_a_character_boundary() {
        assert_eq!(bounded("short"), "short");
        let long = "é".repeat(FIELD_MAX_BYTES);
        let cut = bounded(&long);
        assert!(cut.len() <= FIELD_MAX_BYTES + '…'.len_utf8());
        assert!(cut.ends_with('…'));
        assert!(cut.trim_end_matches('…').chars().all(|c| c == 'é'));
        let exact = "a".repeat(FIELD_MAX_BYTES);
        assert_eq!(bounded(&exact), exact);
    }
}
