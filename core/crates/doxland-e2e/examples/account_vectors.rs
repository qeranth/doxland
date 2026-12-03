use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args_os().nth(1).map_or_else(
        || {
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../docs/vectors"
            ))
        },
        PathBuf::from,
    );
    doxland_e2e::account_vectors::write(&dir)?;
    Ok(())
}
