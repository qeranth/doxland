use core::fmt::Write;

use super::{Diff, Hunk, Line};
use crate::json::push_string;

fn number(out: &mut String, value: usize) {
    let _ = write!(out, "{value}");
}

fn optional(out: &mut String, value: Option<usize>) {
    match value {
        Some(value) => number(out, value),
        None => out.push_str("null"),
    }
}

fn line(out: &mut String, line: &Line<'_>) {
    out.push_str("[\"");
    out.push_str(line.kind.as_str());
    out.push_str("\",");
    optional(out, line.old);
    out.push(',');
    optional(out, line.new);
    out.push_str(",[");
    for (index, segment) in line.segments.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("[\"");
        out.push(segment.class.code());
        out.push_str("\",");
        push_string(out, segment.text);
        out.push(']');
    }
    out.push_str("],");
    out.push_str(if line.cut { "true" } else { "false" });
    out.push(']');
}

fn hunk(out: &mut String, hunk: &Hunk<'_>) {
    out.push_str("{\"old_start\":");
    number(out, hunk.old_start);
    out.push_str(",\"old_count\":");
    number(out, hunk.old_count);
    out.push_str(",\"new_start\":");
    number(out, hunk.new_start);
    out.push_str(",\"new_count\":");
    number(out, hunk.new_count);
    out.push_str(",\"lines\":[");
    for (index, entry) in hunk.lines.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        line(out, entry);
    }
    out.push_str("]}");
}

pub(crate) fn body(diff: &Diff<'_>) -> String {
    let mut out = String::with_capacity(256);
    out.push_str("\"mode\":\"");
    out.push_str(diff.mode.as_str());
    out.push_str("\",\"identical\":");
    out.push_str(if diff.identical { "true" } else { "false" });
    out.push_str(",\"stats\":{\"added\":");
    number(&mut out, diff.stats.added);
    out.push_str(",\"removed\":");
    number(&mut out, diff.stats.removed);
    out.push_str(",\"unchanged\":");
    number(&mut out, diff.stats.unchanged);
    out.push_str("},\"hunks\":[");
    for (index, entry) in diff.hunks.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        hunk(&mut out, entry);
    }
    out.push_str("],\"truncated\":");
    out.push_str(if diff.truncated { "true" } else { "false" });
    out
}

pub fn with_revisions(from: u32, to: u32, body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 32);
    let _ = write!(out, "{{\"from\":{from},\"to\":{to},{body}}}");
    out
}
