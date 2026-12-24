//! Build codes from the sites upstream knows (`Modules/BuildSiteTools.lua`),
//! for the web app: a page may not read most of them itself. Only the raw
//! link of a build on one of these sites is asked for, whoever asks, so the
//! host can't be made to reach anything else; redirects stay on the sites
//! too. It runs on the asking connection's thread, never the engine's.

use std::time::Duration;

/// Where the raw code of a build is: before and after its id (upstream's
/// `downloadURL`; `web/src/engine/buildSites.ts` makes the links)
const SITES: [(&str, &str); 8] = [
    ("https://maxroll.gg/poe/api/pob/", ""),
    ("https://api.pob.codes/", "/raw"),
    ("https://pobb.in/pob/", ""),
    ("https://poe.ninja/poe1/pob/raw/", ""),
    ("https://pastebin.com/raw/", ""),
    ("https://pastebinp.com/raw/", ""),
    ("https://rentry.co/paste/", "/raw"),
    ("https://poedb.tw/pob/", "/raw"),
];

/// A build code is far smaller; an answer over this is refused
const MAX_BYTES: u64 = 8 << 20;
const MAX_REDIRECTS: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(20);

/// A site's answer
pub enum Answer {
    Body(String),
    /// The `Location` header
    Redirect(String),
    Status(u16),
}

/// Whether a link is the raw code of a build on one of the sites
fn is_build(url: &str) -> bool {
    SITES.iter().any(|(before, after)| {
        let id = url
            .strip_prefix(before)
            .and_then(|r| r.strip_suffix(after))
            .unwrap_or("");
        id.split('/').all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
        })
    })
}

/// The host of an `https` link
fn host(url: &str) -> Option<&str> {
    let end = |c| matches!(c, '/' | '?' | '#' | '\\');
    url.strip_prefix("https://")?.split(end).next()
}

/// A redirect's target, when it stays on one of the sites (or its `www.`)
fn redirected(from: &str, to: &str) -> Option<String> {
    let to = match to.strip_prefix('/') {
        Some(path) if !path.starts_with(['/', '\\']) => format!("https://{}/{path}", host(from)?),
        _ => to.to_string(),
    };
    let h = host(&to)?;
    let h = h.strip_prefix("www.").unwrap_or(h);
    SITES
        .iter()
        .any(|(before, _)| host(before) == Some(h))
        .then_some(to)
}

/// The code at a raw link, or the status and message to answer with: 400
/// for a link that isn't a build's, 404 where the site has no such build,
/// 502 for everything else
pub fn build_code(
    url: &str,
    get: &dyn Fn(&str) -> Result<Answer, String>,
) -> Result<String, (u16, String)> {
    if !is_build(url) {
        return Err((400, "not a link to a build on a known site".into()));
    }
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        match get(&url).map_err(|e| (502, e))? {
            Answer::Body(code) => return Ok(code),
            Answer::Status(s @ (404 | 410)) => return Err((404, format!("the site answered {s}"))),
            Answer::Status(s) => return Err((502, format!("the site answered {s}"))),
            Answer::Redirect(to) => {
                url = redirected(&url, &to)
                    .ok_or((502, "the site sent the download elsewhere".to_string()))?;
            }
        }
    }
    Err((502, "the site redirected too often".into()))
}

/// Asks a site, without following redirects
pub fn fetch(url: &str) -> Result<Answer, String> {
    use online::http::{Client, Options};
    let client = Client::new(&Options {
        user_agent: "Path of Building".into(),
        timeout: TIMEOUT,
        max_bytes: MAX_BYTES,
        plain: false,
    });
    let a = client.get(url, &[])?;
    match (a.status, a.header("location")) {
        (200, _) => String::from_utf8(a.body)
            .map(Answer::Body)
            .map_err(|_| "the site's answer is not text".into()),
        (300..400, Some(to)) => Ok(Answer::Redirect(to.into())),
        (status, _) => Ok(Answer::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn only_builds_of_the_sites_are_asked_for() {
        for ok in [
            "https://maxroll.gg/poe/api/pob/abc",
            "https://api.pob.codes/abc/raw",
            "https://pobb.in/pob/abc-1_2",
            "https://pobb.in/pob/u/me/abc",
            "https://poe.ninja/poe1/pob/raw/abc",
            "https://pastebin.com/raw/abc",
            "https://pastebinp.com/raw/abc",
            "https://rentry.co/paste/abc/raw",
            "https://poedb.tw/pob/abc/raw",
        ] {
            let got = build_code(ok, &|u| Ok(Answer::Body(format!("code of {u}"))));
            assert_eq!(got, Ok(format!("code of {ok}")));
        }
        for bad in [
            "",
            "http://pobb.in/pob/abc",
            "https://pobb.in/pob/",
            "https://pobb.in/abc",
            "https://pobb.in/pob/../abc",
            "https://pobb.in/pob/a//b",
            "https://pobb.in/pob/abc?x=1",
            "https://pobb.in/pob/abc#x",
            "https://pobb.in/pob/a%2e%2e",
            "https://pobb.in@127.0.0.1/pob/abc",
            "https://pobb.in.example.org/pob/abc",
            "https://api.pob.codes/raw",
            "https://127.0.0.1/pob/abc",
            "file:///etc/passwd",
        ] {
            let got = build_code(bad, &|u| panic!("asked for {u}"));
            assert_eq!(got.unwrap_err().0, 400, "{bad}");
        }
    }

    #[test]
    fn redirects_stay_on_the_sites() {
        let asked = RefCell::new(Vec::new());
        let to = |target: &'static str| {
            asked.borrow_mut().clear();
            build_code("https://pobb.in/pob/abc", &|u| {
                asked.borrow_mut().push(u.to_string());
                Ok(match asked.borrow().len() {
                    1 => Answer::Redirect(target.into()),
                    _ => Answer::Body("code".into()),
                })
            })
        };
        assert_eq!(to("/x/abc"), Ok("code".into()));
        assert_eq!(asked.borrow()[1], "https://pobb.in/x/abc");
        assert_eq!(to("https://www.pobb.in/abc"), Ok("code".into()));
        for bad in [
            "http://pobb.in/abc",
            "//127.0.0.1/abc",
            "/\\127.0.0.1/abc",
            "https://127.0.0.1/abc",
            "https://pobb.in@127.0.0.1/abc",
            "https://pobb.in:8080/abc",
            "https://127.0.0.1\\pobb.in/",
        ] {
            assert_eq!(to(bad).unwrap_err().0, 502, "{bad}");
            assert_eq!(asked.borrow().len(), 1, "{bad}");
        }
        let forever = build_code("https://pobb.in/pob/abc", &|u| {
            Ok(Answer::Redirect(u.into()))
        });
        assert_eq!(forever.unwrap_err().0, 502);
    }

    #[test]
    fn a_missing_build_is_told_from_a_refusal() {
        let status = |s| {
            build_code("https://pobb.in/pob/abc", &|_| Ok(Answer::Status(s)))
                .unwrap_err()
                .0
        };
        assert_eq!((status(404), status(403), status(500)), (404, 502, 502));
    }

    /// The sites are upstream's
    #[test]
    fn the_sites_are_upstreams() {
        let lua = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../upstream/PathOfBuilding/src/Modules/BuildSiteTools.lua");
        let lua = std::fs::read_to_string(lua).unwrap();
        let theirs: Vec<String> = lua
            .split("downloadURL = \"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().replace("%.", "."))
            .map(|s| format!("https://{s}"))
            .collect();
        let ours = SITES.map(|(before, after)| format!("{before}%1{after}"));
        assert_eq!(theirs, ours);
    }
}
