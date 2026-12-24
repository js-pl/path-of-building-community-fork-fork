//! The app's settings: `settings.json` in the user's config directory, ours
//! rather than upstream's `Settings.xml`, so both apps can be installed side
//! by side. See `docs/settings.md`.
//!
//! ```json
//! {
//!   "history": {
//!     "enabled": true,
//!     "git": "",
//!     "gitConfig": "",
//!     "backup": ""
//!   },
//!   "online": {
//!     "prices": false,
//!     "contact": "",
//!     "clientId": ""
//!   },
//!   "agent": {
//!     "engine": "auto",
//!     "allow": [],
//!     "memory": "",
//!     "cpus": "",
//!     "pids": ""
//!   }
//! }
//! ```
//!
//! A missing file reads as the defaults. Keys this version doesn't know are
//! kept as they are when the file is saved again, so an older and a newer
//! version can share one file.

use history::{Git, GitOptions};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt;
use std::path::{Path, PathBuf};

/// The environment variable that picks another settings file
pub const SETTINGS_ENV: &str = "POB_SETTINGS";
/// The directory the settings file is in, in the user's config directory
pub const APP_DIR: &str = "path-of-building-fork-fork";
/// The settings file's name
pub const FILE: &str = "settings.json";

/// The settings `pob settings` changes (the Options dialog those of the
/// history alone): key, what it is
pub const KEYS: &[(&str, &str)] = &[
    (
        "history.enabled",
        "keep each build's versions in a git repository (true or false)",
    ),
    (
        "history.git",
        "the git program; empty to look for git on the PATH (and git for Windows)",
    ),
    (
        "history.gitConfig",
        "a gitconfig used instead of your global ~/.gitconfig; empty for yours",
    ),
    (
        "history.backup",
        "a private repository your builds' versions are pushed to; empty for none",
    ),
    (
        "online.prices",
        "ask GGG's public API for currency prices, once an hour at most (true or false)",
    ),
    (
        "online.contact",
        "your email address or a link, sent to GGG with every request, as it asks for",
    ),
    (
        "online.clientId",
        "the client id of an application you registered with GGG, to log in and import characters; empty for none",
    ),
    (
        "agent.engine",
        "what runs `pob agent`'s container: podman, docker, or auto (Podman, else Docker)",
    ),
    (
        "agent.allow",
        "hosts `pob agent`'s container may reach over HTTPS besides its harness's own, \
         separated by spaces",
    ),
    (
        "agent.memory",
        "`pob agent`'s memory limit, e.g. 512m or 8g; empty for 4g",
    ),
    (
        "agent.cpus",
        "how many CPUs `pob agent`'s container may use, e.g. 1.5; empty for 2",
    ),
    (
        "agent.pids",
        "how many processes `pob agent`'s container may have; empty for 512",
    ),
];

#[derive(Debug)]
pub enum Error {
    Io {
        what: String,
        source: std::io::Error,
    },
    /// The file isn't valid JSON or has a value of the wrong type; it is
    /// left as it is
    Parse { path: PathBuf, message: String },
    /// No such setting
    UnknownKey(String),
    /// A value the setting doesn't take
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { what, source } => write!(f, "{what}: {source}"),
            Error::Parse { path, message } => write!(f, "{}: {message}", path.display()),
            Error::UnknownKey(k) => {
                let keys: Vec<&str> = KEYS.iter().map(|(k, _)| *k).collect();
                write!(f, "no setting {k:?}; the settings are {}", keys.join(", "))
            }
            Error::Invalid(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// The settings file's contents
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub history: HistorySettings,
    pub online: OnlineSettings,
    pub agent: AgentSettings,
    /// Sections this version doesn't know, kept
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// The build history's settings (`crates/history`)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistorySettings {
    /// Whether to keep a history at all
    pub enabled: bool,
    /// The git program; empty to search for one
    pub git: String,
    /// A gitconfig used instead of the user's global one; empty for theirs
    pub git_config: String,
    /// The repository the host backs the versions up to, an address or a
    /// folder's full path, never with a password; empty for none
    pub backup: String,
    /// Keys this version doesn't know, kept
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for HistorySettings {
    fn default() -> HistorySettings {
        HistorySettings {
            enabled: true,
            git: String::new(),
            git_config: String::new(),
            backup: String::new(),
            other: Map::new(),
        }
    }
}

/// What the host may ask GGG's API for (`crates/online`): nothing until the
/// user says so and gives a contact
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OnlineSettings {
    /// Currency prices
    pub prices: bool,
    /// Who GGG can reach about the requests; empty for nobody, which turns
    /// everything here off
    pub contact: String,
    /// The user's own application registered with GGG, for logging in to
    /// import characters; empty for none, as there is no default
    pub client_id: String,
    /// Keys this version doesn't know, kept
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl OnlineSettings {
    /// Whether anything here is turned on
    pub fn wanted(&self) -> bool {
        self.prices || !self.client_id.is_empty()
    }
}

impl HistorySettings {
    /// What `crates/history` finds git with
    pub fn git_options(&self) -> GitOptions {
        let path = |s: &str| {
            let s = s.trim();
            (!s.is_empty()).then(|| PathBuf::from(s))
        };
        GitOptions {
            enabled: self.enabled,
            program: path(&self.git),
            config: path(&self.git_config),
        }
    }

    /// The git these settings give (`POB_GIT` still overrides them):
    /// `Ok(None)` when the history is off, an error saying why when it is
    /// on and git can't be used
    pub fn git(&self) -> std::result::Result<Option<Git>, history::Error> {
        Git::from_options(&self.git_options())
    }
}

/// The defaults of `pob agent`'s container (docs/agent.md). Only what a user
/// has a reason to change: no setting takes a protection away.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentSettings {
    /// `auto`, `podman` or `docker`
    pub engine: String,
    /// Hosts allowed besides the harness's list, as `pob agent --allow`
    /// takes them
    pub allow: Vec<String>,
    /// The limits; empty for `pob agent`'s own
    pub memory: String,
    pub cpus: String,
    pub pids: String,
    /// Keys this version doesn't know, kept
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for AgentSettings {
    fn default() -> AgentSettings {
        AgentSettings {
            engine: "auto".into(),
            allow: Vec::new(),
            memory: String::new(),
            cpus: String::new(),
            pids: String::new(),
            other: Map::new(),
        }
    }
}

impl AgentSettings {
    /// Checks every value as [`Settings::set`] does: the file may have been
    /// edited by hand
    pub fn check(&self) -> Result<()> {
        engine(&self.engine)?;
        for h in &self.allow {
            check_host(h).map_err(|e| Error::Invalid(format!("agent.allow: {e}")))?;
        }
        memory(&self.memory)?;
        cpus(&self.cpus)?;
        pids(&self.pids)
    }
}

fn engine(value: &str) -> Result<()> {
    if ["auto", "podman", "docker"].contains(&value) {
        return Ok(());
    }
    Err(Error::Invalid(format!(
        "agent.engine is auto, podman or docker, not {value:?}"
    )))
}

/// Whether `s` is an entry of `pob-proxy`'s allowlist: `host`, `host:port`
/// or `*.domain` (`Entry::parse` in crates/proxy, which stands alone and
/// checks it again)
pub fn check_host(s: &str) -> std::result::Result<(), String> {
    let (host, port) = s.rsplit_once(':').unwrap_or((s, "443"));
    let (name, wildcard) = match host.strip_prefix("*.") {
        Some(h) => (h, true),
        None => (host, false),
    };
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let ok = name.len() <= 253
        && name.split('.').all(label)
        && (!wildcard || name.contains('.'))
        && digits(port)
        && port.parse::<u16>().is_ok_and(|p| p != 0);
    if ok {
        Ok(())
    } else {
        Err(format!("{s:?} is not host, host:port or *.domain"))
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

// The limits: 0, which Podman and Docker take for no limit, is refused

fn memory(value: &str) -> Result<()> {
    let ok = value.is_empty()
        || value
            .strip_suffix(['m', 'g'])
            .is_some_and(|n| digits(n) && n.parse::<u32>().is_ok_and(|n| n > 0));
    ok.then_some(()).ok_or_else(|| {
        Error::Invalid(format!(
            "agent.memory is a number of megabytes or gigabytes, 512m or 8g, not {value:?}"
        ))
    })
}

fn cpus(value: &str) -> Result<()> {
    let ok = value.is_empty()
        || (value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && value.parse::<f64>().is_ok_and(|n| n >= 0.01));
    ok.then_some(()).ok_or_else(|| {
        Error::Invalid(format!(
            "agent.cpus is a number of CPUs, 0.01 or more, not {value:?}"
        ))
    })
}

fn pids(value: &str) -> Result<()> {
    let ok = value.is_empty() || (digits(value) && value.parse::<u32>().is_ok_and(|n| n > 0));
    ok.then_some(()).ok_or_else(|| {
        Error::Invalid(format!(
            "agent.pids is a number of processes, 1 or more, not {value:?}"
        ))
    })
}

/// Where the settings file is: `POB_SETTINGS` if set, else `settings.json`
/// in [`APP_DIR`] in the user's config directory (`%APPDATA%` on Windows,
/// `~/Library/Application Support` on macOS, `$XDG_CONFIG_HOME` or
/// `~/.config` elsewhere). `None` when there is no such directory.
pub fn default_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(SETTINGS_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    config_dir().map(|d| d.join(APP_DIR).join(FILE))
}

fn config_dir() -> Option<PathBuf> {
    let var = |v: &str| {
        std::env::var_os(v)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    }
}

impl Settings {
    /// The settings in `path`; the defaults if there is no file
    pub fn load(path: &Path) -> Result<Settings> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => {
                return Err(Error::Io {
                    what: format!("reading {}", path.display()),
                    source: e,
                });
            }
        };
        if text.trim().is_empty() {
            return Ok(Settings::default());
        }
        serde_json::from_str(&text).map_err(|e| Error::Parse {
            path: path.to_path_buf(),
            message: e.to_string(),
        })
    }

    /// Writes the settings to `path`, with its directory, through a file
    /// beside it so a crash never leaves half a file
    pub fn save(&self, path: &Path) -> Result<()> {
        let io = |what: &str, p: &Path| {
            let what = format!("{what} {}", p.display());
            move |source| Error::Io { what, source }
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(io("creating", dir))?;
        }
        let mut text = serde_json::to_string_pretty(self).expect("settings serialize");
        text.push('\n');
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, text).map_err(io("writing", &tmp))?;
        std::fs::rename(&tmp, path).map_err(io("replacing", path))
    }

    /// The value of the setting `key` (one of [`KEYS`]), as text
    pub fn get(&self, key: &str) -> Result<String> {
        let h = &self.history;
        let a = &self.agent;
        Ok(match key {
            "history.enabled" => h.enabled.to_string(),
            "history.git" => h.git.clone(),
            "history.gitConfig" => h.git_config.clone(),
            "history.backup" => h.backup.clone(),
            "online.prices" => self.online.prices.to_string(),
            "online.contact" => self.online.contact.clone(),
            "online.clientId" => self.online.client_id.clone(),
            "agent.engine" => a.engine.clone(),
            "agent.allow" => a.allow.join(" "),
            "agent.memory" => a.memory.clone(),
            "agent.cpus" => a.cpus.clone(),
            "agent.pids" => a.pids.clone(),
            _ => return Err(Error::UnknownKey(key.to_string())),
        })
    }

    /// Sets the setting `key` (one of [`KEYS`]) from text: `true`/`false`
    /// (or `on`/`off`, `yes`/`no`, `1`/`0`) for a switch, a path or empty
    /// for a path, hosts separated by spaces or commas for a list of them
    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let h = &mut self.history;
        let a = &mut self.agent;
        let lower = value.trim().to_ascii_lowercase();
        match key {
            "history.enabled" => h.enabled = switch(key, value)?,
            "history.git" => h.git = value.trim().to_string(),
            "history.gitConfig" => h.git_config = value.trim().to_string(),
            "history.backup" => {
                let value = value.trim();
                if !value.is_empty() {
                    history::backup::check_remote(value)
                        .map_err(|e| Error::Invalid(e.to_string()))?;
                }
                h.backup = value.to_string();
            }
            "online.prices" => self.online.prices = switch(key, value)?,
            "online.contact" => {
                let value = value.trim();
                if !value.is_empty() {
                    online::ggg::check_contact(value).map_err(Error::Invalid)?;
                }
                self.online.contact = value.to_string();
            }
            "online.clientId" => {
                let value = value.trim();
                if !value.is_empty() {
                    online::ggg::check_client_id(value).map_err(Error::Invalid)?;
                }
                self.online.client_id = value.to_string();
            }
            "agent.engine" => {
                let name = if lower.is_empty() { "auto" } else { &lower };
                engine(name)?;
                a.engine = name.to_string();
            }
            "agent.allow" => {
                let hosts: Vec<String> = lower
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|h| !h.is_empty())
                    .map(String::from)
                    .collect();
                for h in &hosts {
                    check_host(h).map_err(|e| Error::Invalid(format!("agent.allow: {e}")))?;
                }
                a.allow = hosts;
            }
            "agent.memory" => {
                memory(&lower)?;
                a.memory = lower;
            }
            "agent.cpus" => {
                cpus(&lower)?;
                a.cpus = lower;
            }
            "agent.pids" => {
                pids(&lower)?;
                a.pids = lower;
            }
            _ => return Err(Error::UnknownKey(key.to_string())),
        }
        Ok(())
    }
}

fn switch(key: &str, value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Ok(true),
        "false" | "off" | "no" | "0" => Ok(false),
        _ => Err(Error::Invalid(format!(
            "{key} is true or false, not {value:?}"
        ))),
    }
}
