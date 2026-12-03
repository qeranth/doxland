use super::Fault;
use crate::limits::{PREVIEW_CELL_CHARS_MAX, PREVIEW_COLUMNS_MAX, PREVIEW_ROWS_MAX};
use crate::types::{Delimiter, ErrorCode};

pub(crate) const COLUMNS_MAX: usize = 1_000;
const SNIFF_LINES: usize = 50;
const SAMPLE_ROWS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Csv {
    pub(crate) delimiter: Delimiter,
    pub(crate) columns: usize,
    pub(crate) records: usize,
    pub(crate) consistent: usize,
    pub(crate) single_field: usize,
    pub(crate) quoted: usize,
    pub(crate) fault: Option<Fault>,
    pub(crate) header: bool,
    pub(crate) head: Option<Vec<String>>,
    pub(crate) body: Vec<Vec<String>>,
    pub(crate) numeric_columns: usize,
    pub(crate) words_per_cell_x10: usize,
    pub(crate) empty_columns: usize,
    pub(crate) code_cells: usize,
    pub(crate) end: usize,
}

impl Csv {
    pub(crate) fn rows(&self) -> usize {
        self.records.saturating_sub(usize::from(self.header))
    }

    pub(crate) fn truncated(&self) -> bool {
        self.rows() > self.body.len() || self.columns > PREVIEW_COLUMNS_MAX
    }
}

fn byte(delimiter: Delimiter) -> u8 {
    match delimiter {
        Delimiter::Comma => b',',
        Delimiter::Semicolon => b';',
        Delimiter::Tab => b'\t',
        Delimiter::Pipe => b'|',
    }
}

#[derive(Debug, Clone, Copy)]
struct Field {
    start: usize,
    end: usize,
    quoted: bool,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    delimiter: u8,
}

impl Reader<'_> {
    fn skip_blank_lines(&mut self) {
        loop {
            let rest = &self.bytes[self.at.min(self.bytes.len())..];
            let line_end = rest.iter().position(|b| *b == b'\n');
            let line = &rest[..line_end.unwrap_or(rest.len())];
            if !line.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r')) || rest.is_empty() {
                return;
            }
            let Some(end) = line_end else {
                self.at = self.bytes.len();
                return;
            };
            self.at += end + 1;
        }
    }

    fn quoted(&mut self) -> Result<Field, Fault> {
        let open = self.at;
        self.at += 1;
        loop {
            let rest = &self.bytes[self.at.min(self.bytes.len())..];
            let Some(found) = rest.iter().position(|b| *b == b'"') else {
                return Err(Fault {
                    offset: open,
                    code: ErrorCode::UnclosedQuote,
                });
            };
            self.at += found + 1;
            if self.bytes.get(self.at) == Some(&b'"') {
                self.at += 1;
                continue;
            }
            let end = self.at - 1;
            let next = self.bytes.get(self.at).copied();
            let next_ok = match next {
                None | Some(b'\n') => true,
                Some(b'\r') => matches!(self.bytes.get(self.at + 1), None | Some(b'\n')),
                Some(b) => b == self.delimiter,
            };
            if !next_ok {
                return Err(Fault {
                    offset: self.at,
                    code: ErrorCode::BadQuote,
                });
            }
            return Ok(Field {
                start: open + 1,
                end,
                quoted: true,
            });
        }
    }

    fn plain(&mut self) -> Result<Field, Fault> {
        let start = self.at;
        while let Some(&b) = self.bytes.get(self.at) {
            if b == self.delimiter || b == b'\n' {
                break;
            }
            if b == b'"' {
                return Err(Fault {
                    offset: self.at,
                    code: ErrorCode::BadQuote,
                });
            }
            self.at += 1;
        }
        let mut end = self.at;
        if end > start
            && self.bytes[end - 1] == b'\r'
            && self.bytes.get(self.at) != Some(&self.delimiter)
        {
            end -= 1;
        }
        Ok(Field {
            start,
            end,
            quoted: false,
        })
    }

    fn record(&mut self, fields: &mut Vec<Field>) -> Result<bool, Fault> {
        fields.clear();
        self.skip_blank_lines();
        if self.at >= self.bytes.len() {
            return Ok(false);
        }
        loop {
            let field = if self.bytes.get(self.at) == Some(&b'"') {
                self.quoted()?
            } else {
                self.plain()?
            };
            if fields.len() < COLUMNS_MAX + 1 {
                fields.push(field);
            }
            match self.bytes.get(self.at) {
                Some(&b) if b == self.delimiter => self.at += 1,
                Some(b'\r') => {
                    self.at += 1;
                    if self.bytes.get(self.at) == Some(&b'\n') {
                        self.at += 1;
                    }
                    break;
                }
                Some(b'\n') => {
                    self.at += 1;
                    break;
                }
                _ => break,
            }
        }
        Ok(true)
    }
}

pub(crate) fn sniff(text: &str) -> Option<Delimiter> {
    let mut best: Option<(usize, Delimiter)> = None;
    for delimiter in Delimiter::ALL {
        let mut reader = Reader {
            bytes: text.as_bytes(),
            at: 0,
            delimiter: byte(*delimiter),
        };
        let mut counts: Vec<usize> = Vec::with_capacity(SNIFF_LINES);
        let mut fields = Vec::new();
        while counts.len() < SNIFF_LINES && matches!(reader.record(&mut fields), Ok(true)) {
            counts.push(fields.len());
        }
        counts.sort_unstable();
        let mode = counts
            .chunk_by(|a, b| a == b)
            .filter(|run| run[0] >= 2 && run[0] <= COLUMNS_MAX)
            .map(<[usize]>::len)
            .max()
            .unwrap_or(0);
        if mode > 0 && best.is_none_or(|(score, _)| mode > score) {
            best = Some((mode, *delimiter));
        }
    }
    best.map(|(_, delimiter)| delimiter)
}

fn unquote(text: &str, field: Field) -> String {
    let raw = &text[field.start..field.end];
    let mut out = String::with_capacity(raw.len().min(PREVIEW_CELL_CHARS_MAX * 4));
    let mut chars = 0usize;
    let mut iter = raw.chars().peekable();
    while let Some(c) = iter.next() {
        let c = match c {
            '"' if field.quoted && iter.peek() == Some(&'"') => {
                iter.next();
                '"'
            }
            '\r' | '\n' => ' ',
            other => other,
        };
        if chars + 1 == PREVIEW_CELL_CHARS_MAX && iter.peek().is_some() {
            out.push('\u{2026}');
            return out;
        }
        out.push(c);
        chars += 1;
    }
    out
}

pub(crate) fn numeric(cell: &str) -> bool {
    let body = cell.trim();
    let body = body.strip_prefix(['-', '+']).unwrap_or(body);
    let body = body.strip_suffix('%').unwrap_or(body);
    let mut digits = 0usize;
    let mut separators = 0usize;
    for b in body.bytes() {
        match b {
            b'0'..=b'9' => digits += 1,
            b'.' | b',' => separators += 1,
            _ => return false,
        }
    }
    digits > 0 && separators <= 1
}

struct Sample {
    rows: Vec<Vec<String>>,
}

fn header_rule(first: &[String], sample: &Sample) -> (bool, usize) {
    let columns = first.len().min(PREVIEW_COLUMNS_MAX);
    let mut numeric_columns = 0usize;
    let mut shorter = 0usize;
    for (column, head) in first.iter().enumerate().take(columns) {
        let cells: Vec<&String> = sample
            .rows
            .iter()
            .filter_map(|row| row.get(column))
            .collect();
        if cells.is_empty() {
            continue;
        }
        let numbers = cells.iter().filter(|cell| numeric(cell)).count();
        if numbers * 5 >= cells.len() * 4 {
            numeric_columns += 1;
        }
        let mut lengths: Vec<usize> = cells.iter().map(|cell| cell.chars().count()).collect();
        lengths.sort_unstable();
        if head.chars().count() < lengths[lengths.len() / 2] {
            shorter += 1;
        }
    }
    let mut distinct: Vec<&String> = first.iter().collect();
    distinct.sort_unstable();
    let unique = distinct.windows(2).all(|w| w[0] != w[1]);
    let plain = first
        .iter()
        .all(|cell| !cell.trim().is_empty() && !numeric(cell));
    let header = unique
        && plain
        && !sample.rows.is_empty()
        && (numeric_columns > 0 || shorter * 2 > columns);
    (header, numeric_columns)
}

fn cell_shapes(csv: &mut Csv, first: &Vec<String>, sample: &Sample) {
    let all_rows: Vec<&Vec<String>> = std::iter::once(first).chain(sample.rows.iter()).collect();
    for column in 0..first.len() {
        let empty = all_rows
            .iter()
            .filter(|row| row.get(column).is_none_or(|cell| cell.trim().is_empty()))
            .count();
        if empty * 10 >= all_rows.len() * 8 {
            csv.empty_columns += 1;
        }
    }
    csv.code_cells = all_rows
        .iter()
        .flat_map(|row| row.iter())
        .filter(|cell| cell.contains(['(', ')', '{', '}', '=', '<', '>']) && !numeric(cell))
        .count();
}

pub(crate) fn parse(text: &str, delimiter: Delimiter) -> Csv {
    let mut reader = Reader {
        bytes: text.as_bytes(),
        at: 0,
        delimiter: byte(delimiter),
    };
    let mut csv = Csv {
        delimiter,
        columns: 0,
        records: 0,
        consistent: 0,
        single_field: 0,
        quoted: 0,
        fault: None,
        header: false,
        head: None,
        body: Vec::new(),
        numeric_columns: 0,
        words_per_cell_x10: 0,
        empty_columns: 0,
        code_cells: 0,
        end: 0,
    };
    let mut first: Vec<String> = Vec::new();
    let mut sample = Sample { rows: Vec::new() };
    let (mut words, mut cells) = (0usize, 0usize);
    let mut fields = Vec::new();
    loop {
        match reader.record(&mut fields) {
            Ok(true) => {}
            Ok(false) => break,
            Err(fault) => {
                csv.fault.get_or_insert(fault);
                break;
            }
        }
        let row_start = fields
            .first()
            .map_or(reader.at, |f| f.start.saturating_sub(usize::from(f.quoted)));
        if fields.len() > COLUMNS_MAX {
            csv.fault.get_or_insert(Fault {
                offset: row_start,
                code: ErrorCode::FieldCount,
            });
            break;
        }
        csv.records += 1;
        csv.quoted += fields.iter().filter(|f| f.quoted).count();
        if fields.len() < 2 {
            csv.single_field += 1;
        }
        if csv.records == 1 {
            csv.columns = fields.len();
            first = fields
                .iter()
                .take(PREVIEW_COLUMNS_MAX)
                .map(|f| unquote(text, *f))
                .collect();
        } else if sample.rows.len() < SAMPLE_ROWS {
            let row: Vec<String> = fields
                .iter()
                .take(PREVIEW_COLUMNS_MAX)
                .map(|f| unquote(text, *f))
                .collect();
            for (cell, field) in row.iter().zip(fields.iter()) {
                if !field.quoted {
                    words += cell.split_whitespace().count();
                    cells += 1;
                }
            }
            sample.rows.push(row);
        }
        if fields.len() == csv.columns {
            csv.consistent += 1;
        } else {
            csv.fault.get_or_insert(Fault {
                offset: row_start,
                code: ErrorCode::FieldCount,
            });
        }
        csv.end = reader.at;
    }
    csv.words_per_cell_x10 = (words * 10).checked_div(cells).unwrap_or(0);
    cell_shapes(&mut csv, &first, &sample);
    let (header, numeric_columns) = header_rule(&first, &sample);
    csv.header = header;
    csv.numeric_columns = numeric_columns;
    let mut rows = sample.rows;
    if header {
        csv.head = Some(first);
    } else if csv.records > 0 {
        rows.insert(0, first);
    }
    rows.truncate(PREVIEW_ROWS_MAX);
    csv.body = rows;
    csv
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn delimiters_are_sniffed_by_field_counts() {
        assert_eq!(sniff("a,b,c\n1,2,3\n4,5,6\n"), Some(Delimiter::Comma));
        assert_eq!(sniff("a;b\n1,5;2\n3,5;4\n"), Some(Delimiter::Semicolon));
        assert_eq!(sniff("a\tb\n1\t2\n"), Some(Delimiter::Tab));
        assert_eq!(sniff("a|b|c\n1|2|3\n"), Some(Delimiter::Pipe));
        assert_eq!(sniff("just words\nmore words\n"), None);
    }

    #[test]
    fn records_follow_rfc_4180() {
        let csv = parse(
            "name,qty,note\napple,3,\"red, \"\"sweet\"\"\"\npear,10,\"two\nlines\"\n",
            Delimiter::Comma,
        );
        assert_eq!(csv.fault, None);
        assert_eq!((csv.columns, csv.records, csv.consistent), (3, 3, 3));
        assert!(csv.header);
        assert_eq!(
            csv.head.as_deref(),
            Some(&["name".to_owned(), "qty".to_owned(), "note".to_owned()][..])
        );
        assert_eq!(csv.body[0][2], "red, \"sweet\"");
        assert_eq!(csv.body[1][2], "two lines");
        assert_eq!(csv.numeric_columns, 1);
        assert_eq!(csv.rows(), 2);
        assert!(!csv.truncated());
    }

    #[test]
    fn quote_and_count_errors_are_located() {
        let unclosed = parse("a,b\n1,\"2\n", Delimiter::Comma);
        assert_eq!(
            unclosed.fault,
            Some(Fault {
                offset: 6,
                code: ErrorCode::UnclosedQuote
            })
        );
        let bad = parse("a,b\n1,\"2\"x\n", Delimiter::Comma);
        assert_eq!(
            bad.fault,
            Some(Fault {
                offset: 9,
                code: ErrorCode::BadQuote
            })
        );
        let inner = parse("a,b\n1,2\"3\n", Delimiter::Comma);
        assert_eq!(
            inner.fault,
            Some(Fault {
                offset: 7,
                code: ErrorCode::BadQuote
            })
        );
        let count = parse("a,b\n1,2\n3,4,5\n6,7\n", Delimiter::Comma);
        assert_eq!(
            count.fault,
            Some(Fault {
                offset: 8,
                code: ErrorCode::FieldCount
            })
        );
        assert_eq!((count.records, count.consistent), (4, 3));
    }

    #[test]
    fn headers_need_distinct_labels_and_typed_columns() {
        assert!(!parse("1,2\n3,4\n5,6\n", Delimiter::Comma).header);
        assert!(!parse("a,a\n1,2\n3,4\n", Delimiter::Comma).header);
        assert!(!parse("red,green\nblue,black\nwhite,grey\n", Delimiter::Comma).header);
        assert!(
            parse(
                "id,label\n1,first thing\n2,second thing\n",
                Delimiter::Comma
            )
            .header
        );
    }

    #[test]
    fn preview_cells_are_cut_and_bounded() {
        let long = "x".repeat(500);
        let text = format!("a,b\n1,{long}\n");
        let csv = parse(&text, Delimiter::Comma);
        let cell = &csv.body.last().unwrap()[1];
        assert_eq!(cell.chars().count(), PREVIEW_CELL_CHARS_MAX);
        assert!(cell.ends_with('\u{2026}'));
        let wide: String = (0..30)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let csv = parse(&format!("{wide}\n{wide}\n"), Delimiter::Comma);
        assert_eq!(csv.columns, 30);
        assert!(csv.truncated());
        assert!(csv.body.iter().all(|row| row.len() <= PREVIEW_COLUMNS_MAX));
        let many: String = (0..100).fold(String::new(), |mut text, i| {
            let _ = writeln!(text, "{i},{i}");
            text
        });
        let csv = parse(&format!("k,v\n{many}"), Delimiter::Comma);
        assert_eq!(csv.body.len(), PREVIEW_ROWS_MAX);
        assert_eq!(csv.rows(), 100);
    }

    #[test]
    fn numbers_are_recognised() {
        for cell in ["1", "-2.5", "3,5", "+7", "12%", " 4 "] {
            assert!(numeric(cell), "{cell}");
        }
        for cell in ["", "x", "1.2.3", "1e5", "2026-01-02", "-"] {
            assert!(!numeric(cell), "{cell}");
        }
    }
}
