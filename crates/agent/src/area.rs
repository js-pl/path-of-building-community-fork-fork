//! Which part of a build an edit changed, read off its XML before and
//! after. The user's edits are committed together while they stay in one
//! area ([`crate::Store::user_edit`]).

/// The area of an edit, as the web app's tabs are named; `Build` for the
/// level, class and such, and for an edit of several areas at once (a
/// loadout switched). Empty when only what is shown changed, not the build.
pub(crate) fn area(before: &str, after: &str) -> &'static str {
    let (before, after) = (sections(before), sections(after));
    let changed = |name: &str| {
        let of = |s: &[(&str, Vec<&str>)]| -> Vec<String> {
            s.iter()
                .filter(|(n, _)| *n == name)
                .flat_map(|(_, lines)| lines.iter().filter_map(|l| telling(name, l)))
                .collect()
        };
        of(&before) != of(&after)
    };
    let main: Vec<&'static str> = ["Tree", "Skills", "Items", "Config", "Notes", "Party"]
        .into_iter()
        .filter(|n| changed(n))
        .collect();
    match main[..] {
        [one] => one,
        // A jewel put in a socket of the tree
        ["Tree", "Items"] => "Items",
        [] if changed("Build") => "Build",
        [] if changed("Calcs") => "Calcs",
        [] => "",
        _ => "Build",
    }
}

/// The root's children, each with its lines. The engine writes one element
/// a line, indented with tabs, and escapes `<` in text.
fn sections(xml: &str) -> Vec<(&str, Vec<&str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in xml.lines() {
        if let Some(tag) = line.strip_prefix("\t<")
            && !tag.starts_with('/')
        {
            let end = tag.find([' ', '>', '/']).unwrap_or(tag.len());
            out.push((&tag[..end], vec![line]));
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(line);
        }
    }
    out
}

/// A line of a section as compared; `None` for one the engine works out
/// itself (the stats, a config option's placeholder)
fn telling(section: &str, line: &str) -> Option<String> {
    let tag = line.trim_start();
    if section == "Build" && tag.starts_with("<Build ") {
        // The tab shown
        let Some(at) = tag.find(" viewMode=\"") else {
            return Some(tag.into());
        };
        let rest = &tag[at + 11..];
        let end = rest.find('"').map_or(rest.len(), |i| i + 1);
        return Some(format!("{}{}", &tag[..at], &rest[end..]));
    }
    let own = tag.starts_with("<PlayerStat ")
        || tag.starts_with("<MinionStat ")
        || tag.starts_with("<FullDPSSkill ")
        || tag.starts_with("<Placeholder ");
    (!own).then(|| line.into())
}

#[cfg(test)]
mod tests {
    use super::area;

    const XML: &str = "<PathOfBuilding>\n\t<Build level=\"1\" viewMode=\"TREE\">\n\
        \t\t<PlayerStat stat=\"Life\" value=\"1\"/>\n\t</Build>\n\
        \t<Calcs>\n\t\t<Input name=\"a\"/>\n\t</Calcs>\n\
        \t<Config>\n\t\t<Placeholder name=\"b\" number=\"1\"/>\n\t\t<Input name=\"b\"/>\n\t</Config>\n\
        \t<Items>\n\t\t<Item id=\"1\"/>\n\t</Items>\n\
        \t<Notes>\nnone\n\t</Notes>\n\
        \t<Skills>\n\t\t<Skill/>\n\t</Skills>\n\
        \t<Tree>\n\t\t<Spec nodes=\"1\"/>\n\t</Tree>\n\
        \t<TreeView zoomX=\"0\"/>\n</PathOfBuilding>";

    #[test]
    fn an_edits_area() {
        let of = |changes: &[(&str, &str)]| {
            let mut xml = XML.to_string();
            for (a, b) in changes {
                assert!(xml.contains(a), "{a}");
                xml = xml.replace(a, b);
            }
            area(XML, &xml)
        };
        let stats = ("value=\"1\"", "value=\"2\"");
        let tree = ("nodes=\"1\"", "nodes=\"1,2\"");
        let item = ("<Item id=\"1\"/>", "<Item id=\"2\"/>");
        assert_eq!(of(&[]), "");
        assert_eq!(of(&[stats]), "");
        assert_eq!(of(&[("TREE", "ITEMS"), ("zoomX=\"0\"", "zoomX=\"9\"")]), "");
        assert_eq!(of(&[stats, tree]), "Tree");
        assert_eq!(
            of(&[stats, ("<Skill/>", "<Skill slot=\"Helmet\"/>")]),
            "Skills"
        );
        assert_eq!(of(&[item]), "Items");
        assert_eq!(of(&[tree, item]), "Items");
        assert_eq!(of(&[("none", "some")]), "Notes");
        assert_eq!(of(&[("<Input name=\"b\"/>", "")]), "Config");
        assert_eq!(of(&[("<Input name=\"a\"/>", "")]), "Calcs");
        // The level moves a placeholder of the config
        assert_eq!(
            of(&[
                ("level=\"1\"", "level=\"2\""),
                ("number=\"1\"", "number=\"2\"")
            ]),
            "Build"
        );
        assert_eq!(of(&[tree, item, ("<Skill/>", "")]), "Build");
    }
}
