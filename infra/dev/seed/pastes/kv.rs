use std::collections::BTreeMap;

fn parse(input: &str) -> Result<BTreeMap<&str, &str>, String> {
    let mut map = BTreeMap::new();
    for (n, line) in input.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| format!("line {}: expected key=value", n + 1))?;
        map.insert(k.trim(), v.trim());
    }
    Ok(map)
}

fn main() {
    match parse("host = localhost\nport=5432\n") {
        Ok(map) => println!("{map:?}"),
        Err(e) => eprintln!("{e}"),
    }
}
