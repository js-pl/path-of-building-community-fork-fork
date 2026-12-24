//! The currency exchange's item ids with their names, from upstream's
//! `Data/CurrencyNames.lua`, one `id<tab>name` per line

use lua::{Key, Value};
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let up = dir.join("../../upstream/PathOfBuilding/src");
    let table = importer::Importer::new(&up)
        .load1("Data/CurrencyNames", vec![])
        .unwrap_or_else(|e| panic!("Data/CurrencyNames.lua: {e}"));
    let Value::Table(table) = table else {
        panic!("Data/CurrencyNames.lua gives no table");
    };
    let mut lines: Vec<String> = table
        .entries()
        .into_iter()
        .map(|(k, v)| match (k, v) {
            (Key::Str(id), Value::Str(name)) => {
                format!("{}\t{}\n", id.to_str_lossy(), name.to_str_lossy())
            }
            (k, _) => panic!("Data/CurrencyNames.lua: unexpected entry {k:?}"),
        })
        .collect();
    lines.sort();
    std::fs::write(out.join("currency_names.tsv"), lines.concat()).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    println!(
        "cargo:rerun-if-changed={}",
        up.join("Data/CurrencyNames.lua").display()
    );
}
