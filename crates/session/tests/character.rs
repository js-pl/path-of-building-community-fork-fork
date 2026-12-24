//! `importCharacter` gives upstream's build: made-up characters, which the
//! oracle makes from the corpus builds (`oracle/character.lua`), imported by
//! the typed engine and by upstream's Import tab, into a new build and into
//! others with each option. `CHARACTER_FILTER=<substring>` limits the
//! builds, `SESSION_ALL=1` takes all of them, `DUMP=<dir>` writes the last
//! saves that differ.

use serde_json::{Value as J, json};
use session::typed::TypedData;
use session::{Dispatcher, Session};
use std::path::PathBuf;
use std::sync::OnceLock;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn src() -> PathBuf {
    root().join("upstream/PathOfBuilding/src")
}

fn data() -> &'static TypedData {
    static DATA: OnceLock<TypedData> = OnceLock::new();
    DATA.get_or_init(|| TypedData::from_source(&src()).unwrap())
}

/// The generated corpus builds, by id
fn builds() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(root().join("corpus/generated"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| {
            let id = p.file_stem().unwrap().to_string_lossy().into_owned();
            (id, std::fs::read_to_string(p).unwrap())
        })
        .collect();
    out.sort();
    out
}

fn ask(s: &mut dyn FnMut(&str) -> Result<String, String>, req: &J, what: &str) -> J {
    let text = s(&req.to_string()).unwrap_or_else(|e| panic!("{what}: {e}"));
    let v: J = serde_json::from_str(&text).unwrap();
    assert!(v.get("error").is_none(), "{what}: {}", v["error"]);
    v["ok"].clone()
}

/// The two engines side by side
struct Both {
    typed: Dispatcher<'static>,
    oracle: Session,
}

impl Both {
    fn new() -> Both {
        Both {
            typed: Dispatcher::typed(data()),
            oracle: Session::oracle(&src()).unwrap_or_else(|e| panic!("{e}")),
        }
    }

    fn typed(&mut self, req: &J) -> J {
        ask(&mut |r| self.typed.request(r), req, "typed")
    }

    fn oracle(&mut self, req: &J) -> J {
        ask(&mut |r| self.oracle.request(r), req, "oracle")
    }

    fn both(&mut self, req: &J) -> J {
        self.oracle(req);
        self.typed(req)
    }

    /// A request that both answer or both refuse
    fn either(&mut self, req: &J) {
        let refused = |r: Result<String, String>| r.unwrap().starts_with("{\"error\"");
        let typed = refused(self.typed.request(&req.to_string()));
        let oracle = refused(self.oracle.request(&req.to_string()));
        assert_eq!(typed, oracle, "{req}");
    }

    /// A made-up character of a build
    fn character(&mut self, xml: &str, guardian: bool, clusters: bool) -> J {
        self.oracle(&json!({
            "cmd": "oracleCharacter", "xml": xml, "guardian": guardian, "withClusters": clusters,
        }))
    }

    /// Where the saved builds and the outputs differ
    fn compare(&mut self, what: &str, out: &mut Vec<String>) {
        let req = json!({ "cmd": "saveXml" });
        let (a, b) = (canon(&self.typed(&req)), canon(&self.oracle(&req)));
        if a != b {
            for (x, y) in a.iter().zip(&b).filter(|(x, y)| x != y).take(3) {
                out.push(format!("{what}: typed  {x}\n  oracle {y}"));
            }
            if a.len() != b.len() {
                out.push(format!("{what}: {} lines, oracle {}", a.len(), b.len()));
            }
            if let Ok(dir) = std::env::var("DUMP") {
                std::fs::write(format!("{dir}/typed.xml"), a.join("\n")).unwrap();
                std::fs::write(format!("{dir}/oracle.xml"), b.join("\n")).unwrap();
            }
        }
        let req = json!({ "cmd": "outputs" });
        let (a, b) = (self.typed(&req), self.oracle(&req));
        diff(&a, &b, what, out);
    }
}

/// A saved build's lines. `GetOrCreateGuardianItemSet` lists the set it makes
/// twice, so upstream saves it twice: the second is left out. The base lines
/// of an item's variants, in `pairs` order, are sorted
fn canon(save: &J) -> Vec<String> {
    let mut sets = Vec::new();
    let mut twice = false;
    let mut out = Vec::new();
    for l in save["xml"].as_str().unwrap().lines() {
        if l.trim().starts_with("<ItemSet ") {
            twice = sets.contains(&l);
            sets.push(l);
        }
        if !twice {
            out.push(l.to_string());
        }
        twice &= l.trim() != "</ItemSet>";
    }
    for run in out.chunk_by_mut(|a, b| [a, b].iter().all(|l| l.trim().starts_with("{variant:"))) {
        run.sort();
    }
    out
}

fn diff(a: &J, b: &J, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (J::Object(x), J::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                diff(&a[k.as_str()], &b[k.as_str()], &format!("{path}.{k}"), out);
            }
        }
        (J::Array(x), J::Array(y)) if x.len() == y.len() => {
            for (i, (x, y)) in x.iter().zip(y).enumerate() {
                diff(x, y, &format!("{path}[{i}]"), out);
            }
        }
        _ if a.as_f64().is_some() && a.as_f64() == b.as_f64() => {}
        _ if a == b => {}
        _ => out.push(format!("{path}: typed {a} oracle {b}")),
    }
}

/// The differences of `check`, from a fresh oracle when there are any:
/// upstream changes shared skill data for good (`ProcessSocketGroup` clears
/// a triggered granted skill's level cost), so the builds before can change
/// its answers
fn agree(d: &mut Both, check: impl Fn(&mut Both, &mut Vec<String>)) -> Vec<String> {
    let mut out = Vec::new();
    check(d, &mut out);
    if !out.is_empty() {
        *d = Both::new();
        out.clear();
        check(d, &mut out);
    }
    out
}

/// A character into a new build, again over the choices made since, again
/// with nothing cleared, then into `other` with the choice of options `n`
fn imports(d: &mut Both, character: &J, other: &str, n: usize, id: &str, out: &mut Vec<String>) {
    let passives = character.get("character").unwrap_or(character)["passives"].clone();
    let character = character.to_string();
    d.both(&json!({ "cmd": "importCharacter", "character": character, "new": true }));
    d.compare(&format!("{id} new"), out);
    // Its cluster jewels' nodes were allocated by their new ids
    if !passives["hashes_ex"].as_array().unwrap().is_empty() {
        let xml = d.typed(&json!({ "cmd": "saveXml" }))["xml"].to_string();
        let nodes = xml.split(" nodes=\\\"").nth(1).unwrap();
        let nodes = nodes.split('\\').next().unwrap().split(',');
        let ids = nodes.filter_map(|n| n.parse::<u32>().ok());
        assert!(ids.filter(|n| *n >= 65536).count() > 4, "{id}: {xml}");
    }
    for group in 1..4 {
        d.either(&json!({ "cmd": "setSocketGroup", "index": group,
            "label": format!("Group {group}"), "includeInFullDPS": group != 2 }));
    }
    d.either(&json!({ "cmd": "setMainSocketGroup", "index": 2 }));
    d.both(&json!({ "cmd": "importCharacter", "character": character }));
    d.compare(&format!("{id} again"), out);
    d.both(&json!({
        "cmd": "importCharacter", "character": character,
        "deleteJewels": false, "clearItems": false, "clearSkills": false,
    }));
    d.compare(&format!("{id} kept"), out);
    d.both(&json!({ "cmd": "loadXml", "xml": other, "name": "other" }));
    let bit = |b: usize| n >> b & 1 == 1;
    d.both(&json!({
        "cmd": "importCharacter", "character": character,
        "deleteJewels": bit(0), "clearItems": bit(1), "clearSkills": bit(2),
        "ignoreWeaponSwap": bit(0), "tree": !bit(3), "items": bit(3) || !bit(4),
    }));
    d.compare(&format!("{id} into another, options {n:05b}"), out);
}

fn passed(out: &[String]) {
    assert!(
        out.is_empty(),
        "{} differences:\n{}",
        out.len(),
        out.join("\n")
    );
}

#[test]
fn imports_match_oracle() {
    let filter = std::env::var("CHARACTER_FILTER").unwrap_or_default();
    let all = std::env::var("SESSION_ALL").is_ok();
    let builds = builds();
    let mut d = Both::new();
    let mut out = Vec::new();
    for (i, (id, xml)) in builds.iter().enumerate() {
        // Every fifth, and one with the skill Animate Guardian
        let mine = all || (i % 5 == 0 || id == "gen-0038");
        if !id.contains(&filter) || (filter.is_empty() && !mine) {
            continue;
        }
        let character = d.character(xml, i % 2 == 0 || id == "gen-0038", i % 3 == 0);
        let clusters = !character["passives"]["hashes_ex"]
            .as_array()
            .unwrap()
            .is_empty();
        assert_eq!(clusters, i % 3 == 0, "{id}");
        let other = &builds[(i + 7) % builds.len()].1;
        let new = agree(&mut d, |d, out| {
            imports(d, &character, other, i / 3, id, out)
        });
        eprintln!("{id}: {} differences", new.len());
        out.extend(new);
    }
    passed(&out);
}

/// Tattoos (`equivalence::variants::tattoo_variants`)
#[test]
fn tattoos_match_oracle() {
    let mut typed = equivalence::typed_build::TypedData::load();
    let builds = equivalence::variants::tattoo_variants(&mut typed);
    let mut d = Both::new();
    let mut out = Vec::new();
    for (i, (id, xml)) in builds.iter().enumerate().step_by(3) {
        let character = d.character(xml, false, i % 2 == 0);
        assert!(
            !character["passives"]["skill_overrides"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        out.extend(agree(&mut d, |d, out| {
            imports(d, &character, xml, i, id, out)
        }));
    }
    passed(&out);
}

fn gem(name: &str, level: &str, support: bool, socket: u32) -> J {
    json!({
        "id": format!("gem{socket}"), "name": "", "typeLine": name, "frameType": 4, "ilvl": 0,
        "support": support, "socket": socket,
        "properties": [
            { "name": "Projectile, Spell", "values": [] },
            { "name": "Level", "values": [[level, 0]] },
            { "name": "Quality", "values": [["+20%", 1]] },
        ],
    })
}

/// An item of the character with what every item has, and `more`
fn item(id: &str, slot: &str, frame: u32, name: &str, base: &str, more: J) -> J {
    let mut j = json!({
        "verified": false, "w": 2, "h": 2, "icon": "", "id": id, "inventoryId": slot,
        "x": 0, "y": 0, "ilvl": 84, "identified": true,
        "frameType": frame, "name": name, "typeLine": base, "baseType": base,
    });
    for (k, v) in more.as_object().unwrap() {
        j[k] = v.clone();
    }
    j
}

/// What the corpus builds have nothing of, written by hand: a character
/// whose items use every field the import reads
fn made_up(energy_blade: bool) -> J {
    let sockets = |groups: &[u32]| -> J {
        let colours = ["R", "G", "B", "W"];
        let it = groups.iter().enumerate();
        it.map(|(i, g)| json!({ "group": g, "attr": "S", "sColour": colours[i % 4] }))
            .collect()
    };
    let mut frostblink = gem("Frostblink", "20 (Max)", false, 2);
    frostblink["builtInSupport"] = json!("Supported by Level 1 [SupportVolatility|Volatility]");
    let mut fire = gem("Fireball", "1", false, 0);
    fire["builtInSupport"] = json!("Supported by Level 1 Unknown Example");
    let mut vaal = gem("Vaal Spark", "21", false, 0);
    vaal["hybrid"] = json!({ "isVaalGem": true, "baseTypeName": "Spark" });
    let mut other = gem("Spark", "20 (Max)", false, 3);
    other["hybrid"] = json!({ "baseTypeName": "Spark of the Nova" });
    let weapon = if energy_blade {
        item(
            "w1",
            "Weapon",
            1,
            "",
            "Energy Blade",
            json!({
                "properties": [{ "name": "One Handed Sword", "values": [] }],
                "explicitMods": ["Adds 1 to 2 Lightning Damage"],
                "sockets": [{ "group": 0, "sColour": "A" }, { "group": 1, "sColour": "A" }],
                "socketedItems": [item("a1", "", 2, "Made Up Eye", "Ghastly Eye Jewel", json!({
                    "abyssJewel": true, "socket": 0, "explicitMods": ["+35 to maximum Life"],
                }))],
            }),
        )
    } else {
        item(
            "w1",
            "Weapon",
            2,
            "Made Up Song",
            "Imbued Wand",
            json!({
                "fractured": true, "influences": { "shaper": true, "redeemer": true },
                "properties": [{ "name": "Wand", "values": [] }, { "name": "Quality", "values": [["+20%", 1]] }],
                "enchantMods": ["15% increased Spell Damage"],
                "implicitMods": [{ "description": "35% increased Spell Damage" }],
                "explicitMods": [
                    { "description": "Adds 20 to 40 Cold Damage to Spells", "flags": { "fractured": true } },
                    { "description": "15% increased Cast Speed", "flags": { "crafted": true } },
                    { "description": "+1 to Level of all Spell Skill Gems\n10% increased Cast Speed", "flags": { "mutated": true } },
                    "Something no parser knows",
                ],
                "requirements": [{ "name": "Level", "values": [["60", 0]] }, { "name": "Class:", "values": [["Witch", 0]] }],
            }),
        )
    };
    let equipment = json!([
        weapon,
        item(
            "w2",
            "Weapon2",
            2,
            "Made Up Bane",
            "Imbued Wand",
            json!({
                "sockets": sockets(&[0, 0, 1]),
                "socketedItems": [vaal, gem("Added Lightning Damage Support", "20 (Max)", true, 1),
                    frostblink],
                "requirements": [{ "name": "Level", "values": [["72", 0]] }],
            })
        ),
        item(
            "o2",
            "Offhand2",
            2,
            "Made Up Ward",
            "Titanium Spirit Shield",
            json!({
                "tangled": true, "searing": true,
                "properties": [{ "name": "Energy Shield", "values": [["240", 1]] }, { "name": "Memory Strands", "values": [["35", 0]] }],
            })
        ),
        item(
            "b1",
            "BodyArmour",
            3,
            "Tabula Rasa",
            "Simple Robe",
            json!({
                "foilVariation": 3, "corrupted": true, "duplicated": true,
                "sockets": sockets(&[0, 0, 0, 0, 1, 1]),
                "socketedItems": [fire, gem("Spell Echo Support", "20 (Max)", true, 1),
                    gem("Faster Casting Support", "20 (Max)", true, 2), other,
                    gem("Animate Guardian", "20 (Max)", false, 4), gem("Not a Gem Support", "3", true, 5)],
            })
        ),
        item(
            "f1",
            "Boots",
            2,
            "Made Up Road",
            "Two-Toned Boots",
            json!({
                "synthesised": true, "split": true, "crucibleMods": ["+10 to Strength"],
                "properties": [{ "name": "Evasion Rating", "values": [["120", 1]] }, { "name": "Energy Shield", "values": [["40", 1]] }],
                "fracturedMods": ["30% increased Movement Speed"], "craftedMods": ["+30% to Cold Resistance"],
                "mutatedMods": ["+30 to Dexterity"],
            })
        ),
        item(
            "h1",
            "Helm",
            2,
            "Made Up Crown",
            "Vestigial Hubris Circlet",
            json!({
                "vestigial": true, "scourgeMods": ["+5% to maximum Cold Resistance"],
                "implicitMods": [{ "description": "+20 to Intelligence", "flags": { "vestigial": true } }],
                "explicitMods": [{ "description": "+50 to maximum Life", "flags": { "vestigial": true } }],
            })
        ),
        item(
            "m1",
            "Amulet",
            3,
            "Made Up Gift",
            "<<set:MS>><<set:M>>Onyx Amulet",
            json!({
                "properties": [{ "name": "Quality (Attribute Modifiers)", "values": [["+20%", 1]] }],
                "implicitMods": ["+16 to all Attributes"],
                "flavourText": ["A line of no use", "<default>{This item can be anointed by Cassia}"],
            })
        ),
        item(
            "k1",
            "Flask",
            1,
            "",
            "Experimenter's Granite Flask of the Armadillo",
            json!({
                "x": 2, "properties": [{ "name": "Quality", "values": [["+20%", 1]] }],
                "explicitMods": ["60% increased Armour during Effect"], "enchantMods": ["Used when Charges reach full"],
            })
        ),
        item(
            "r1",
            "Ring",
            10,
            "Made Up Loop",
            "Synthesised Two-Stone Ring",
            json!({
                "isRelic": true, "synthesised": true, "implicitMods": ["+16% to Fire and Cold Resistances"],
            })
        ),
        item(
            "x1",
            "MainInventory",
            2,
            "Made Up Bag",
            "Two-Stone Ring",
            json!({})
        ),
        item(
            "z1",
            "Gloves",
            2,
            "Made Up Fist",
            "No Such Gloves",
            json!({})
        ),
    ]);
    json!({ "character": {
        "id": "c", "name": "MadeUp_Exile", "realm": "pc", "league": "Standard", "class": "Witch",
        "level": 71, "experience": 1,
        "equipment": equipment,
        "jewels": [],
        "guardian": [
            item("g1", "Weapon", 2, "Made Up Edge", "Vaal Axe", json!({ "explicitMods": ["Adds 10 to 20 Fire Damage"] })),
            item("g2", "Helm", 0, "", "Superior Hubris Circlet", json!({})),
        ],
        "wickerman": [
            item("v1", "VisceraArm", 15, "", "Lesser Warden's Arm",
                json!({ "implicitMods": [{ "description": "+43 to maximum Life" }] })),
        ],
        "passives": { "hashes": [], "hashes_ex": [], "mastery_effects": {}, "skill_overrides": {},
            "jewel_data": {}, "bandit_choice": "Alira", "pantheon_major": "Lunaris",
            "pantheon_minor": "Gruthkul" },
    } })
}

#[test]
fn item_fields_match_oracle() {
    let other = &builds()[3].1;
    let mut d = Both::new();
    let mut out = Vec::new();
    for (n, blade) in [(0, false), (1, true), (2, false), (7, false)] {
        let id = format!("made up, blade {blade}");
        out.extend(agree(&mut d, |d, out| {
            imports(d, &made_up(blade), other, n, &id, out)
        }));
    }
    // Upstream's own sample character
    let sample = src().join("../spec/System/SampleCharacter.json");
    let sample: J = serde_json::from_str(&std::fs::read_to_string(sample).unwrap()).unwrap();
    out.extend(agree(&mut d, |d, out| {
        imports(d, &sample, other, 7, "sample", out)
    }));
    passed(&out);
}

/// The answer's error
fn refusal(d: &mut Dispatcher, req: &J) -> String {
    let v: J = serde_json::from_str(&d.request(&req.to_string()).unwrap()).unwrap();
    v["error"]
        .as_str()
        .unwrap_or_else(|| panic!("no error: {v}"))
        .to_string()
}

fn saved(d: &mut Dispatcher) -> String {
    ask(&mut |r| d.request(r), &json!({ "cmd": "saveXml" }), "save").to_string()
}

/// JSON that is broken, partial or too large is refused with its reason and
/// leaves the build as it was; `undo` takes an import back as a whole
#[test]
fn refused_and_undone() {
    let mut d = Dispatcher::typed(data());
    let import = |character: &J, more: J| {
        let mut req = json!({ "cmd": "importCharacter", "character": character.to_string() });
        for (k, v) in more.as_object().unwrap() {
            req[k] = v.clone();
        }
        req
    };
    // Without a build only into a new one
    assert!(refusal(&mut d, &import(&made_up(false), json!({}))).contains("no build"));
    let load = json!({ "cmd": "loadXml", "xml": builds()[0].1, "name": "open" });
    ask(&mut |r| d.request(r), &load, "load");
    let before = saved(&mut d);

    let whole = made_up(false)["character"].clone();
    let with = |path: &str, v: J| {
        let mut c = whole.clone();
        let (at, key) = path.rsplit_once('/').unwrap();
        c.pointer_mut(at).unwrap()[key] = v;
        c
    };
    let mut no_items = whole.clone();
    no_items.as_object_mut().unwrap().remove("equipment");
    let mut no_tree = whole.clone();
    no_tree.as_object_mut().unwrap().remove("passives");
    let long = "x".repeat(100_000);
    let cases = [
        (json!([]), "no class"),
        (json!({ "error": { "message": "Forbidden" } }), "no class"),
        (no_items.clone(), "no items"),
        (no_tree.clone(), "no passive tree"),
        (with("/class", json!("Nobody")), "Nobody"),
        (with("/level", json!(1000)), "level"),
        (with("/name", json!(long)), "name is too long"),
        (with("/equipment", json!(vec![J::Null; 1000])), "more than"),
        (
            with("/equipment/1/properties", json!("x")),
            "properties is not a list",
        ),
        (
            with("/equipment/1/explicitMods", json!([7])),
            "explicitMods",
        ),
        (
            with("/equipment/1/socketedItems/0/socket", json!(9)),
            "no socket",
        ),
        (with("/passives/hashes", json!(["x"])), "hashes"),
        (with("/passives/hashes_ex", json!({ "a": 1 })), "hashes_ex"),
        (
            with("/passives/mastery_effects", json!({ "a": 1 })),
            "mastery_effects",
        ),
        (
            with(
                "/passives/skill_overrides",
                json!({ "1": { "name": "No Tattoo" } }),
            ),
            "No Tattoo",
        ),
        (
            with(
                "/passives/jewel_data",
                json!({ "0": { "subgraph": { "groups": 1 } } }),
            ),
            "groups",
        ),
    ];
    for (character, why) in &cases {
        for new in [false, true] {
            let e = refusal(&mut d, &import(character, json!({ "new": new })));
            assert!(e.contains(why), "{why}: {e}");
            assert!(e.len() < 400 && !e.contains('\n'), "{e}");
        }
        assert_eq!(saved(&mut d), before, "{why}");
    }
    for (text, why) in [
        ("{", "not a character"),
        ("", "not a character"),
        (&" ".repeat(9 << 20), "larger"),
    ] {
        let req = json!({ "cmd": "importCharacter", "character": text });
        assert!(refusal(&mut d, &req).contains(why));
    }
    for (more, why) in [
        (
            json!({ "tree": false, "items": false }),
            "nothing to import",
        ),
        (json!({ "clearItems": "yes" }), "clearItems"),
        (json!({ "character": null }), "takes the character"),
    ] {
        assert!(refusal(&mut d, &import(&whole, more)).contains(why));
    }
    assert_eq!(saved(&mut d), before);

    // The part that is there can be imported alone
    let ok = |d: &mut Dispatcher, req: &J| ask(&mut |r| d.request(r), req, "import");
    let answer = ok(&mut d, &import(&no_tree, json!({ "tree": false })));
    assert_eq!(answer["name"], "MadeUp_Exile");
    let skipped = answer["skipped"].to_string();
    assert!(
        skipped.contains("No Such Gloves") && skipped.contains("Not a Gem"),
        "{skipped}"
    );
    assert_ne!(saved(&mut d), before);
    ok(&mut d, &json!({ "cmd": "undo" }));
    assert_eq!(saved(&mut d), before);
    ok(&mut d, &import(&no_items, json!({ "items": false })));
    assert_ne!(saved(&mut d), before);
    ok(&mut d, &json!({ "cmd": "undo" }));
    assert_eq!(saved(&mut d), before);

    // Line breaks in a name end no line of the item
    let forged = with(
        "/equipment/1/name",
        json!("A\nCorrupted\nImplicits: 0\n+500 to maximum Life"),
    );
    ok(&mut d, &import(&forged, json!({ "new": true })));
    let xml = saved(&mut d);
    assert!(
        xml.contains("A Corrupted Implicits: 0 +500 to maximum Life"),
        "{xml}"
    );
    let state = ok(&mut d, &json!({ "cmd": "state" }));
    assert_eq!(state["name"], "MadeUp_Exile", "{state}");
}

/// Any value of a character replaced by one of another kind: an answer or an
/// error, no panic
#[test]
fn wrong_values_are_answered() {
    fn paths(v: &J, at: String, out: &mut Vec<String>) {
        out.push(at.clone());
        match v {
            J::Object(m) => {
                for (k, v) in m {
                    paths(v, format!("{at}/{k}"), out);
                }
            }
            J::Array(l) => {
                for (i, v) in l.iter().enumerate() {
                    paths(v, format!("{at}/{i}"), out);
                }
            }
            _ => {}
        }
    }
    let mut whole = made_up(false)["character"].clone();
    whole["passives"] = json!({
        "hashes": [4397, 1], "hashes_ex": [0, 1], "mastery_effects": { "5348": 48385 },
        "skill_overrides": {},
        "jewel_data": { "1": { "type": "JewelPassiveTreeExpansion", "subgraph": {
            "groups": { "expansion_0": { "proxy": "7956", "nodes": ["0", "1"] } },
            "nodes": { "0": { "group": "expansion_0", "orbitIndex": 0 },
                "1": { "group": "expansion_0", "orbitIndex": 3, "isKeystone": true } },
        } } },
        "alternate_ascendancy": "Aul",
    });
    whole["jewels"] = json!([item(
        "j1",
        "PassiveJewels",
        1,
        "",
        "Cobalt Jewel",
        json!({
            "x": 3, "explicitMods": ["10% increased Spell Damage"],
            "properties": [{ "name": "Radius", "values": [["Medium", 0]] }, { "name": "Limited to", "values": [["1", 0]] }],
        })
    )]);
    let mut all = Vec::new();
    paths(&whole, String::new(), &mut all);
    let values = [
        J::Null,
        json!(-1),
        json!(1e300),
        json!("\u{0}\n<<x>>{ } [a|b] %d é"),
        json!([[]]),
        json!({ "0": { "0": 1 } }),
    ];
    let mut d = Dispatcher::typed(data());
    let mut imported = 0;
    for (i, path) in all.iter().enumerate() {
        let mut c = whole.clone();
        *c.pointer_mut(path).unwrap() = values[i % values.len()].clone();
        let req = json!({ "cmd": "importCharacter", "character": c.to_string(), "new": true });
        let v: J = serde_json::from_str(&d.request(&req.to_string()).unwrap()).unwrap();
        assert!(
            v.get("ok").is_some() || v["error"].is_string(),
            "{path}: {v}"
        );
        imported += usize::from(v.get("ok").is_some());
    }
    assert!(imported > 0 && imported < all.len());
}
