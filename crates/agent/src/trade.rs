//! `trade_link`: a link to the official trade site with a weighted search
//! for a better item for a slot. Only the link is made: the user opens it,
//! looks and buys. Nothing here asks the trade site anything.

use crate::evaluate::{base_label, round};
use crate::text::{LINE_CAP, clean};
use crate::write::check_slot;
use crate::{Agent, BuildId, R, Store, check_fields, opt_u64};
use serde_json::{Map, Value as J, json};

/// The fields `trade_link` takes that the session's `tradeLink` takes too,
/// by both names
const SAME: &[(&str, &str)] = &[
    ("slot", "slot"),
    ("league", "league"),
    ("realm", "realm"),
    ("stat_weights", "statWeights"),
    ("corrupted", "corrupted"),
    ("eldritch", "eldritch"),
    ("talisman", "talisman"),
    ("scourge", "scourge"),
    ("jewel", "jewel"),
    ("special", "special"),
    ("all_watchers_eye_mods", "allWatchersEyeMods"),
    ("listed", "listed"),
    ("mirrored", "mirrored"),
    ("max_price", "maxPrice"),
    ("currency", "currency"),
    ("max_level", "maxLevel"),
    ("sockets", "sockets"),
    ("links", "links"),
    ("required", "required"),
    ("blocked", "blocked"),
];

/// Every field `trade_link` takes
pub(crate) fn fields() -> Vec<&'static str> {
    let same = SAME.iter().map(|(a, _)| *a);
    ["build", "limit"].into_iter().chain(same).collect()
}

const HOW: &str = "a link for the user to open in their browser, on the official trade site: give it to them. Nothing was searched, opened or bought, and PoB doesn't ask the trade site anything. The results come sorted by the weighted sum once the user searches";

const ESTIMATE: &str = "the weights are linear estimates: each mod alone, at a mid roll on a blank rare of the slot's base; the search asks for half of what the item now in the slot gives (`min_weight`). For exact numbers let the user copy a listing's item text and give it to `evaluate_item`";

/// The trade ids in `required` and `blocked`, as the session names them
fn limits(v: &J) -> J {
    let J::Array(list) = v else { return v.clone() };
    list.iter()
        .map(|s| json!({ "tradeId": s["trade_id"], "min": s["min"] }))
        .collect()
}

impl<'d, S: Store> Agent<'d, S> {
    pub(crate) fn trade_link(&mut self, id: &BuildId, name: String, req: &J) -> R<J> {
        check_fields(req, &fields())?;
        let limit = opt_u64(req, "limit")?.unwrap_or(15).clamp(1, 100) as usize;
        let mut ask = Map::new();
        for (field, name) in SAME {
            if let Some(v) = req.get(*field) {
                let v = match *field {
                    "required" | "blocked" => limits(v),
                    _ => v.clone(),
                };
                ask.insert((*name).into(), v);
            }
        }
        let data = self.data;
        self.with_open(id, |_, o| {
            if let Some(s) = req["slot"].as_str() {
                check_slot(&mut o.session, s)?;
            }
            let v = o.session.trade_link(&J::Object(ask)).map_err(|e| {
                // The fields by this verb's names
                SAME.iter()
                    .filter(|(a, b)| a != b)
                    .fold(e, |e, (a, b)| e.replace(b, a))
                    .replace("tradeId", "trade_id")
            })?;
            let stats = v["stats"].as_array().cloned().unwrap_or_default();
            let left_out = v["leftOut"].as_array().map_or(0, Vec::len);
            let list: Vec<J> = stats
                .iter()
                .take(limit)
                .map(|s| {
                    json!({
                        "mod": clean(s["line"].as_str().unwrap_or_default(), LINE_CAP, false),
                        "per_point": round(s["weight"].as_f64().unwrap_or(0.0)),
                        "gain": round(s["gain"].as_f64().unwrap_or(0.0)),
                        "trade_id": s["tradeId"],
                    })
                })
                .collect();
            let mut out = json!({
                "build": name,
                "version": o.version.name(),
                "slot": v["slot"],
                "url": v["url"],
                "how": HOW,
                "league": v["league"],
                "realm": v["realm"],
                "listed": v["listed"],
                "category": v["category"],
                "test_base": base_label(data, v["testBase"].as_str()),
                "stat_weights": v["statWeights"],
                "min_weight": round(v["minWeight"].as_f64().unwrap_or(0.0)),
                "stats": list,
                "stats_searched": stats.len(),
                "estimate": ESTIMATE,
            });
            if left_out > 0 {
                out["left_out"] = json!(format!(
                    "{left_out} stats that add less: the trade site limits how much a search holds, and a link has to stay short"
                ));
            }
            Ok(out)
        })
    }
}
