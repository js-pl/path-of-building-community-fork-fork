# Review of the build history, with proposals

**Status: accepted, all as recommended** (2026-12-24; the
[list](#decisions) at the end). It is built in the order suggested below;
[history.md](history.md) says what works now. The review stays as written:
it covers what [history.md](history.md) and [agent.md](agent.md) ("Build
history") described, as the code stood at `fd6c921`.

"Reproduced" means it was run on Linux with git 2.43, with `pob history`, a
real `pob host --headless`, or a small program on `host::FsStore` in a
scratch directory. Windows points are read from the code, not run. Costs are
in pull requests (PRs): *small* is one focused PR, *medium* is two or three.

## In short

- The base is sound: a repository per build, an agent's step committed
  before it answers, a history that only grows. Keep it.
- **Loadouts should stay sets inside the one XML, not become git branches.**
  What makes branches attractive (switch, compare, bring changes over, a
  history of its own) can be had on the sets, and sharing with upstream
  keeps working.
- **Show the commit id as the version.** This also fixes a bug: after a host
  restart, an agent's outdated `expect` can be accepted.
- **Fix robustness first.** Versions can go missing from the history without
  a word, and a failing history is reported only on the host's stderr.

## 1. Loadouts as branches

### Today

A loadout isn't stored anywhere. Upstream derives the list from titles
(`buildMode:SyncLoadouts` in `Modules/Build.lua`; ours is
`compute_loadouts` in `crates/session/src/typed/item_list.rs`): a tree, item,
skill and config set with the same title, or the same `{id}` in it. A set
that is the only one of its kind belongs to every loadout, and `{1,2}` puts a
set in two. All sets are in one `build.xml`.

These parts belong to no loadout: the items (one list, sets refer to them by
id), level, bandit and pantheon (attributes of `<Build>`), notes and party.

The web app has no loadout picker yet, only one picker per kind of set. The
session already answers upstream's (`buildLoadouts` in `build_controls.rs`).

### What branches would mean

| | With a branch per loadout | Problem |
| --- | --- | --- |
| **Switch** | check out the branch, load its `build.xml` | the host has one session and one file per build, so two pages on two loadouts need two of each; a grant and `expect` would have to name the branch |
| **Edit something shared** | commit it to every branch | a new level, or an item used by three loadouts, is three commits, or the loadouts drift apart |
| **Compare** | calculate both branches' builds | none, but two sets in one file compare just as well |
| **Merge** | `git merge` | works on lines, not on builds (below) |
| **Share** | put all branches together into one XML, split it again on import | has to rebuild shared sets, `{1,2}` links and item ids exactly |

**Merging, reproduced** on upstream's `OccVortex.xml`: one node allocated on
each side conflicts, because the tree is a single `nodes="..."` attribute. One
item added on each side conflicts too. A gem on one side and a node on the
other merges. The first two are the common cases, so we would need our own
merge in any case, and that merge doesn't need branches.

**Sharing is the main cost.** A build code is one XML with all sets. A build
file that holds one loadout per branch opens in upstream as a build with one
loadout, so the file on disk stops being the complete build.

### Alternatives

- **A. A branch per loadout.** As above. *Large*: store, session, agent API,
  UI, import and export.
- **B. A branch per draft of the whole build.** Each branch holds the
  complete XML, so sharing works. It suits "let me try something", but a
  copy already does that: agents have `copy` and Keep. *Medium.*
- **C. Loadouts stay sets, with git-like actions on them:**
  1. **Switch**: upstream's loadout picker in the web app. *Small.*
  2. **Branch off**: "Duplicate loadout" copies its sets under a new name.
     Upstream's New Loadout makes empty sets. *Small.*
  3. **Compare**: two loadouts side by side: stats, nodes, gear, gems,
     config. The same view compares two versions. *Medium.*
  4. **Bring over**: copy the tree, gear, gems or config of one loadout to
     another, as one undoable step. A whole part is replaced, so there are no
     conflicts. *Small*, after 3.
  5. **A history per loadout**: commits name the loadout they changed
     (`Loadout: Mapping`), the History tab filters by it, and Restore can
     take back that loadout alone. *Medium.*

**Recommendation: C, in that order.** Consider B only if whole-build drafts
turn out to be missed once Compare exists.

## 2. The version shown

**Today** there are two. The commit id is in the history. Everything else
uses a counter (`Open::version`, `crates/agent/src/lib.rs`): the UI's `v3`,
the change events, and the agents' `expect` and `changes_since`.

**Problems**

- The counter starts at 0 with each host. *Reproduced:* the build was at
  version 3, the host restarted, one change was made, and an agent's
  `expect=1` from before the restart was accepted. `expect` exists to refuse
  exactly that.
- The user's edits never show a commit id. They are committed about 10
  seconds later, and `Host::run` drops the ids that `FsStore::tick` returns.

**Proposal.** With the history on, the version is the commit id, plus the
number of the user's steps not committed yet: `1a2b3c4d5e`, then
`1a2b3c4d5e+2`. The UI shows it in the top bar and the History tab, with one
length everywhere (today 10 characters for agents, 7 in the UI). `expect` and
`changes_since` take it, and `changes_since` can then answer across restarts
from the log. When waiting edits are committed, clients get an event.

- The counter stays inside, because clients order events by it
  (`HostTransport.receive`, `client.ts`).
- With the history off, the version is the counter with a prefix per host
  run, so an old one is refused there too.
- It relies on 4.1: edits found after a crash get a commit, so `+2` can't
  name two states.

**Cost:** *medium*. `expect` changes from a number to text in the agent API.

**Alternative:** commit the waiting edits whenever an agent reads the build,
so a version is always a plain id. Simpler, but it splits the user's edits
into arbitrary commits.

**Recommendation:** the commit id with `+n`.

## 3. The History tab

| Today | Proposal | Cost |
| --- | --- | --- |
| Coalesced edits read "30 edits", with no stats; the list of steps is in the commit but isn't shown (`Recorder::flush`, `BuildRepo::log`) | a subject by area ("Tree: 12 changes, gems: 2"), the total stat change, and the steps on expanding | small |
| Restore is the only action | **Compare with now** (the view of 1.C.3) | with 1.C |
| No way to mark a version | **Name a version** ("before the respec"), kept as a git tag; agents see the name as untrusted text | small |
| Ends at the last 100 versions, with no sign that there are more | Show more | small |
| "Your latest edits wait to be committed" stays until the next change | goes away with the commit event of section 2 | with 2 |

**Recommendation:** all of them, after the robustness work.

## 4. Robustness

### 4.1 Changes the history didn't see

**Today.** The host reads `build.xml` when it opens a build and never looks
again. Only a build with no history at all is committed "as found".

**Problem, all reproduced:**

| What happened before the next agent step | Result |
| --- | --- |
| The file was edited while the host was stopped | the edit is committed as part of the agent's step, under the agent's name |
| The file was edited while the host ran | **the edit is overwritten and is in no version** |
| The host crashed with the user's edits waiting | the edits survive in the file, but are committed under the agent's name |
| The history was off for a while | the versions in between are missing, and the last one is mixed into the next step |

**Proposal.** Compare the file with what we last saved, when a build is
opened and before every save. If it differs, commit it first as its own
version (`Source: outside`). If the build is open with nothing waiting, also
reload it and tell the clients. Otherwise our change goes on top, and the UI
says that the other version is in the history. A file that doesn't parse is
committed but not loaded.

**Cost:** *small*, plus one file read per save. An edit in the instant between
the check and the save can still be lost.

**Recommendation:** do this first. It is the one case found where, with the
history on, an edit ends up in no version.

### 4.2 Two hosts on one builds directory

**Today.** Only the control socket stops a second host, so one with another
`--socket` starts normally (*reproduced*).

**Problem, reproduced** at the store: the second host overwrites the first
one's change without noticing (the older one stays in the history). With both
writing at once, 17 of 80 steps failed, and 28 commits held the *other* host's
build under their own label.

**Proposal.** The host takes an operating system lock on a file in the builds
directory, released even after a crash. A second host stops with a message.
`pob history commit` and `restore` refuse while a host has the directory.
Two PCs on a synced folder aren't covered; 4.1 keeps their versions apart.

**Cost:** *small*. **Recommendation:** do it.

### 4.3 A damaged or unusual repository

**Today, all reproduced:**

| Case | Result |
| --- | --- |
| `index.lock` left by a killed git | every commit fails until the file is deleted by hand |
| An agent's step fails to commit | the answer says "nothing was changed", but `build.xml` already has the change (`BuildRepo::commit` writes it first) |
| `.git` empty, or the newest commit unreadable (as after a power cut) | the log is empty *without an error*, because `BuildRepo::head` takes any failure for "no commits yet" |
| The user checked out another branch with a git tool | commits go to that branch, while the log and the backup read `main`, so the history seems to stop |
| The user staged another file | it is included in our next commit |
| The directory belongs to another user | git refuses; the log is empty without an error |

The user learns of a failed background commit only from the host's stderr
(`Host::run`).

**Proposal**

1. **Write commits without the index or the checked-out branch**, with git's
   lower-level commands (`hash-object`, `mktree`, `commit-tree`,
   `update-ref` on `main` with the expected old value). That removes the
   `index.lock`, branch and staged-file cases, and a second writer is refused
   instead of mixed in. `build.xml` is replaced only once the commit exists.
   Git's index is refreshed afterwards, so git tools still show a clean state.
2. **Tell "no commits" from "git failed"**, and show a failing history in the
   UI, with git's message.
3. **When the history fails:** the user's edits are still saved to the file;
   agent steps are refused, as they are now.
4. **Repair only on a click:** "Start a new history" sets the old `.git`
   aside under another name and commits the build as found.
5. Ask git to flush its objects to disk (`core.fsync`), against the power cut.

**Cost:** *medium*; about as many git runs per commit as today.
**Recommendation:** all five.

### 4.4 Git missing, and Windows paths

**Today.** Without git the host runs and records nothing; Options shows why.
That works. If git disappears while the host runs, agent steps fail and the
user's edits wait, which 4.3 makes visible.

**Problems**

- `history::dir_name` has no length limit. *Reproduced:* a build named with
  300 characters can't be created. Agents' names are limited to 64.
- `store::reserved` compares exact case, so a build named `Agents` is allowed,
  although Windows and macOS treat it as the `agents` directory.
- Windows' 260-character path limit is near for
  `agents/<harness-time>/<name>/.git/objects/...`, and we don't set
  `core.longpaths`.
- `history.gitConfig` needs git 2.32; an older git ignores it silently.

**Proposal.** A 64-character limit for all names, reserved names in any case,
`core.longpaths=true`, and an error for `gitConfig` with an older git.

**Cost:** *small*. **Recommendation:** do it.

### 4.5 Keep and Clean up

**Today.** Both commit what waits, then rename the directory (`FsStore::keep`,
`FsStore::clean`).

**Problems**

- With a damaged repository, Clean up fails the first time and works the
  second (*reproduced*): the first try forgets the waiting edits that blocked
  it.
- "All" stops at the first failure and doesn't report what it moved already
  (`Host::clean`).
- "All" in the UI also moves the directories of connected agents;
  `pob agents clean` leaves those out.
- On Windows a rename fails while a program has a file in it open. That can
  be git's own background clean-up, which `git commit` starts.
- Nothing brings a directory back from `trash/`, or shows its size.

**Proposal.** Move even if the last commit fails, since the file is saved, and
say so. Go through all directories and report each. Leave connected agents'
out in the UI too. Retry a failed rename for a moment. Run git's clean-up
ourselves when a build closes. Add "Put back" and the size of the trash.

**Cost:** *small*. **Recommendation:** do it, "Put back" last.

### 4.6 The backup push

**Today.** Only `pob history <dir> push <remote>` exists. agent.md describes
`pob host --backup <remote>`, but the host has no such flag (*reproduced*).

**Problems**

- **One remote can't hold two builds.** Each build pushes `main` to `main`, so
  the second one is refused (*reproduced*).
- **It can hang.** A remote that doesn't answer blocked it until we stopped it
  after 15 seconds (*reproduced*). On the host's one engine thread, that would
  stop everything. SSH may also wait for a passphrase on a terminal nobody
  sees; `GIT_TERMINAL_PROMPT=0` covers only git's own questions.
- **It can show a token.** With `https://me:TOKEN@...`, our error message
  repeats the URL, token included (*reproduced*).

**Proposal**

- **One backup repository, one branch per build** (`builds/<name>`). This is a
  good use of branches: one private GitHub repository holds everything. Agent
  directories aren't pushed.
- **We store no credentials.** Git uses the user's own setup: the credential
  helper (part of git for Windows) or an SSH key. A URL with a password in it
  is refused, and URLs are cut from error messages.
- **"Test the backup" in Options** may open the helper's login window.
  Background pushes never ask: they fail, and the UI shows when the last
  backup worked.
- Pushes run on their own thread with a time limit, a few minutes after the
  last commit and when the host stops. Never forced.

**Cost:** *medium*. **Recommendation:** this design, after 4.1 to 4.3. Restoring
from a backup is a `git clone` at first; syncing two PCs is out of scope.

### 4.7 Large histories

**Measured** with `pob history` on a 26 KB build with small edits:

| Commits | `.git` | One commit |
| --- | --- | --- |
| 100 | 2.5 MB | 15 ms |
| 1,000 | 17 MB | 14 ms |
| 2,000 | 34 MB | 14 ms |
| 2,300, after git's own clean-up | 4 MB | 15 ms |

Reading the log took 8 ms for 100 versions and 46 ms for 2,600. Bigger builds
grow in proportion. A commit runs git four times on the engine thread, and
starting a program is slower on Windows, so that is worth measuring there.

**Recommendation:** no limit and no deleting of old versions. Run git's
clean-up when a build closes (4.5), which matters more once 4.3 stops using
`git commit`, as that is what starts it today. Measure on Windows before
moving commits to a thread of their own.

### 4.8 Coalescing and an agent's step

**Today there is no race.** One thread handles everything, and
`Recorder::agent_step` commits the waiting edits first. Three weak spots
remain:

- **No upper limit.** The 10 seconds start again with each edit.
  *Reproduced:* steady editing over 15 quiet periods made no commit, then one
  "30 edits". An hour of clicking can be a single version.
- **Agents don't see waiting edits** in `history`; the UI does. `restore` with
  `HEAD~1` therefore counts from the last commit.
- **A failing commit of the user's edits refuses the agent's step.** That is
  right, but the message doesn't say whose edits failed.

**Proposal.** Also commit after 2 minutes of steady editing, and when the area
changes (from tree to gems, say), which gives section 3 its clear labels. Add
`pending` to the agents' `history`, and name the cause in the message.

**Cost:** *small*. **Recommendation:** do it.

## Suggested order

1. Outside changes and the host lock (4.1, 4.2).
2. The new way to commit, and failures shown in the UI (4.3).
3. Names, Keep and Clean up, coalescing (4.4, 4.5, 4.8).
4. The commit id as the version (2), then the History tab (3).
5. The loadout picker and Duplicate, then Compare and the rest (1.C).
6. The backup (4.6).

history.md and agent.md are corrected along the way. Besides `--backup`,
history.md's "Next" section describes work that is done.

## Decisions

All accepted as recommended on 2026-12-24.

1. **Are loadouts git branches?** Recommended: **no**. They stay sets in the
   one XML and get a picker, Duplicate, Compare, Bring over and a history per
   loadout (1.C).
2. **Do we also want drafts of a whole build as branches?** Recommended:
   **not now**; a copy does it. Look again once Compare exists.
3. **Is the version shown the commit id, with `+n` for edits waiting?**
   Recommended: **yes**, for agents too, though `expect` changes from a number
   to text.
4. **When a build was changed outside PoB while it is open?** Recommended:
   **keep both**: commit the outside version, load it if nothing of yours is
   waiting, else put your change on top and say so.
5. **A second host on the same builds directory?** Recommended: **refuse to
   start**.
6. **When the history can't be written?** Recommended: **save your edits
   anyway and show a warning; refuse agents' steps**; repair only on your
   click.
7. **How is the backup laid out?** Recommended: **one private repository with a
   branch per build**, without the agent directories.
8. **How does the backup log in?** Recommended: **with your own git's login**;
   PoB stores no password or token.
9. **Is steady editing committed every 2 minutes, and when you change area?**
   Recommended: **yes**.
10. **Are old versions ever deleted?** Recommended: **no**.
11. **Is the order above right, robustness before new features?**
    Recommended: **yes**.
