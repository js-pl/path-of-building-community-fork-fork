//! `modLib.formatSourceMod`, which writes the buffs a build exports for its
//! party (`engine::party::format_source_mod`): every mod of upstream's mod
//! cache and of the skills' stat maps gives the live oracle's text, or its
//! error (`oracle/values.lua`'s `formattedMods`). A function's address,
//! which differs by process, is left out.

use engine::mods::convert::Converter;
use engine::party::{Flags, format_source_mod};
use equivalence::{lua_json, upstream_src};
use lua::Value;
use session::Session;

fn without_addresses(text: &str) -> String {
    engine::pat::gsub(text, "0x%x+", "0x")
}

/// An error without its source position
fn message(e: &str) -> &str {
    e.rsplit_once(": ").map_or(e, |(_, m)| m)
}

#[test]
fn formatted_mods_match_oracle() {
    let oracle = Session::oracle(&upstream_src()).unwrap_or_else(|e| panic!("{e}"));
    let req = r#"{"cmd":"oracleValue","fn":"formattedMods","params":{}}"#;
    let answer = oracle.request(req).unwrap_or_else(|e| panic!("{e}"));
    let answer = lua_json::answer(&answer).unwrap_or_else(|e| panic!("{e}"));
    let source = gamedata::Source::load(&upstream_src()).unwrap_or_else(|e| panic!("{e}"));
    let setup = source.setup().unwrap_or_else(|e| panic!("{e}"));
    let flags = Flags {
        mod_flags: &setup.mod_flags,
        keyword_flags: &setup.keyword_flags,
    };
    let get = |v: &Value, k: &str| lua::rt::index(v, &Value::str(k)).unwrap_or_default();
    let text = |v: &Value| v.as_str().map(|s| s.to_str_lossy().into_owned());
    let (converter, mut failures) = (Converter::default(), Vec::new());
    let (mut texts, mut errors, mut malformed) = (0, 0, 0);
    for case in answer.as_table().expect("a list").array() {
        let (want, error) = (text(&get(&case, "text")), text(&get(&case, "error")));
        let source = get(&case, "mod");
        // Three stat map entries upstream wrote with arguments in the wrong
        // place are no mods the typed engine has
        if get(&source, "type").is_nil() || get(&source, "flags").as_table().is_some() {
            malformed += 1;
            continue;
        }
        let typed = converter.mod_(&source);
        let typed = typed.and_then(|m| format_source_mod(&m, &flags));
        let equal = match (&typed, &want, &error) {
            (Ok(t), Some(w), _) => {
                texts += 1;
                without_addresses(t) == without_addresses(w)
            }
            (Err(t), None, Some(w)) => {
                errors += 1;
                message(t) == message(w)
            }
            _ => false,
        };
        if !equal {
            failures.push(format!("typed {typed:?}, oracle {want:?} {error:?}"));
        }
    }
    eprintln!("{texts} texts and {errors} errors equal the oracle's, {malformed} malformed");
    assert!(texts > 1000, "the oracle formatted {texts} mods");
    let n = failures.len();
    failures.truncate(30);
    assert!(n == 0, "{n} mods differ:\n{}", failures.join("\n"));
}
