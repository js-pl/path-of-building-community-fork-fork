# Settings

The app's own settings file, `crates/settings`. Upstream keeps its options
in `Settings.xml` in its user folder, edited through its Options dialog
(`main:OpenOptionsPopup`, `LoadSettings`, `SaveSettings` in
`Modules/Main.lua`). We keep ours apart so both apps can be installed side
by side without writing each other's file.

## The file

`settings.json` in `path-of-building-fork-fork/` in the user's config
directory:

| Platform | Directory |
| --- | --- |
| Windows | `%APPDATA%` |
| macOS | `~/Library/Application Support` |
| Linux and others | `$XDG_CONFIG_HOME`, else `~/.config` |

`POB_SETTINGS` names another file, for scripts, tests or a portable
install.

```json
{
  "history": {
    "enabled": true,
    "git": "",
    "gitConfig": "",
    "backup": ""
  },
  "online": {
    "prices": false,
    "contact": "",
    "clientId": ""
  },
  "agent": {
    "engine": "auto",
    "allow": [],
    "memory": "",
    "cpus": "",
    "pids": ""
  }
}
```

- **A missing file** reads as the defaults; it is written on the first
  change.
- **Unknown keys are kept.** Sections and keys this version doesn't know
  survive a save, so an older and a newer version can share the file.
- **A broken file** (invalid JSON, a value of the wrong type) is an error
  that names it, and it is never overwritten.
- **Saving** goes through a file beside it, so a crash leaves the old file
  or the new one.

## The settings

| Key | Default | Meaning |
| --- | --- | --- |
| `history.enabled` | `true` | keep each build's versions in git ([history.md](history.md)) |
| `history.git` | empty | the git program, e.g. `C:\Program Files\Git\cmd\git.exe`; empty looks for `git` on the `PATH`, then for git for Windows where its installer puts it |
| `history.gitConfig` | empty | a gitconfig git reads instead of the user's global `~/.gitconfig` (`GIT_CONFIG_GLOBAL`, git 2.32 and later), e.g. for an identity of its own for the builds' commits; empty keeps the user's |
| `history.backup` | empty | the private repository the host pushes every build's versions to, an address or a folder's full path ([history.md](history.md#backup)); empty for none. One with a password or token in it is refused |
| `online.prices` | `false` | ask GGG's public API for currency prices, once an hour at most and only when someone looks at them ([agent.md](agent.md#built-currency-prices)) |
| `online.contact` | empty | an email address or link of yours, sent to GGG with every request as it asks for; without one nothing is asked for |
| `online.clientId` | empty | the client id of an application you registered with GGG yourself, for logging in to import a character ([agent.md](agent.md#built-the-login-and-a-character)); there is no default, as GGG takes no new applications now |
| `agent.engine` | `auto` | what runs `pob agent`'s container: `podman`, `docker`, or `auto` for Podman, else Docker; `--engine` goes before it |
| `agent.allow` | empty | hosts the container may reach over HTTPS besides its harness's own: `host`, `host:port` or `*.domain`, e.g. `registry.npmjs.org`; `--allow` adds more |
| `agent.memory` | empty | the container's memory limit, `512m` or `8g`; empty for `4g` |
| `agent.cpus` | empty | how many CPUs it may use, e.g. `1.5`; empty for 2 |
| `agent.pids` | empty | how many processes it may have; empty for 512 |

`POB_GIT` overrides `history.enabled` and `history.git` (a path, or `off`).

Turned on but unusable (a `git` that doesn't run, a `gitConfig` that isn't
there or with a git before 2.32, no git found), the history is not kept,
and the reason is shown rather than swallowed.

The `agent` settings are the defaults of `pob agent`'s container
([agent.md](agent.md#built-the-containers-defaults-in-the-settings)).
They widen or narrow what an agent in it may do, so mind who can write
this file: you, and every program that runs as you, a harness outside the
container (`--no-container`, `pob agents install`) included. An agent in
the container can't, nor can one through the agent API. No limit can be
turned off, and a value the setting doesn't take stops `pob agent`, also
when it was written by hand.

## On the command line

```text
pob settings                    the file, every setting, and the git it gives
pob settings <key>              one setting
pob settings <key> <value>      sets it: true or false (on/off, yes/no, 1/0), a path, a
                                number, hosts ("a.com *.b.org"), "" to clear
```

## The Options dialog

The web app's Options dialog, opened where upstream's Options button is,
with upstream's options to be ported over time. It has the sections Build
history and Online for the settings above, and shows them only on the host,
which reads and writes this file; in the browser alone there is neither a
git nor a request to GGG. The `agent` settings are for the command
line alone. The `online` settings and the backup take effect
at once there, the others and a `pob settings` when the host starts again.
