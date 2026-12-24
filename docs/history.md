# Build history

Every version of a build, kept in git. This is step 1 of the agent design
([agent.md](agent.md), "Build history"):
an agent edits a build directly, so nothing it does may lose one, and the
history comes before any verb that changes a build. It is built as
`crates/history` and stands alone: XML in, versions out, no session.

A review of it, whose proposals the owner accepted, says what comes next
and why: [history-review.md](history-review.md).

## Decided

- **The installed git.** The history is written by running the git the
  user has installed (git for Windows' `git.exe` under Windows), not by a
  git library. The settings ([settings.md](settings.md)) pick the program,
  a gitconfig of its own, and whether to keep a history at all;
  `POB_GIT` overrides them (a path, or `off`). Under Windows, git for Windows is also found where its
  installer puts it when it isn't on the `PATH`, and git runs without a
  console window.
- **Optional.** Turned off, or without git, there is no history and
  nothing fails:
  `History::open` gives no repository, and a `Recorder` made from that
  records nothing, so callers have one code path.
- **One repository per build.** `<root>/<build>/` is an ordinary git
  repository with `build.xml` (the XML `saveXml` writes) on `main`. A build
  can be opened, copied, backed up or deleted on its own, with any git
  tool. The directory name is the build's name, made safe on every
  platform (`dir_name`) and at most 64 characters long, so git's files
  under it fit Windows' path limit (`core.longpaths` is on for our
  commands too). `agents` and `trash` aren't given to a new build in any
  case (`Agents`). Builds that are there already keep their names.
- **Bytes kept.** Each command runs with `core.autocrlf=false` and the
  repository commits `.gitattributes` with `* -text`, so neither our
  commands nor the user's git tools change a build's line endings. Hooks,
  commit signing and fsmonitor are off for our commands, and variables a
  parent git leaves (`GIT_DIR`, ...) are cleared.
- **Identity.** Commits carry the user's git identity; when git has none,
  the repository gets `Path of Building <pob@localhost>` in its own config.
- **Commits.** The message's subject is the undo step's label, followed by
  trailers: `Source: user`, `Source: agent <connection>`,
  `Source: restore`, `Source: redo` (a step undone before, applied
  again) or `Source: outside` (below), then the step's own (`Full DPS: +3.1%`, `Redone-By: user`). An unchanged
  build makes no commit.
- **When** (`Recorder`): an agent's step is committed before the call
  returns; the user's edits are coalesced, committed once 10 seconds pass
  without another or 2 minutes of steady editing, when an edit is in
  another area of the build, before any agent step, and on close or drop.
  The area (`Tree`, `Skills`, `Items`, `Config`, `Notes`, `Party`, `Calcs`
  or `Build`) is read off the XML before and after (`agent::area`); an
  edit of several areas at once, such as another loadout, is `Build`. The
  subject counts them ("Tree: 12 changes"), the body lists the steps and
  the trailers have what they changed together (`Recorder::with_totals`).
  While commits fail, all areas share one group, so memory stays bounded.
- **Loadouts.** A loadout is a tree and sets inside the one XML, not a
  branch. In a build with several, a version has a `Loadout: <name>`
  trailer for each one it changed (`agent::loadout`): its tree, its sets
  or an item in them; a set several use counts for each. The level, notes
  and choosing another loadout count for none. `BuildRepo::log_with` lists
  the versions with a trailer. One loadout of a version can be restored
  alone, as one new version: its tree and its own sets are put back under
  the names they have now, items that are gone or changed since are added
  as items of their own (what other loadouts wear stays), and a tree or
  set other loadouts use too is left alone and named in the answer. A
  loadout that is gone is added again. Agents read the loadouts of each
  version as untrusted text, as their names are the author's.
- **How a commit is made.** From git's objects (`hash-object`, `mktree`,
  `commit-tree`), then `update-ref` moves `main` if it is still where it
  was read (`BuildRepo::record`). Git's index and the branch the user has
  checked out play no part, so an `index.lock` a killed git left, a file
  the user staged or another branch checked out can't stop or change a
  commit; files the user committed to `main` stay. Another program's
  commit in between isn't lost: ours goes on top. `build.xml` is replaced
  only once the commit exists, and the index is brought up to date after,
  so git tools show a clean state. Git flushes its objects to the disk
  (`core.fsync`), as we do the file. It takes seven runs of git, about
  18 ms on Linux.
- **When the history fails.** "No versions yet" and "can't be read" are
  told apart (`BuildRepo::head`), and git never looks for a repository
  around a damaged one. The user's edits are still saved to the file and
  wait in memory, tried again every 30 seconds; an agent's step is
  refused, and the file doesn't have it either. The UI says so, with
  git's message on the History tab. Nothing is repaired unasked: "Start a
  new history" there (`FsStore::start_new_history`) tries once more, then
  sets the old repository aside as `old-history-<n>.git` beside the build,
  where any git tool opens it, and commits the build as it is.
- **Changes made outside PoB.** The host compares a build's file with what
  it last read or wrote (`FsStore::look`): when the build is opened (with
  the newest version), while it is open (its time and size, twice a
  second and before each request) and, byte for byte, before every save.
  What it finds is committed first, as a version of its own with
  `Source: outside`: another program's edit, the user's edits a crash left
  uncommitted, versions made while the history was off. An open build then
  takes it over as one step, which undo takes back. When edits of the
  user were still waiting, they are committed, then the outside version,
  then the user's again on top; a file that isn't a build is committed
  but not loaded. The UI says so in both cases. A file that ends too
  early is left alone for 2 seconds, as it may still be being written.
  Where the history is off or fails, a version about to be written over
  is copied beside the file as `outside-<n>.xml`. An edit in the instant
  between the look and the save can still be lost. `pob history <dir>
  commit` and `restore` keep the file as found first too.
- **Clean-up.** Making commits from objects starts none, so the host runs
  `git gc --auto` in a build's repository when the build closes, on its
  own process; `gc.auto` in the user's gitconfig still decides. Old
  versions are never deleted.
- **Moving a build** (Keep, Clean up) works with a history that fails too:
  the file has every edit, a version only the host still had is copied
  beside it, and the answer says that its last changes aren't in the
  history. On Windows a rename that fails because a program has a file
  open is tried again for a second.
- **The history only grows.** Nothing resets, rebases or force-pushes.
  `restore` commits the old version on top, so a restore can be undone too.
- **One writer.** `pob host` locks `host.lock` in its builds directory
  (`host::lock`, an operating system lock, gone with its process even
  after a crash), so a second host on it stops with a message, whatever
  its socket. `pob history <dir> commit` and `restore` take the same lock
  and refuse while a host has the directory. Two PCs on one synced folder
  aren't covered by it.
- **Backup.** `push(remote)` pushes `main` to a URL, a path or a remote's
  name, never forced. Off unless the caller asks for it.

## On the command line

```text
pob history <dir> commit <build.xml> [label]
pob history <dir> log [n]
pob history <dir> show <version>
pob history <dir> restore <version>
pob history <dir> push <remote>
```

A version is anything git names a commit by: a hash or its prefix,
`HEAD~2`, a tag.

## Names

A version can have a name ("Before the respec", `BuildRepo::set_name`): an
annotated tag `pob/before-the-respec` with the name as its message, at most
64 characters. Naming makes no version. Another name takes the place of the
first and an empty one takes it away; those tags are the only thing of the
history that is ever replaced. Tags the user makes with git show as names
too and are left alone. Agents can read the names, as untrusted text, and
can't give any.

## On the host

The host ([agent.md](agent.md) steps 3 and 6) holds a `Recorder` per open
build, feeds it the session's saves, calls `tick` from its event loop, and
shows `log` in the History tab.
