#![cfg(feature = "vectors")]
#![allow(clippy::unwrap_used)]

const COMMITTED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../cli/internal/e2e/testdata/rust-verdicts.json"
);

#[test]
fn committed_verdicts_match_the_reference() {
    let committed = std::fs::read_to_string(COMMITTED).unwrap();
    assert!(
        committed == doxland_e2e::verdicts::render().unwrap(),
        "cli/internal/e2e/testdata/rust-verdicts.json is stale: run cargo run --release --features vectors --example verdicts"
    );
}
