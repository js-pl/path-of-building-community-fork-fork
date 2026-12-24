//! `pob agent <harness>`: the harness in the default container (docs/agent.md,
//! "The default container"), or with `--no-container` in this terminal.
//!
//! Started from here, on every platform:
//!
//! ```text
//! agent container (internal network, no route out)
//!   HTTPS_PROXY=pob-proxy:3128 ──▶ proxy container ──▶ the harness's hosts
//!   http://pob-proxy:8731/mcp  ──▶   (route)      ──▶ the host's MCP endpoint
//! ```
//!
//! The route reaches the host's endpoint (`127.0.0.1:8731`) in a way per
//! platform ([`Route`]): on Linux a Unix socket `pob agent` forwards from,
//! mounted into the proxy alone; on macOS gvproxy's `host.containers.internal`,
//! which lands on the Mac's loopback; on Windows in WSL's NAT mode, a port
//! `pob agent` forwards from on the WSL adapter's address only, and in
//! mirrored mode a relay container on the podman machine's own network,
//! whose loopback is Windows'.
//!
//! The containers run in Podman, or in Docker where Podman isn't there
//! ([`Engine`]). Docker's route is the Unix socket on Linux and Docker
//! Desktop's `host.docker.internal` elsewhere. What Docker does differently
//! and the sandbox depends on is checked first ([`check_docker`]).
//!
//! This file holds what is decided without running anything (the
//! arguments, the configs, the platform's route), so it is tested; `run`
//! does the rest.

use std::net::{IpAddr, SocketAddr};

/// The images' build context, shipped in `pob`: the Containerfile, the
/// allowlists and the proxy's source
pub const CONTEXT: &[(&str, &str)] = &[
    (
        "Containerfile",
        include_str!("../../../container/Containerfile"),
    ),
    (
        "allow/claude.txt",
        include_str!("../../../container/allow/claude.txt"),
    ),
    (
        "allow/codex.txt",
        include_str!("../../../container/allow/codex.txt"),
    ),
    ("proxy/Cargo.toml", include_str!("../../proxy/Cargo.toml")),
    ("proxy/src/main.rs", include_str!("../../proxy/src/main.rs")),
];

/// The images' tag: a hash of the context, so a `pob` with another
/// Containerfile (other harness versions) builds its own
pub fn context_tag() -> String {
    // FNV-1a, 64 bits: a name, not a check
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (path, text) in CONTEXT {
        for b in path.bytes().chain([0]).chain(text.bytes()).chain([0]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// The proxy's port for HTTPS, and the route's to the MCP endpoint
pub const PROXY_PORT: u16 = 3128;
pub const ROUTE_PORT: u16 = 8731;
/// The MCP endpoint as the harness sees it
pub fn endpoint_url() -> String {
    format!("http://pob-proxy:{ROUTE_PORT}{}", host::http::PATH)
}

/// The limits the agent container runs with (docs/agent.md): 4 GB, 2 CPUs
/// and 512 processes, unless the settings say otherwise
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub memory: String,
    pub cpus: String,
    pub pids: String,
}

impl Limits {
    pub fn new(s: &settings::AgentSettings) -> Limits {
        let or = |v: &str, default: &str| if v.is_empty() { default } else { v }.to_string();
        Limits {
            memory: or(&s.memory, "4g"),
            cpus: or(&s.cpus, "2"),
            pids: or(&s.pids, "512"),
        }
    }
}

/// What runs the containers
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Podman,
    Docker,
}

/// The oldest Docker Engine (its major version) that runs the sandbox: 28.0
/// brought internal networks on which the host has no address
pub const DOCKER_MIN: u32 = 28;
/// `node`'s uid in Docker's agent image. A Docker daemon run by root has no
/// user namespace by default, so a uid in the container is that uid on the
/// host, and the image's 1000 is most often the user's own; this one is
/// nobody's. Rootless Podman maps 1000 to a subordinate uid.
pub const DOCKER_UID: &str = "65533";

impl Engine {
    /// `--engine`; `None` in it for `auto`
    pub fn parse(s: &str) -> Result<Option<Engine>, String> {
        match s {
            "auto" => Ok(None),
            "podman" => Ok(Some(Engine::Podman)),
            "docker" => Ok(Some(Engine::Docker)),
            _ => Err(format!("{s}: the engines are auto, podman and docker")),
        }
    }

    /// The name shown
    pub fn name(self) -> &'static str {
        match self {
            Engine::Podman => "Podman",
            Engine::Docker => "Docker",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Engine::Podman => "podman",
            Engine::Docker => "docker",
        }
    }

    /// The variable that names another binary
    pub fn env(self) -> &'static str {
        match self {
            Engine::Podman => "POB_PODMAN",
            Engine::Docker => "POB_DOCKER",
        }
    }

    /// Whether `--version`'s answer is this engine's: `docker` may be
    /// Podman's own stand-in (the podman-docker package)
    pub fn is_version(self, out: &str) -> bool {
        self == Engine::Podman || !out.to_ascii_lowercase().contains("podman")
    }

    /// The name of the host as a container sees it, where the containers
    /// are in a virtual machine
    fn host_alias(self) -> &'static str {
        match self {
            Engine::Podman => "host.containers.internal",
            Engine::Docker => "host.docker.internal",
        }
    }

    /// Succeeds when the image is there
    pub fn image_exists(self, image: &str) -> Vec<String> {
        match self {
            Engine::Podman => vec!["image", "exists", image],
            Engine::Docker => vec!["image", "inspect", "-f", "{{.Id}}", image],
        }
        .into_iter()
        .map(String::from)
        .collect()
    }

    /// Builds one of the images from the context in `dir`
    pub fn build_args(self, target: &str, image: &str, dir: &str, rebuild: bool) -> Vec<String> {
        let mut v = vec!["build", "--target", target, "-t", image];
        let file = format!("{dir}/Containerfile");
        let uid = format!("NODE_UID={DOCKER_UID}");
        if self == Engine::Docker {
            // Docker looks for a Dockerfile
            v.extend(["-f", &file, "--build-arg", &uid]);
        }
        if rebuild {
            v.push(match self {
                Engine::Podman => "--pull=always",
                Engine::Docker => "--pull",
            });
            v.push("--no-cache");
        }
        v.push(dir);
        v.into_iter().map(String::from).collect()
    }

    /// The run's network: no route out and no names from outside. Docker
    /// gives the host an address on an internal network, on which the agent
    /// would reach every service of the host that listens on all
    /// addresses; `isolated` leaves that address out. Its resolver can't be
    /// turned off, but passes nothing on from an internal network.
    pub fn network_args(self, name: &str) -> Vec<String> {
        let mut v = vec!["network", "create", "--internal"];
        v.extend(match self {
            Engine::Podman => &["--disable-dns"][..],
            Engine::Docker => &[
                "--ipv6=false",
                "-o",
                "com.docker.network.bridge.gateway_mode_ipv4=isolated",
            ],
        });
        v.push(name);
        v.into_iter().map(String::from).collect()
    }

    /// The engine's default network, the proxy's way out
    pub fn outside(self) -> &'static str {
        match self {
            Engine::Podman => "podman",
            Engine::Docker => "bridge",
        }
    }

    /// Removes a container at once
    pub fn remove_args(self, container: &str) -> Vec<String> {
        match self {
            Engine::Podman => vec!["rm", "-f", "-t", "0", container],
            // Docker's `-f` kills at once
            Engine::Docker => vec!["rm", "-f", container],
        }
        .into_iter()
        .map(String::from)
        .collect()
    }
}

/// The engine to use: the one wanted, else Podman, else Docker. `runs` says
/// why an engine can't be used; `named` is whether `POB_PODMAN` names a
/// Podman, which is then not passed over for Docker.
pub fn choose(
    want: Option<Engine>,
    named: bool,
    runs: impl Fn(Engine) -> Result<(), String>,
) -> Result<Engine, String> {
    if let Some(e) = want.or(named.then_some(Engine::Podman)) {
        return runs(e).map(|()| e);
    }
    [Engine::Podman, Engine::Docker]
        .into_iter()
        .find(|e| runs(*e).is_ok())
        .ok_or_else(|| "no Podman or Docker".into())
}

/// A Docker that can run the sandbox
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Docker {
    /// Docker Desktop: the daemon is in a virtual machine
    pub desktop: bool,
    /// What the user should know: what this Docker doesn't give
    pub notes: Vec<String>,
}

/// Checks a Docker daemon from `docker info` as JSON and the address the
/// client calls it on; `linux` is whether `pob` runs on Linux. What the
/// sandbox can't do without is an error; what is weaker than with rootless
/// Podman is a note.
pub fn check_docker(info: &str, address: &str, linux: bool) -> Result<Docker, String> {
    let v: serde_json::Value =
        serde_json::from_str(info).map_err(|e| format!("docker info: {e}"))?;
    let text = |k: &str| v[k].as_str().unwrap_or_default();
    // The route's socket and the token are this machine's
    if !address.starts_with("unix://") && !address.starts_with("npipe://") {
        return Err(format!(
            "the Docker daemon is at {address}; it has to be this machine's (a socket)"
        ));
    }
    if text("OSType") != "linux" {
        return Err(format!(
            "Docker runs {:?} containers; the images are Linux's",
            text("OSType")
        ));
    }
    let version = text("ServerVersion");
    let major = version
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok());
    if major.is_none_or(|m| m < DOCKER_MIN) {
        return Err(format!(
            "Docker Engine {version:?} can't keep the agent from the host's own services; \
             {DOCKER_MIN}.0 or later can"
        ));
    }
    let desktop = text("OperatingSystem") == "Docker Desktop";
    let mut notes = Vec::new();
    let options: Vec<&str> = v["SecurityOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o.as_str())
        .collect();
    let mapped = |name: &str| {
        options
            .iter()
            .any(|o| o.split(',').any(|f| f == format!("name={name}")))
    };
    if linux && !desktop && !mapped("rootless") && !mapped("userns") {
        notes.push(
            "this Docker's daemon runs as root without a user namespace: the limits on the \
             agent are the same, but a flaw that lets it out of the container does more harm \
             than with rootless Podman or rootless Docker"
                .into(),
        );
    }
    let missing: Vec<&str> = [
        ("MemoryLimit", "memory"),
        ("CpuCfsQuota", "CPU"),
        ("PidsLimit", "process"),
    ]
    .into_iter()
    .filter(|(k, _)| v[k] != true)
    .map(|(_, name)| name)
    .collect();
    if !missing.is_empty() {
        notes.push(format!(
            "this Docker doesn't enforce the container's {} limit",
            missing.join(" and ")
        ));
    }
    Ok(Docker { desktop, notes })
}

/// The way to the host from Docker's containers: the mounted socket where
/// the daemon is on this Linux, else the virtual machine's name for the host
pub fn docker_route(d: &Docker, linux: bool) -> Route {
    if linux && !d.desktop {
        Route::Unix
    } else {
        Route::HostAlias
    }
}

/// The variables that send the harness to the proxy, as the image sets
/// them. Docker's client puts the proxies of `~/.docker/config.json` in
/// every container, over the image's, with any password in them; it leaves
/// out those given on the command line.
fn proxy_env() -> Vec<String> {
    let proxy = format!("http://pob-proxy:{PROXY_PORT}");
    let none = "pob-proxy,localhost,127.0.0.1";
    [
        ("HTTPS_PROXY", proxy.as_str()),
        ("HTTP_PROXY", &proxy),
        ("NO_PROXY", none),
        ("FTP_PROXY", ""),
        ("ALL_PROXY", ""),
    ]
    .into_iter()
    .flat_map(|(k, v)| [format!("{k}={v}"), format!("{}={v}", k.to_lowercase())])
    .flat_map(|e| ["--env".to_string(), e])
    .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harness {
    Claude,
    Codex,
}

impl Harness {
    pub fn parse(s: &str) -> Option<Harness> {
        match s {
            "claude" | "claude-code" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            _ => None,
        }
    }

    /// The name `pob agent` takes, and the volumes'
    pub fn name(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        }
    }

    /// The connection's name: its commits' `Source: agent <name>`, its
    /// agent directory's prefix
    pub fn connection(self) -> &'static str {
        match self {
            Harness::Claude => "claude-code",
            Harness::Codex => "codex",
        }
    }

    /// The command in the container: the harness with the endpoint, its
    /// token read from `POB_TOKEN` (set from this process's environment,
    /// so it is on no command line)
    pub fn container_command(self, extra: &[String]) -> Vec<String> {
        let url = endpoint_url();
        let mut v: Vec<String> = match self {
            // Claude Code takes the config as JSON; the shell puts the token in
            Harness::Claude => vec![
                "sh".into(),
                "-c".into(),
                format!(
                    "exec claude --mcp-config \"{{\\\"mcpServers\\\":{{\\\"pob\\\":{{\\\"type\\\":\\\"http\\\",\
                     \\\"url\\\":\\\"{url}\\\",\\\"headers\\\":{{\\\"Authorization\\\":\\\"Bearer $POB_TOKEN\\\"}}}}}}}}\" \"$@\""
                ),
                "claude".into(),
            ],
            // Codex reads a bearer token from a variable it is named
            Harness::Codex => vec![
                "codex".into(),
                "-c".into(),
                format!("mcp_servers.pob.url=\"{url}\""),
                "-c".into(),
                "mcp_servers.pob.bearer_token_env_var=\"POB_TOKEN\"".into(),
            ],
        };
        v.extend(extra.iter().cloned());
        v
    }

    /// The command with `--no-container`: the harness here, with `pob mcp`
    /// on stdio (`mcp` is `pob mcp`'s full command line)
    pub fn local_command(self, mcp: &[String], extra: &[String]) -> Vec<String> {
        let mut v = match self {
            Harness::Claude => {
                let config = serde_json::json!({ "mcpServers": { "pob": {
                    "type": "stdio", "command": mcp[0], "args": &mcp[1..] } } });
                vec![
                    "claude".to_string(),
                    "--mcp-config".into(),
                    config.to_string(),
                ]
            }
            Harness::Codex => vec![
                "codex".to_string(),
                "-c".into(),
                format!("mcp_servers.pob.command={}", serde_json::json!(mcp[0])),
                "-c".into(),
                format!("mcp_servers.pob.args={}", serde_json::json!(&mcp[1..])),
            ],
        };
        v.extend(extra.iter().cloned());
        v
    }
}

/// How the proxy reaches the host's MCP endpoint
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// Linux: a Unix socket `pob agent` forwards from, in a directory
    /// mounted into the proxy at `/run/pob`
    Unix,
    /// macOS, and Docker Desktop: the name the virtual machine maps to
    /// this machine's loopback
    HostAlias,
    /// Windows in WSL's NAT mode: a port `pob agent` forwards from, on the
    /// Windows side of the WSL adapter (the machine's default gateway)
    Gateway(IpAddr),
    /// Windows in WSL's mirrored mode: a relay container on the podman
    /// machine's network, where `127.0.0.1` is Windows' loopback too. It
    /// listens on a Unix socket in a volume it shares with the proxy, so
    /// no port is opened anywhere
    Relay,
}

/// Where the proxy container finds the socket of [`Route::Unix`] and
/// [`Route::Relay`]
pub const ROUTE_SOCKET: &str = "/run/pob/mcp.sock";

impl Route {
    /// The proxy's `--route` upstream; `port` is the forwarded port for
    /// [`Route::Gateway`], the endpoint's for [`Route::HostAlias`]
    pub fn upstream(&self, engine: Engine, port: u16) -> String {
        match self {
            Route::Unix | Route::Relay => format!("unix:{ROUTE_SOCKET}"),
            Route::HostAlias => format!("{}:{port}", engine.host_alias()),
            Route::Gateway(ip) => match ip {
                IpAddr::V6(_) => format!("[{ip}]:{port}"),
                IpAddr::V4(_) => format!("{ip}:{port}"),
            },
        }
    }
}

/// Whether a `.wslconfig` turns on WSL's mirrored networking. NAT is the
/// default ("Accessing network applications with WSL", Microsoft Learn);
/// `networkingMode=mirrored` in `[wsl2]` turns mirrored on.
pub fn wsl_mirrored(wslconfig: &str) -> bool {
    let mut section = String::new();
    for line in wslconfig.lines() {
        let line = line.split(['#', ';']).next().unwrap_or_default().trim();
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_ascii_lowercase();
        } else if section == "wsl2"
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("networkingMode")
        {
            return v.trim().trim_matches('"').eq_ignore_ascii_case("mirrored");
        }
    }
    false
}

/// Whether the podman machine runs in WSL's mirrored mode: what `wslinfo
/// --networking-mode` says in it (the mode in force), else what
/// `.wslconfig` asks for
pub fn mirrored(wslinfo: Option<&str>, wslconfig: &str) -> bool {
    match wslinfo.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("mirrored") => true,
        Some("nat") => false,
        _ => wsl_mirrored(wslconfig),
    }
}

/// The default gateway in `ip route show default`'s output
pub fn default_gateway(ip_route: &str) -> Option<IpAddr> {
    ip_route.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "default" && w.next()? == "via")
            .then(|| w.next()?.parse().ok())
            .flatten()
    })
}

/// The run's names: network, containers, volumes
pub struct Names {
    pub network: String,
    pub proxy: String,
    /// [`Route::Relay`]'s container, and the volume with its socket
    pub relay: String,
    pub agent: String,
    pub login: String,
    pub scratch: String,
}

impl Names {
    pub fn new(h: Harness, run: &str) -> Names {
        Names {
            network: format!("pob-agent-{run}"),
            proxy: format!("pob-proxy-{run}"),
            relay: format!("pob-relay-{run}"),
            agent: format!("pob-agent-{run}"),
            login: format!("pob-login-{}", h.name()),
            scratch: format!("pob-scratch-{}", h.name()),
        }
    }
}

/// The defensive defaults both containers share
fn hardening(engine: Engine) -> Vec<String> {
    let mut v = vec![
        "--read-only",
        "--cap-drop",
        "all",
        "--security-opt",
        "no-new-privileges",
    ];
    if engine == Engine::Docker {
        // Docker's own seccomp profile even where the daemon's default is
        // another or none, and no image of this name from a registry
        v.extend(["--security-opt", "seccomp=builtin", "--pull", "never"]);
    }
    v.into_iter().map(String::from).collect()
}

/// `podman run` for the relay of [`Route::Relay`] (Podman's alone), detached, on the
/// network of the machine Podman runs on: `pob-proxy` with one route, from
/// the socket in its volume to the host's endpoint
pub fn relay_args(n: &Names, image: &str, endpoint: SocketAddr) -> Vec<String> {
    let mut v: Vec<String> = [
        "run",
        "-d",
        "--rm",
        "--name",
        &n.relay,
        "--network",
        "host",
        "-v",
        // `U`: the volume belongs to the image's user
        &format!("{}:/run/pob:U", n.relay),
        "--security-opt",
        "label=disable",
        "--memory",
        "256m",
        "--pids-limit",
        "256",
    ]
    .map(String::from)
    .to_vec();
    v.extend(hardening(Engine::Podman));
    v.extend([
        image.into(),
        "--route".into(),
        format!("unix:{ROUTE_SOCKET}={endpoint}"),
    ]);
    v
}

/// `run` for the proxy, detached, on the internal network only
/// (the network with a route out is connected after)
#[allow(clippy::too_many_arguments)]
pub fn proxy_args(
    engine: Engine,
    n: &Names,
    image: &str,
    h: Harness,
    route: &Route,
    upstream_port: u16,
    route_dir: Option<&str>,
    allow: &[String],
) -> Vec<String> {
    let mut v: Vec<String> = [
        "run",
        "-d",
        "--rm",
        "--name",
        &n.proxy,
        "--network",
        &n.network,
    ]
    .map(String::from)
    .to_vec();
    v.extend(hardening(engine));
    v.extend(
        ["--memory", "256m", "--pids-limit", "256"]
            .map(String::from)
            .to_vec(),
    );
    match route {
        Route::Unix => {
            let dir = route_dir.expect("the Unix route's directory");
            // The proxy alone sees the socket; SELinux would refuse the
            // connection to a process outside, so the proxy runs unlabelled
            v.extend([
                "-v".into(),
                format!("{dir}:/run/pob"),
                "--security-opt".into(),
                "label=disable".into(),
            ]);
        }
        // The relay's socket, in the volume the two share
        Route::Relay => v.extend([
            "-v".into(),
            format!("{}:/run/pob", n.relay),
            "--security-opt".into(),
            "label=disable".into(),
        ]),
        Route::HostAlias | Route::Gateway(_) => {}
    }
    v.push(image.into());
    v.extend([
        "--listen".into(),
        format!("0.0.0.0:{PROXY_PORT}"),
        "--allow".into(),
        format!("/etc/pob-proxy/{}.txt", h.name()),
        "--route".into(),
        format!(
            "0.0.0.0:{ROUTE_PORT}={}",
            route.upstream(engine, upstream_port)
        ),
    ]);
    for a in allow {
        v.extend(["--allow-host".into(), a.clone()]);
    }
    v
}

/// `run` for the harness, attached to the terminal
pub fn agent_args(
    engine: Engine,
    n: &Names,
    image: &str,
    proxy_ip: &str,
    tty: bool,
    limits: &Limits,
    command: &[String],
) -> Vec<String> {
    let mut v: Vec<String> = vec!["run".into(), "--rm".into(), "-i".into()];
    if tty {
        v.push("-t".into());
    }
    v.extend(
        [
            "--name",
            &n.agent,
            "--hostname",
            "pob-agent",
            "--network",
            &n.network,
            "--add-host",
            &format!("pob-proxy:{proxy_ip}"),
            "--env",
            "POB_TOKEN",
        ]
        .map(String::from),
    );
    v.extend(hardening(engine));
    if engine == Engine::Docker {
        v.extend(proxy_env());
    }
    v.extend(
        [
            "--tmpfs",
            "/tmp:rw,nosuid,nodev,size=1g",
            "-v",
            &format!("{}:/home/node", n.login),
            "-v",
            &format!("{}:/work", n.scratch),
            "--memory",
            &limits.memory,
            "--cpus",
            &limits.cpus,
            "--pids-limit",
            &limits.pids,
        ]
        .map(String::from),
    );
    v.push(image.into());
    v.extend(command.iter().cloned());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harnesses() {
        assert_eq!(Harness::parse("claude"), Some(Harness::Claude));
        assert_eq!(Harness::parse("codex"), Some(Harness::Codex));
        assert_eq!(Harness::parse("gemini"), None);

        // Claude Code: the config is JSON once the shell has put the token in
        let c = Harness::Claude.container_command(&["--resume".into()]);
        assert_eq!(c[..2], ["sh", "-c"]);
        assert_eq!(c[3..], ["claude", "--resume"]);
        let script = c[2].replace("$POB_TOKEN", "pob_x").replace("\\\"", "\"");
        let json = script
            .strip_prefix("exec claude --mcp-config \"")
            .and_then(|s| s.strip_suffix("\" \"$@\""))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(v["mcpServers"]["pob"]["url"], "http://pob-proxy:8731/mcp");
        assert_eq!(v["mcpServers"]["pob"]["type"], "http");
        assert_eq!(
            v["mcpServers"]["pob"]["headers"]["Authorization"],
            "Bearer pob_x"
        );
        // Codex: the token's variable, never the token
        let c = Harness::Codex.container_command(&[]);
        assert_eq!(
            c,
            [
                "codex",
                "-c",
                "mcp_servers.pob.url=\"http://pob-proxy:8731/mcp\"",
                "-c",
                "mcp_servers.pob.bearer_token_env_var=\"POB_TOKEN\""
            ]
        );

        let mcp = [
            "/bin/pob".to_string(),
            "mcp".into(),
            "--build".into(),
            "RF".into(),
        ];
        let c = Harness::Claude.local_command(&mcp, &[]);
        let v: serde_json::Value = serde_json::from_str(&c[2]).unwrap();
        assert_eq!(v["mcpServers"]["pob"]["command"], "/bin/pob");
        assert_eq!(
            v["mcpServers"]["pob"]["args"],
            serde_json::json!(["mcp", "--build", "RF"])
        );
        let c = Harness::Codex.local_command(&mcp, &[]);
        assert_eq!(c[2], "mcp_servers.pob.command=\"/bin/pob\"");
        assert_eq!(c[4], "mcp_servers.pob.args=[\"mcp\",\"--build\",\"RF\"]");
    }

    #[test]
    fn wslconfig() {
        assert!(!wsl_mirrored(""));
        assert!(!wsl_mirrored("[wsl2]\nmemory=8GB\n"));
        assert!(wsl_mirrored("[wsl2]\nnetworkingMode=mirrored\n"));
        assert!(wsl_mirrored(
            "[WSL2]\r\n  networkingmode = \"Mirrored\" # yes\r\n"
        ));
        assert!(!wsl_mirrored("[wsl2]\nnetworkingMode=NAT\n"));
        assert!(!wsl_mirrored("# networkingMode=mirrored\n[wsl2]\n"));
        assert!(!wsl_mirrored("[experimental]\nnetworkingMode=mirrored\n"));

        // The mode in force wins over the file; without `wslinfo` (an older
        // WSL), or a mode it doesn't tell apart, the file decides
        let on = "[wsl2]\nnetworkingMode=mirrored\n";
        assert!(mirrored(Some("mirrored\r\n"), ""));
        assert!(!mirrored(Some("nat\n"), on));
        assert!(mirrored(None, on));
        assert!(!mirrored(None, ""));
        assert!(mirrored(Some("sh: wslinfo: not found"), on));
    }

    #[test]
    fn gateways() {
        let out = "default via 172.25.16.1 dev eth0 proto kernel\n172.25.16.0/20 dev eth0\n";
        assert_eq!(default_gateway(out), Some("172.25.16.1".parse().unwrap()));
        assert_eq!(default_gateway("172.25.16.0/20 dev eth0\n"), None);
        assert_eq!(default_gateway("default dev eth0\n"), None);
        let g = Route::Gateway("172.25.16.1".parse().unwrap());
        assert_eq!(g.upstream(Engine::Podman, 40001), "172.25.16.1:40001");
        assert_eq!(
            Route::HostAlias.upstream(Engine::Podman, 8731),
            "host.containers.internal:8731"
        );
        assert_eq!(
            Route::HostAlias.upstream(Engine::Docker, 8731),
            "host.docker.internal:8731"
        );
        assert_eq!(
            Route::Unix.upstream(Engine::Podman, 0),
            "unix:/run/pob/mcp.sock"
        );
        assert_eq!(
            Route::Relay.upstream(Engine::Podman, 0),
            "unix:/run/pob/mcp.sock"
        );
    }

    #[test]
    fn run_arguments() {
        let n = Names::new(Harness::Claude, "42");
        let p = proxy_args(
            Engine::Podman,
            &n,
            "pob-proxy:t",
            Harness::Claude,
            &Route::Unix,
            0,
            Some("/run/user/1000/pob-agent-42"),
            &["example.com".into()],
        );
        let s = p.join(" ");
        assert!(s.starts_with("run -d --rm --name pob-proxy-42 --network pob-agent-42 "));
        assert!(s.contains("--read-only --cap-drop all --security-opt no-new-privileges"));
        assert!(s.contains("-v /run/user/1000/pob-agent-42:/run/pob"));
        assert!(s.ends_with(
            "pob-proxy:t --listen 0.0.0.0:3128 --allow /etc/pob-proxy/claude.txt \
             --route 0.0.0.0:8731=unix:/run/pob/mcp.sock --allow-host example.com"
        ));
        // Only the Unix route mounts anything into the proxy
        let p = proxy_args(
            Engine::Podman,
            &n,
            "i",
            Harness::Codex,
            &Route::HostAlias,
            8731,
            None,
            &[],
        );
        assert!(!p.contains(&"-v".to_string()));

        // The relay: hardened like the proxy, on the machine's network, its
        // socket in a volume the proxy mounts and the agent doesn't
        let r = relay_args(&n, "pob-proxy:t", "127.0.0.1:8731".parse().unwrap()).join(" ");
        assert!(r.starts_with("run -d --rm --name pob-relay-42 --network host "));
        assert!(r.contains("-v pob-relay-42:/run/pob:U"));
        assert!(r.contains("--read-only --cap-drop all --security-opt no-new-privileges"));
        assert!(
            r.ends_with("pob-proxy:t --route unix:/run/pob/mcp.sock=127.0.0.1:8731"),
            "{r}"
        );
        let p = proxy_args(
            Engine::Podman,
            &n,
            "i",
            Harness::Claude,
            &Route::Relay,
            0,
            None,
            &[],
        )
        .join(" ");
        assert!(p.contains("-v pob-relay-42:/run/pob "));
        assert!(p.contains("--route 0.0.0.0:8731=unix:/run/pob/mcp.sock"));
        assert!(p.contains("--network pob-agent-42 "));

        let limits = Limits::new(&Default::default());
        let a = agent_args(
            Engine::Podman,
            &n,
            "pob-agent:t",
            "10.89.0.2",
            true,
            &limits,
            &["claude".into()],
        );
        let s = a.join(" ");
        for want in [
            "--network pob-agent-42",
            "--add-host pob-proxy:10.89.0.2",
            "--env POB_TOKEN",
            "--read-only",
            "--cap-drop all",
            "--security-opt no-new-privileges",
            "--tmpfs /tmp:rw,nosuid,nodev,size=1g",
            "-v pob-login-claude:/home/node",
            "-v pob-scratch-claude:/work",
            "--memory 4g",
            "--cpus 2",
            "--pids-limit 512",
        ] {
            assert!(s.contains(want), "{want} in {s}");
        }
        assert!(s.ends_with("pob-agent:t claude"));
        // Named volumes only: nothing of the host's is mounted
        for (i, w) in a.iter().enumerate() {
            if w == "-v" {
                assert!(!a[i + 1].starts_with('/'), "{}", a[i + 1]);
            }
        }
        assert!(!s.contains("pob-relay"), "the agent doesn't see the relay");
        assert!(!s.contains("POB_TOKEN="), "the token is on no command line");
    }

    #[test]
    fn choosing_an_engine() {
        use Engine::{Docker, Podman};
        let there = |engines: &'static [Engine]| {
            move |e: Engine| {
                engines
                    .contains(&e)
                    .then_some(())
                    .ok_or(format!("no {}", e.name()))
            }
        };
        // Podman whenever it is there
        assert_eq!(choose(None, false, there(&[Podman, Docker])), Ok(Podman));
        assert_eq!(choose(None, false, there(&[Podman])), Ok(Podman));
        assert_eq!(choose(None, false, there(&[Docker])), Ok(Docker));
        assert!(choose(None, false, there(&[])).is_err());
        // One asked for is never swapped for the other
        assert_eq!(
            choose(Some(Docker), false, there(&[Podman, Docker])),
            Ok(Docker)
        );
        assert!(choose(Some(Docker), false, there(&[Podman])).is_err());
        assert!(choose(Some(Podman), false, there(&[Docker])).is_err());
        assert!(choose(None, true, there(&[Docker])).is_err());
        assert_eq!(
            choose(Some(Docker), true, there(&[Podman, Docker])),
            Ok(Docker)
        );

        assert_eq!(Engine::parse("auto"), Ok(None));
        assert_eq!(Engine::parse("docker"), Ok(Some(Docker)));
        assert_eq!(Engine::parse("podman"), Ok(Some(Podman)));
        assert!(Engine::parse("lxc").is_err());
        assert!(Docker.is_version("Docker version 29.1.0, build 1"));
        assert!(!Docker.is_version("podman version 5.4.0"));
        assert!(Podman.is_version("podman version 5.4.0"));
    }

    /// `docker info` as Docker Engine answers it, with fields changed
    fn info(change: serde_json::Value) -> String {
        let mut v = serde_json::json!({
            "ServerVersion": "29.1.0", "OSType": "linux", "OperatingSystem": "Ubuntu 24.04 LTS",
            "SecurityOptions": ["name=apparmor", "name=seccomp,profile=builtin", "name=cgroupns"],
            "MemoryLimit": true, "PidsLimit": true, "CpuCfsQuota": true,
        });
        for (k, x) in change.as_object().unwrap() {
            v[k] = x.clone();
        }
        v.to_string()
    }

    #[test]
    fn dockers() {
        use serde_json::json;
        const SOCK: &str = "unix:///var/run/docker.sock";
        let check = |change| check_docker(&info(change), SOCK, true);

        // A daemon run by root works, and the user is told
        let d = check(json!({})).unwrap();
        assert!(!d.desktop);
        assert_eq!(d.notes.len(), 1);
        assert!(d.notes[0].contains("runs as root"));
        assert_eq!(docker_route(&d, true), Route::Unix);
        for o in ["name=rootless", "name=userns"] {
            let d = check(json!({ "SecurityOptions": ["name=seccomp,profile=builtin", o] }));
            assert_eq!(d.unwrap().notes, Vec::<String>::new(), "{o}");
        }
        // Limits the kernel doesn't give are told too
        let d = check(json!({ "PidsLimit": false, "CpuCfsQuota": null,
                              "SecurityOptions": ["name=rootless"] }))
        .unwrap();
        assert_eq!(
            d.notes,
            ["this Docker doesn't enforce the container's CPU and process limit"]
        );

        // Docker Desktop is in a virtual machine on every platform, so its
        // containers don't see this machine's sockets
        for linux in [true, false] {
            let s = info(json!({ "OperatingSystem": "Docker Desktop" }));
            let d = check_docker(&s, "npipe:////./pipe/docker_engine", linux).unwrap();
            assert!(d.desktop && d.notes.is_empty());
            assert_eq!(docker_route(&d, linux), Route::HostAlias);
        }

        // Refused: the internal network would have the host's address
        for old in ["27.5.1", "20.10.24", "", "dev"] {
            let e = check(json!({ "ServerVersion": old })).unwrap_err();
            assert!(e.contains("28.0 or later"), "{e}");
        }
        assert!(check(json!({ "ServerVersion": "28.0.0-rc.1" })).is_ok());
        assert!(check(json!({ "OSType": "windows" })).is_err());
        for far in ["tcp://192.168.1.5:2376", "ssh://me@box", ""] {
            assert!(check_docker(&info(json!({})), far, true).is_err(), "{far}");
        }
        assert!(check_docker("", SOCK, true).is_err());
    }

    #[test]
    fn engine_arguments() {
        let (p, d) = (Engine::Podman, Engine::Docker);
        assert_eq!(
            p.network_args("n").join(" "),
            "network create --internal --disable-dns n"
        );
        assert_eq!(
            d.network_args("n").join(" "),
            "network create --internal --ipv6=false \
             -o com.docker.network.bridge.gateway_mode_ipv4=isolated n"
        );
        assert_eq!(
            p.build_args("agent", "i:t", "/c", true).join(" "),
            "build --target agent -t i:t --pull=always --no-cache /c"
        );
        assert_eq!(
            d.build_args("agent", "i:t", "/c", true).join(" "),
            "build --target agent -t i:t -f /c/Containerfile --build-arg NODE_UID=65533 \
             --pull --no-cache /c"
        );
        assert!(
            !d.build_args("agent", "i", "/c", false)
                .contains(&"--pull".into())
        );
        assert_eq!(p.image_exists("i").join(" "), "image exists i");
        assert_eq!(d.image_exists("i").join(" "), "image inspect -f {{.Id}} i");
        assert_eq!(p.remove_args("c").join(" "), "rm -f -t 0 c");
        assert_eq!(d.remove_args("c").join(" "), "rm -f c");
        assert_eq!((p.outside(), d.outside()), ("podman", "bridge"));
    }

    /// Docker's containers have all of Podman's flags, and its own
    #[test]
    fn docker_run_arguments() {
        let n = Names::new(Harness::Claude, "42");
        let limits = Limits::new(&Default::default());
        let agent = |e| agent_args(e, &n, "i", "172.18.0.1", true, &limits, &["claude".into()]);
        let proxy = |e| {
            let dir = Some("/run/user/1000/pob-agent-42");
            proxy_args(e, &n, "i", Harness::Claude, &Route::Unix, 0, dir, &[])
        };
        for (p, d) in [
            (agent(Engine::Podman), agent(Engine::Docker)),
            (proxy(Engine::Podman), proxy(Engine::Docker)),
        ] {
            let mut rest = d.iter();
            for a in &p {
                assert!(rest.any(|x| x == a), "{a} in {}", d.join(" "));
            }
            let s = d.join(" ");
            assert!(s.contains("--security-opt seccomp=builtin --pull never"));
            for not in [
                "--privileged",
                "docker.sock",
                "--network host",
                "unconfined",
            ] {
                assert!(!s.contains(not), "{not} in {s}");
            }
        }
        let a = agent(Engine::Docker);
        let s = a.join(" ");
        // The user's proxies in ~/.docker/config.json stay out
        for k in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
            assert!(
                s.contains(&format!("--env {k}=http://pob-proxy:3128")),
                "{k}"
            );
        }
        for k in ["ALL_PROXY", "all_proxy", "FTP_PROXY", "ftp_proxy"] {
            assert!(a.contains(&format!("{k}=")), "{k}");
        }
        assert!(s.contains("--env POB_TOKEN ") && !s.contains("POB_TOKEN="));
        for (i, w) in a.iter().enumerate() {
            if w == "-v" {
                assert!(!a[i + 1].starts_with('/'), "{}", a[i + 1]);
            }
        }
    }

    /// The settings change the limits alone, and one left out keeps its
    /// default
    #[test]
    fn limits_from_the_settings() {
        let mut s = settings::Settings::default();
        s.set("agent.memory", "8g").unwrap();
        s.set("agent.pids", "1024").unwrap();
        let n = Names::new(Harness::Codex, "42");
        let args = |l: &Limits| agent_args(Engine::Podman, &n, "i", "10.89.0.2", false, l, &[]);
        let changed = args(&Limits::new(&s.agent)).join(" ");
        assert_eq!(
            changed,
            args(&Limits::new(&Default::default()))
                .join(" ")
                .replace("--memory 4g", "--memory 8g")
                .replace("--pids-limit 512", "--pids-limit 1024")
        );
        assert!(changed.contains("--memory 8g --cpus 2 --pids-limit 1024"));
    }

    #[test]
    fn the_context() {
        let tag = context_tag();
        assert_eq!(tag.len(), 16);
        assert_eq!(tag, context_tag());
        let file = CONTEXT[0].1;
        assert!(file.contains("AS proxy") && file.contains("AS agent"));
        // What `docker run` sets again is what the image sets
        for e in proxy_env().iter().filter(|e| e.contains("//")) {
            assert!(file.contains(e.as_str()), "{e}");
        }
        assert!(file.contains("ARG NODE_UID=1000"));
    }
}
