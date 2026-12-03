use std::fmt::Write as _;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn clean(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect()
}

pub fn event(level: &str, event: &str, fields: &[(&str, &str)]) {
    let mut line = format!("level={} event={}", clean(level), clean(event));
    for (key, value) in fields {
        line.push(' ');
        line.push_str(&clean(key));
        line.push('=');
        line.push_str(&clean(value));
    }
    line.push('\n');
    let _ = std::io::stderr().lock().write_all(line.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn values_cannot_forge_fields() {
        assert_eq!(clean("a b\nc=\"d\""), "a_b_c=_d_");
        assert_eq!(clean(&"x".repeat(200)).len(), 96);
    }
}
