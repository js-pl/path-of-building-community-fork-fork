//! Node power split over sessions, as the browser's workers split it,
//! answers exactly what `nodePower` does: the same text, so the same
//! numbers in the same order. Each session has another build behind it,
//! and the parts are uneven and made out of order.

use serde_json::{Value as J, json};
use session::Dispatcher;
use session::typed::TypedData;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn text(s: &mut Dispatcher, req: J) -> String {
    let r = s.request(&req.to_string()).unwrap();
    assert!(!r.starts_with("{\"error\""), "{}: {r}", req["cmd"]);
    r
}

fn call(s: &mut Dispatcher, req: J) -> J {
    serde_json::from_str::<J>(&text(s, req)).unwrap()["ok"].take()
}

fn error(s: &mut Dispatcher, req: J) -> String {
    let r: J = serde_json::from_str(&s.request(&req.to_string()).unwrap()).unwrap();
    r["error"].as_str().expect("an error").to_string()
}

/// Loads a build, its node power up to two points away
fn load(s: &mut Dispatcher, xml: &str) {
    call(s, json!({"cmd": "loadXml", "xml": xml}));
    for (control, k, v) in [
        ("nodePowerMaxDepthSelect", "sel", json!(5)),
        ("nodePowerMaxDepthCustom", "text", json!("2")),
    ] {
        let mut req = json!({"cmd": "control", "path": format!("tree.{control}")});
        req[k] = v;
        call(s, req);
    }
}

#[test]
fn split_node_power_equals_unsplit() {
    let data = TypedData::from_source(&root().join("upstream/PathOfBuilding/src"))
        .unwrap_or_else(|e| panic!("{e}"));
    let builds: Vec<String> = [
        "corpus/generated/gen-0004.xml",
        "corpus/generated/gen-0029.xml",
        "corpus/generated/gen-0041.xml",
        "upstream/PathOfBuilding/spec/TestBuilds/3.13/OccVortex.xml",
    ]
    .iter()
    .map(|p| std::fs::read_to_string(root().join(p)).unwrap())
    .collect();
    let stats: Vec<String> = engine::power::power_stats()
        .into_iter()
        .filter(|s| !s.ignore_for_nodes)
        .map(|s| s.label)
        .collect();
    let mut whole = Dispatcher::typed(&data);
    let mut split: Vec<Dispatcher> = (0..3).map(|_| Dispatcher::typed(&data)).collect();
    for (b, xml) in builds.iter().enumerate() {
        load(&mut whole, xml);
        for (i, s) in split.iter_mut().enumerate() {
            load(s, &builds[(b + i + 1) % builds.len()]);
            load(s, xml);
        }
        let cluster: Vec<u32> = data
            .tree(data.game.latest_tree_version())
            .map(engine::power::cluster_nodes)
            .unwrap()
            .into_iter()
            .take(4)
            .collect();
        for label in ["Offence/Defence", "Full DPS", "Life", "Taken Fire dmg"] {
            let index = stats.iter().position(|s| s == label).unwrap() + 1;
            let args = |cmd: &str| match label {
                // The heat map's request has no cluster notables
                "Life" => json!({"cmd": cmd, "index": index}),
                _ => json!({"cmd": cmd, "index": index, "cluster": cluster}),
            };
            let want = text(&mut whole, args("nodePower"));

            let jobs: Vec<u64> = split
                .iter_mut()
                .map(|s| call(s, args("nodePowerStart"))["jobs"].as_u64().unwrap())
                .collect();
            assert!(
                jobs[0] > 10 && jobs.iter().all(|n| *n == jobs[0]),
                "{jobs:?}"
            );
            let mut parts = Vec::new();
            let mut from = 0;
            while from < jobs[0] {
                let to = (from + 1 + parts.len() as u64 * 7 % 23).min(jobs[0]);
                parts.push((from, to, String::new()));
                from = to;
            }
            std::thread::scope(|t| {
                let mut shares: Vec<Vec<_>> = (0..split.len()).map(|_| Vec::new()).collect();
                for (i, part) in parts.iter_mut().enumerate().rev() {
                    shares[i % split.len()].push(part);
                }
                for (s, share) in split.iter_mut().zip(shares) {
                    t.spawn(move || {
                        for (from, to, values) in share {
                            let part = json!({"cmd": "nodePowerPart", "from": from, "to": to});
                            *values = call(s, part)["values"].as_str().unwrap().to_string();
                        }
                    });
                }
            });
            let values: String = parts.into_iter().map(|p| p.2).collect();
            let got = text(
                &mut split[b % 3],
                json!({"cmd": "nodePowerFinish", "values": values}),
            );
            assert_eq!(got, want, "build {b}, {label}");
        }
    }

    // The search is over once finished, and takes only all of its numbers
    let s = &mut split[0];
    call(s, json!({"cmd": "nodePowerStart", "index": 1}));
    error(
        s,
        json!({"cmd": "nodePowerPart", "from": 0, "to": 1_000_000}),
    );
    let e = error(s, json!({"cmd": "nodePowerFinish", "values": "00"}));
    assert!(e.contains("not the parts' numbers"), "{e}");
    let e = error(s, json!({"cmd": "nodePowerPart", "from": 0, "to": 1}));
    assert!(e.contains("no node power started"), "{e}");
}
