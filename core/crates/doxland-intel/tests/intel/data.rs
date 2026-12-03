use std::fmt::Write;

use doxland_intel::{Block, Data, DataError, Delimiter, ErrorCode, Format, Kind, View};

use crate::common::run;

fn data(content: &str) -> Data {
    let document = run(content, "", View::Auto);
    assert_eq!(document.kind, Kind::Data, "{content}");
    assert_eq!(document.blocks.len(), 1, "{content}");
    let Some(Block::Data(data)) = document.blocks.into_iter().next() else {
        panic!("expected one data block: {content}");
    };
    data
}

fn error(content: &str) -> (Format, u32, u32, ErrorCode) {
    let block = data(content);
    assert!(!block.valid);
    let DataError { line, column, code } = block.error.unwrap();
    (block.format, line, column, code)
}

fn rows(bad: Option<(&str, &str)>) -> String {
    let mut text = String::from("name,qty,price\n");
    for i in 1..25 {
        let row = format!("item{i},{i},{i}.50");
        match bad {
            Some((from, to)) if row == from => writeln!(text, "{to}"),
            _ => writeln!(text, "{row}"),
        }
        .unwrap();
    }
    text
}

#[test]
fn valid_documents_of_every_format_are_data() {
    let json =
        data("{\n  \"a\": [1, -2.5e3, true, null],\n  \"b\": \"\\u00e9\\ud83d\\ude00\"\n}\n");
    assert_eq!(
        (json.format, json.valid, json.error),
        (Format::Json, true, None)
    );
    let xml = data(
        "<?xml version=\"1.0\"?>\n<root>\n  <item a=\"1\">&lt;&amp;&#65;&#x42;</item>\n  <!-- note -->\n  <![CDATA[ <x> ]]>\n</root>\n",
    );
    assert_eq!((xml.format, xml.valid), (Format::Xml, true));
    let yaml =
        data("---\nname: doxland\nversion: 1\nitems:\n  - a\n  - b\nnested:\n  key: value\n");
    assert_eq!((yaml.format, yaml.valid), (Format::Yaml, true));
    let csv = data(&rows(None));
    assert_eq!((csv.format, csv.valid), (Format::Csv, true));
    assert!(csv.lines.is_empty());
    let table = csv.table.unwrap();
    assert_eq!(
        (table.delimiter, table.header, table.columns, table.rows),
        (Delimiter::Comma, true, 3, 24)
    );
    assert_eq!(table.head.unwrap(), ["name", "qty", "price"]);
    assert_eq!(table.body[0], ["item1", "1", "1.50"]);
    let tsv = data("name\tqty\tprice\napple\t3\t1.20\npear\t4\t2.10\nplum\t5\t0.90\n");
    assert_eq!(tsv.format, Format::Tsv);
    assert_eq!(tsv.table.unwrap().delimiter, Delimiter::Tab);
}

#[test]
fn json_errors_are_located_exactly() {
    use ErrorCode::*;
    let cases = [
        (
            "{\n  \"a\": 1,\n  \"b\": [1, 2,],\n  \"c\": \"x\"\n}\n",
            3,
            14,
            UnexpectedCharacter,
        ),
        (
            "{\n  \"ö\": 1,\n  \"ü\": [1, 2,],\n  \"c\": 3\n}\n",
            3,
            14,
            UnexpectedCharacter,
        ),
        (
            "{\n  \"a\": 1,\n  \"b\": 012,\n  \"c\": 3\n}\n",
            3,
            8,
            InvalidNumber,
        ),
        (
            "{\n  \"a\": 1,\n  \"b\": \"x\\qy\",\n  \"c\": 3\n}\n",
            3,
            10,
            InvalidEscape,
        ),
        (
            "{\n  \"a\": 1,\n  \"b\": \"\\ud800x\",\n  \"c\": 3\n}\n",
            3,
            9,
            InvalidEscape,
        ),
        (
            "{\n  \"a\": 1,\n  \"b\": \"x\ty\",\n  \"c\": 3\n}\n",
            3,
            10,
            ControlCharacter,
        ),
        (
            "{\n  \"a\": 1,\n  // note\n  \"c\": 3\n}\n",
            3,
            3,
            UnexpectedCharacter,
        ),
        (
            "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": [1,\n",
            4,
            11,
            UnexpectedEnd,
        ),
        (
            "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n{}\n",
            6,
            1,
            TrailingContent,
        ),
    ];
    for (content, line, column, code) in cases {
        assert_eq!(
            error(content),
            (Format::Json, line, column, code),
            "{content}"
        );
    }
    let deep = format!(
        "{{\n  \"a\": 1,\n  \"b\": {}{},\n  \"c\": 3\n}}\n",
        "[".repeat(70),
        "]".repeat(70)
    );
    assert_eq!(error(&deep), (Format::Json, 3, 71, Depth));
}

#[test]
fn xml_errors_are_located_and_entities_are_never_expanded() {
    use ErrorCode::*;
    let head = "<?xml version=\"1.0\"?>\n";
    let cases = [
        ("<root>\n  <item>x</itme>\n</root>\n", 3, 10, MismatchedTag),
        ("<root>\n  <item>x\n</root>\n", 4, 1, MismatchedTag),
        (
            "<root>\n  <item a=1>x</item>\n</root>\n",
            3,
            11,
            BadAttribute,
        ),
        (
            "<root>\n  <item a=\"1\" a=\"2\">x</item>\n</root>\n",
            3,
            3,
            DuplicateAttribute,
        ),
        (
            "<root>\n  <item>&nbsp;</item>\n</root>\n",
            3,
            9,
            BadReference,
        ),
        (
            "<root>\n  <item/>\n</root>\n<extra/>\n",
            5,
            1,
            TrailingContent,
        ),
    ];
    for (body, line, column, code) in cases {
        let content = format!("{head}{body}");
        assert_eq!(
            error(&content),
            (Format::Xml, line, column, code),
            "{content}"
        );
    }
    let laughs = format!(
        "{head}<!DOCTYPE lolz [\n <!ENTITY lol \"lol\">\n <!ENTITY lol2 \"{}\">\n <!ENTITY lol3 \"{}\">\n]>\n<lolz>&lol3;</lolz>\n",
        "&lol;".repeat(10),
        "&lol2;".repeat(10)
    );
    assert_eq!(error(&laughs), (Format::Xml, 7, 7, BadReference));
}

#[test]
fn yaml_structure_errors_are_located() {
    use ErrorCode::*;
    let cases = [
        ("---\nname: x\nitems:\n\t- a\n  - b\n", 4, 1, TabIndent),
        ("---\nname: x\nitems:\n  - a\n   - b\n", 5, 4, BadIndent),
        (
            "---\nname: \"x\nitems:\n  - a\n  - b\n",
            2,
            7,
            UnclosedQuote,
        ),
        (
            "---\nname: x\nitems: [a, b\nmore: 1\nother: 2\n",
            5,
            9,
            UnclosedFlow,
        ),
        ("---\nname: x\nitems:\n  - a\nname: y\n", 5, 1, DuplicateKey),
    ];
    for (content, line, column, code) in cases {
        assert_eq!(
            error(content),
            (Format::Yaml, line, column, code),
            "{content}"
        );
    }
    let keys: String = (0..12).fold(String::new(), |mut text, i| {
        writeln!(text, "k{i}: {i}").unwrap();
        text
    });
    let deep = format!(
        "---\nname: x\nitems: {}{}\n{keys}",
        "[".repeat(65),
        "]".repeat(65)
    );
    assert_eq!(error(&deep), (Format::Yaml, 3, 72, Depth));
}

#[test]
fn csv_errors_are_located() {
    use ErrorCode::*;
    assert_eq!(
        error(&rows(Some(("item5,5,5.50", "item5,5")))),
        (Format::Csv, 6, 1, FieldCount)
    );
    assert_eq!(
        error(&rows(Some(("item5,5,5.50", "it\"em5,5,5.50")))),
        (Format::Csv, 6, 3, BadQuote)
    );
    let unclosed = format!("{}\"item25,25,25.50\n", rows(None));
    assert_eq!(error(&unclosed), (Format::Csv, 26, 1, UnclosedQuote));
}

#[test]
fn previews_are_bounded_plain_strings() {
    let mut wide = String::new();
    for row in 0..80 {
        let cells: Vec<String> = (0..30).map(|column| format!("r{row}c{column}")).collect();
        writeln!(wide, "{}", cells.join(",")).unwrap();
    }
    let table = data(&wide).table.unwrap();
    assert_eq!(table.columns, 30);
    assert!(table.truncated);
    assert!(table.body.len() <= 50 && table.body.iter().all(|row| row.len() <= 20));
    let long = format!("a,b\n{},1\nx,2\ny,3\n", "z".repeat(500));
    let table = data(&long).table.unwrap();
    let cell = &table.body[0][0];
    assert_eq!(cell.chars().count(), 200);
    assert!(cell.ends_with('…'));
    let quoted = data("name,qty\n\"say \"\"hi\"\"\",1\n\"bread, rye\",2\n\"milk\",3\n\"eggs\",4\n")
        .table
        .unwrap();
    assert_eq!(quoted.body[0], ["say \"hi\"", "1"]);
    assert_eq!(quoted.body[1], ["bread, rye", "2"]);
}
