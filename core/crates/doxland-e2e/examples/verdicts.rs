use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).map_or_else(
        || {
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../cli/internal/e2e/testdata/rust-verdicts.json"
            ))
        },
        PathBuf::from,
    );
    doxland_e2e::verdicts::write(&path)
}
