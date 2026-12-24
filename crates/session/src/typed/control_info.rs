//! `controls` and `controlTooltip` of the controls no other module
//! describes: the open popup's, the Tree and Party tabs', the item
//! editor's and the Configuration tab's own. A control the tab does not
//! show and a label are left out, as `api.controls` leaves out a control
//! that is not there.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::{NOT_PORTED, Result, TypedSession, UPSTREAM_ERROR};
use serde_json::{Value as J, json};

/// Controls that open what is not ported: the Trader and its searches
const TRADE: [&str; 2] = ["items.priceDisplayItem", "items.displayItemBuySimilar"];

/// A control of a description `layoutControls` made, as `describeControl`
/// alone gives it: a drop-down's, an edit box's and a slider's label is
/// another control's
fn alone(c: &J) -> J {
    let mut c = c.clone();
    if let Some(o) = c.as_object_mut() {
        o.remove("path");
        let class = o.get("class").and_then(J::as_str).unwrap_or("");
        if ["DropDownControl", "SliderControl"].contains(&class) || class.ends_with("EditControl") {
            o.remove("label");
        } else if class == "NotableDBControl" {
            o.remove("list");
            o.remove("sel");
        }
    }
    c
}

/// The control at `path` in a list of descriptions
fn find(list: &J, path: &str) -> Option<J> {
    let mut list = list.as_array()?.iter();
    let c = list.find(|c| c["path"] == path && c["class"] != "LabelControl")?;
    Some(alone(c))
}

fn button(label: &str, enabled: bool) -> J {
    json!({ "class": "ButtonControl", "enabled": enabled, "label": label, "shown": true })
}

impl TypedSession<'_> {
    /// A control of these tabs or of the open popup, if it is shown
    pub(super) fn other_control_json(&self, path: &str) -> Option<J> {
        let (host, name) = path.split_once('.')?;
        match host {
            "popup" => {
                let popup = self.ui.popups.as_array()?.first()?;
                let of = popup["buttons"].as_array()?.iter();
                of.clone()
                    .find(|b| b["name"] == name)
                    .map(|b| {
                        let label = b["label"].as_str().unwrap_or("");
                        button(label, b["enabled"] == true)
                    })
                    .or_else(|| {
                        let mut c = find(&popup["controls"], path)?;
                        // Find a Timeless Jewel's boxes have labels beside them
                        if popup["title"] == "Find a Timeless Jewel" && c["state"].is_boolean() {
                            c.as_object_mut()?.remove("label");
                        }
                        Some(c)
                    })
            }
            "tree" => self.tree_control_json(name),
            "party" => {
                // Not a layout of the tab, which its notes' wrapping counts
                let laid_out = self.party_laid_out.get();
                let party = self.party();
                self.party_laid_out.set(laid_out);
                find(&party.ok()?["controls"], path)
            }
            "items" => {
                let item = self.display_item.as_ref()?;
                find(&self.editor_controls(item).ok()?, path)
            }
            "configTab" => Some(match name {
                "search" => json!({
                    "class": "EditControl", "enabled": true, "shown": true,
                    "text": self.config_ui.search,
                }),
                "setManage" => button("Manage...", true),
                // Its list is set when the tab is drawn: `config` has the sets
                "setSelect" => json!({
                    "class": "DropDownControl", "shown": true, "list": [], "sel": 1,
                    "enabled": self.build.config.config_set_order_list.len() > 1,
                }),
                "toggleConfigs" if self.config_ui.show_all => {
                    button("Hide Ineligible Configurations", true)
                }
                "toggleConfigs" => button("Show All Configurations", true),
                _ => return None,
            }),
            _ => None,
        }
    }

    /// `controlTooltip` of a control without a tooltip function: an empty
    /// tooltip
    pub fn other_tooltip(&self, path: &str) -> Result<J> {
        if TRADE.contains(&path) {
            return Err(format!("{NOT_PORTED}: the tooltip of {path}"));
        }
        let host = path.split('.').next().unwrap_or("");
        let known = match host {
            "popup" => self.popup_open(),
            "build" | "tree" | "skills" | "items" | "config" | "configTab" | "party" => true,
            _ => false,
        };
        if !known {
            return Err(format!("{UPSTREAM_ERROR}no control {path}"));
        }
        Ok(json!({ "lines": [] }))
    }

    /// The answer to a `control` request no control took: a key a list has
    /// no use for and a request without an input do nothing; the rest is an
    /// input the control does not have
    pub fn unhandled_control(&self, req: &J, e: String) -> Result<J> {
        let path = req["path"].as_str().unwrap_or("nil");
        let unhandled = e.strip_prefix(NOT_PORTED).is_some_and(|e| {
            e.strip_prefix(": control ")
                .is_some_and(|p| p.split(' ').next() == Some(path))
        });
        if !unhandled || TRADE.contains(&path) || path.contains("ompare") || path.contains("rade") {
            return Err(e);
        }
        let input = ["sel", "text", "state", "click", "val", "dragTo", "hoverKey"];
        if req["key"].is_string() || input.iter().all(|k| req[*k].is_null()) {
            return Ok(json!([]));
        }
        Err(format!("no control {path} with this input"))
    }
}
