# Design

## Goal

A full rewrite of Path of Building Community (PoE 1) as a web app:

- **Engine** in Rust, compiled to WebAssembly for the browser and natively for
  tools and tests.
- **Frontend** in TypeScript.
- **Same numbers as upstream.** For every build, the engine produces the same
  outputs as upstream at the pinned commit. This is enforced by tests, see
  [Equivalence testing](#equivalence-testing).
- **Fast.** Recalcs after a build change and power calculations (node, anoint,
  item, gem) must feel instant on big endgame builds.
- **Kept up to date** by daily LLM jobs that port upstream commits, see
  [Keeping up with upstream](#keeping-up-with-upstream).

Out of scope for now: PoE 2, a native desktop app.

## Prior art: pob.cool

[pob-web](https://github.com/atty303/pob-web) (MIT, hosted at pob.cool) runs
unmodified upstream Lua in a Lua 5.2 interpreter compiled to WebAssembly, with
a reimplementation of SimpleGraphic and a WebGL renderer, all inside a Web
Worker. It tracks upstream hourly and supports PoE 1, PoE 2 and Last Epoch.

Where it falls short, and where this project has to be better:

- **Speed.** An interpreter instead of LuaJIT, and the same algorithms as
  upstream. Its own measurements put Lua at ~12.5 ms (Chromium) and ~34.5 ms
  (Firefox) per frame just for dragging the tree
  (`docs/rust-lua-vm-experiment-plan.md` in pob-web).
- **UI.** The desktop UI drawn pixel by pixel on a canvas: no text selection,
  accessibility, deep links or native mobile layout.

Lessons to take over: one shared CORS proxy IP gets rate limited; `POESESSID`
must never be used; OAuth character import works from the browser for an app
with its own site and client id, which we have neither of: ours runs on the
host, with a client id the user has ([agent.md](agent.md#built-the-login-and-a-character)).

## Why upstream is slow

Numbers refer to upstream `v2.67.2`.

- **Build changes.** Every change runs synchronously on the UI thread
  (`buildMode:OnFrame` in `src/Modules/Build.lua`): `calcs.buildOutput` for
  `MAIN` and `CALCS`, plus `getNodeCalculator` and `getMiscCalculator`. Each
  runs `initEnv`, `perform` and `calcFullDPS`, and `calcFullDPS` runs another
  `initEnv` plus one full `perform` per Full DPS skill. With N Full DPS skills
  that is ~8 `initEnv` and ~4(N+1) `perform` calls per change.
- **Power calculations.** `CalcsTab:PowerBuilder` runs `initEnv` and `perform`
  from scratch per candidate node, often followed by `calcFullDPS`, one node at
  a time in a coroutine on the UI thread.
- **Data layout.** Modifier lookups go through string-keyed tables (`ModDB`,
  `ModStore`).

## Where the speedup comes from

1. **Incremental calcs.** Build the base environment once, clone it cheaply and
   apply only the diff (a node, an item, a Full DPS skill).
2. **No redundant work.** Compute shared results such as Full DPS once per
   change, not four times.
3. **Data layout.** Interned stat IDs and typed modifier storage.
4. **Parallelism.** Independent calcs (candidate nodes, Full DPS skills) run on
   a pool of Web Workers in the browser and on threads (`rayon`) natively.
5. **Off the UI thread.** The engine always runs in a worker, so the UI never
   freezes.

None of these may change results; the optimised paths are tested against the
straightforward path, see [Equivalence testing](#equivalence-testing).

## Architecture

```text
web/ (TypeScript, Preact)               crates/
+-- UI: tree, items, skills, config,    +-- importer  build time: evaluates upstream's Lua data
|   calcs, notes, import/export         +-- gamedata  build time: Data.lua's processing -> typed data
|                                       +-- engine    data model, mod parser, calcs, power calcs
+-- engine client (RPC)                 +-- session   engine API: build sessions, JSON commands
`-- worker pool --- engine.wasm ------> +-- wasm      C ABI over session for the browser
                                        +-- cli       `pob`: native runner, data bundles, benchmarks
                                        +-- history   a build's versions, one git repository per build
                                        +-- settings  the app's settings.json
                                        +-- lua       Lua values, LuaJIT's table order, patterns
                                        +-- luai      Lua parser and interpreter (importer only)
                                        `-- equivalence  tests against the oracle
oracle/  upstream itself, headless on LuaJIT: committed outputs and a live session
```

- **Engine API** (`crates/session`). Load or save a build (PoB XML and build
  codes, compatible with upstream in both directions), apply edits, get the
  sidebar, calcs tab cells and breakdowns, tooltips, run power calculations.
  A session takes JSON requests (`{"cmd": ...}`) and answers them with the
  typed engine (`crates/session/src/typed`), with the JSON upstream's own
  controls and tabs give: the same requests run on upstream itself by
  `oracle/session.lua` (driving `oracle/api.lua`, which calls the
  functions upstream's controls and tabs call and addresses its controls by
  name) are the tests' reference. Commands the typed engine does not have
  are `not ported: <cmd>` errors. The engine does no I/O. Upstream's UI
  data (`CalcSections.lua`) is evaluated at build time like game data.
- **Data delivery.** `pob bundle` writes the typed engine's data (game
  data, mod parser, the current tree) into one compressed bundle
  (`core.bin`), and every tree version as a separate file
  (`session::bundle`). The site serves them as static assets; files the
  engine finds missing (older trees) are fetched and the request retried.
  They are not compiled into the wasm module. The typed engine's game data is made at build time by `crates/gamedata`
  (the importer's tables with `Data.lua`'s processing, read into the
  engine's typed tables) and stored in `engine::codec`'s binary form:
  varints, interned strings, shared tables written once, compressed by the
  bundle; mods with their tags. The engine decodes it (`engine::game_data::GameData`) without
  running Lua.
- **WASM.** `crates/wasm` is a plain C ABI (`alloc`, `request`,
  `result_ptr`/`result_len`, ...), so no generated bindings are needed.
  The module holds no Lua interpreter, and commands the typed engine does
  not have are `not ported: <cmd>` errors.
- **Workers.** One engine instance per worker, communicating by messages: a
  main worker holds the build being edited, and a pool
  (`web/src/engine/pool.ts`) runs node power on copies, so edits never wait
  for it. The page loads the engine once and sends it, compiled, to every
  worker. Each of the pool's workers lists the search's calculations
  (`nodePowerStart`), they make them in slices of about 80 ms, whoever is
  free taking the next (`nodePowerPart`), and the first one makes the
  answer from all the numbers (`nodePowerFinish`): `nodePower`'s own, to
  the bit. An edit cancels a search between two slices. The workers start
  with the first search: one per core but one, at most four, two on
  devices with up to 4 GB of memory and one with up to 2 GB; each takes up
  to 200 MB, and all but the first stop after a minute unused. Helpers
  that fail leave the work to the first worker. The other searches that
  calculate many candidates (gems by DPS, items by a stat, anoints) run on
  the main worker as part of a control's answer; the web UI does not ask
  for them yet, and they can be split the same way when it does.
  Shared-memory wasm threads would need cross-origin isolation (COOP/COEP)
  and are left as a later option.
- **Frontend** (`web/`, Preact and Vite). Mirrors upstream's tabs and features,
  but uses web-native UI instead of copying the desktop UI pixel by pixel.
- **The host** (decided in [agent.md](agent.md), being built). A second
  way to run the app: `pob host`, a local native process, holds the builds
  on the native engine, serves the web app on `127.0.0.1` and answers its
  engine requests over a WebSocket, behind the same `call(cmd, args)` the
  workers answer in `web/src/engine/client.ts`. It keeps the builds'
  history and serves agents an MCP endpoint. The browser-only way,
  engine in the workers, stays as it is. Built so far: `pob host
  --headless` (`crates/host`), the builds and the agent API on a control
  socket for `pob ctl` (a named pipe on Windows), and as MCP: on stdio
  through `pob mcp`, and over HTTP with tokens; `pob host` without
  `--headless` serves the web app, which then uses the host's WebSocket
  instead of its workers, and every change, the UI's or an agent's,
  reaches every client as a change event.
- **The default agent container** (`container/`, `crates/proxy`,
  [agent.md](agent.md#built-the-default-container)). `pob agent
  claude|codex` runs the harness in Podman or Docker with defensive defaults, its
  only way out a proxy container (`pob-proxy`) that allows the harness's
  hosts and routes to the host's MCP endpoint; nothing of PoB's is
  mounted.
- **Build history** (`crates/history`, [history.md](history.md)). Every
  version of a build in a git repository of its own, written with the
  installed git; optional, without git nothing is recorded. Its git is
  set in the app's settings (`crates/settings`, [settings.md](settings.md)).
- **The agent API** (`crates/agent`, [agent.md](agent.md#built-crates-agent)).
  Build-level verbs on the session's JSON commands, within a grant; no
  I/O, builds come from a `Store` the host implements on the history.

## Mirroring upstream

Every upstream file that holds logic maps to the Rust or TypeScript modules
that port it. The typed engine is free-form: it does not keep upstream's file
and function names, so it can be refactored and laid out for speed. Upstream
diffs are ported by behaviour, located through the manifest and checked by the
equivalence tests.

| Upstream | Port |
| --- | --- |
| `src/Data`, `src/TreeData` | `crates/importer` (no port, read at build time) |
| `src/Modules/Data.lua` | `crates/gamedata` (build time), `crates/engine/src/data.rs` |
| `src/Modules/Calc*.lua`, `ModParser.lua`, `ModTools.lua`, `ItemTools.lua` | `crates/engine` |
| Logic classes: `ModDB`, `ModList`, `ModStore`, `Item`, `PassiveSpec`, `PassiveTree`, ... | `crates/engine` |
| UI classes: `*Tab.lua`, `*Control.lua`, `PassiveTreeView.lua`, ... | `web/` |
| `src/Modules/Build.lua`, `Main.lua` | split between `crates/engine` (state) and `web/` (UI) |

`sync/manifest.toml` lists every upstream file with its port location and the
upstream commit it is in sync with. Files that are deliberately not ported are
listed too, with a reason. CI fails if an upstream file is missing from the
manifest (`sync/check.py`).

**Data from source.** Where upstream mixes data with code, the data is read
from upstream's source rather than copied: the importer evaluates the literal
tables of `ModParser.lua`, and its closures are translated to Rust by
`portgen` (`cargo run -p importer --bin portgen`) or ported by hand. Every
ported closure records the hash of the Lua it came from, and the build
fails when upstream's source no longer matches. `crates/gamedata` turns the
tables (with the setup code around them and upstream's `ModCache.lua`)
into typed ones at build time (`engine::mod_parser::rules`: patterns, forms,
name, flag and tag fragments, special mods, closures by key), stored in the
binary form of the game data. The parser runs on those: closures compute on
a small value type of their own (`mod_parser::val`) and give typed mods, so
no Lua value or evaluator is involved in parsing a line.

**Lua semantics without Lua.** Where upstream's results depend on Lua
itself, the typed engine reproduces LuaJIT with the library pieces of
`crates/lua`: Lua patterns (`lua::pattern`, `engine::pat`), `%.14g` number
formatting (`lua::format`), and LuaJIT's table layout (`lua::ljtab`: array
and hash parts, collision chains, resizes, constructor templates), so the
typed engine visits upstream's number-keyed tables (`lua::ljtab::LjMap`) in
LuaJIT's `pairs` order, checked against LuaJIT by `oracle/tables.lua`.
Strings, tables and functions hash by a random seed or by address in
LuaJIT, so upstream cannot depend on their order.

**The translation (retired).** Until sub-step 8 of
[the deletion](drop-translation.md#step-4-in-sub-steps), `crates/upstream`
was upstream's entire program translated statement by statement to Rust by
`luagen`, on a dynamic runtime with LuaJIT's semantics and a cycle
collector. It gave exact parity with upstream from the start and was the
reference the typed engine was built against, one replacement at a time.
Once the typed engine answered every command the tests exercise and every
test took its reference from the oracle, it was deleted with `luagen`,
`lua::gc` and its hooks (`engine::install`, `mod_store`), leaving Lua only
in the importer (`crates/luai` reading upstream's data at build time), the
library pieces above, and the oracle itself. The typed engine is
refactored and optimised freely; the speedups come from that work.

**Fail loudly.** The importer errors on embedded Lua functions or mod parser
rules it does not know, so upstream changes cannot drift in silently.

## Equivalence testing

### Oracle

Upstream itself, at the pinned commit, run headless with
`src/HeadlessWrapper.lua` on LuaJIT in CI. A dumper script writes upstream's
results as JSON to `tests/oracle/`, and CI checks that upstream reproduces
them exactly. For what a committed dump cannot hold (sessions of edits that
adapt to the answers, variant builds, calculator overrides, upstream's
tables), `oracle/session.lua` answers live, one JSON request per line, and
the tests start it in CI. Expected values always come from the oracle and
are never written by hand. Details, the JSON format and the determinism checks are in
[oracle/README.md](../oracle/README.md).

### Layers

1. **Data.** Every imported table matches the Lua table it came from.
2. **Mod parser.** Every mod line upstream knows (tree nodes, uniques, base and
   crafted mods, cluster and timeless jewels, ...) parses to the same modifier
   list as `modLib.parseMod`. This covers all of it, not a sample.
3. **Upstream specs.** `spec/System/*_spec.lua` is ported to Rust tests.
4. **Whole builds.** For every build in the corpus: all of `player.output`,
   `minion.output` and the Full DPS table, in both `MAIN` and `CALCS` mode, plus
   breakdowns once the calcs tab is ported.
5. **Variants.** Each corpus build is mutated the way users mutate builds:
   - allocate or deallocate each node,
   - toggle each config option,
   - pick each skill as the main skill,
   - add each skill to Full DPS,
   - change gem levels and qualities,
   - swap items.

   Random mutation sequences are fuzzed against the oracle, and failures are
   shrunk to a minimal reproduction.
6. **Power calculations.** Node, anoint, item and gem power match upstream's
   results.
7. **Fast path vs simple path.** Incremental, deduplicated and parallel
   results equal a from-scratch single-threaded calc. Engine-only, so it also
   runs on inputs the oracle cannot handle quickly: `tests/fast_path.rs`.
8. **Round trip.** Builds saved by the engine load in upstream with identical
   outputs, and the other way round. The engine API's `saveXml` is byte for
   byte upstream's (attributes sorted as `xml.ComposeXML` sorts them,
   numbers as `tostring`), after loading and after edit sequences:
   `saves_match` in `crates/session/tests/typed.rs`.

### Corpus

- Listed in `corpus/corpus.toml`.
- The 5 builds in upstream's `spec/TestBuilds`, which are old (3.13), and
  upstream's `spec/System/SampleCharacter.json` on the current tree.
- Generated builds on the current tree (`corpus/generate.lua`), cycling
  through every class, ascendancy and kind of main skill, with random trees,
  items, jewels, flasks, configs, minions and Full DPS. Grow the count, or add
  targeted builds, wherever coverage shows gaps.
- A curated set of current builds covering every class, ascendancy, main skill
  type and major unique interaction, plus generated builds for gaps.
- Build sources and licensing are recorded. The corpus may live outside this
  repository.

### Coverage gates

- The oracle runs with Lua line coverage (`luacov`) on `Calc*.lua` and
  `ModParser.lua`. Lines the corpus never reaches are listed, and the corpus
  grows until the list is empty or every remaining line is justified.
- Every mod parser rule must be hit at least once.

### Running the tests

- The oracle tests need `oracle/setup.sh`'s LuaJIT; the session test uses
  the live oracle as its only reference.
- Tests that run many builds split them into shards, each run by a child
  process of the test binary (`crates/testkit`) with an oracle process of
  its own where it needs one: the session test, `oracle_variants.rs` and
  `calculator.rs`. The children run in parallel, one per core and as many
  as fit in memory (`TEST_JOBS`, `TEST_SLOT_GB`), over every test process
  on the machine.
- `cargo test --release` runs a binary at a time. `cargo nextest run
  --release` runs every test in a process of its own.
- CI builds the tests once (`cargo nextest archive`) and runs them on seven
  runners, split by binary in `.github/workflows/ci.yml`: the session
  test's shards on three (`TEST_SHARD_PARTITION`), the oracle variants,
  calculator and whole builds, items and trees, and the rest; every runner
  with tests against the live oracle sets it up first.
- `.github/workflows/full.yml` runs, nightly and by hand, the variants CI
  samples in full: every trigger variant (`TRIGGERS_FULL=1`, four
  runners), every node and cluster notable's power (`POWER_FULL=1`) and the
  session test's edit sequences with 15 steps a build (`SESSION_STEPS=15`)
  and its sampled phases on every corpus build (`SESSION_ALL=1`, five
  runners together).

### Comparison rules

- Integers, strings and flags compare exactly.
- Numbers compare bitwise. Differences are only allowed for results of
  transcendental functions (`pow`, `log`, ...), which may differ by a few ULP
  between LuaJIT and Rust's libm. Each allowed case is listed in
  `tests/tolerances.toml` with a reason.
- A missing or extra output key is a failure.

## Keeping up with upstream

Upstream moves about 5 calc or mod parser commits a week. Data changes
reach the engine through the importer and `gamedata` with no port; logic
changes are ported into the typed engine by behaviour, located through the
manifest, which records per file which upstream commit its port is in sync
with. The oracle, regenerated at each bump, says what the port must give:
its committed outputs for the corpus, its live session for everything else.

### Sync

A sync runs the `sync` skill (`.claude/skills/sync/SKILL.md`) when asked; no
job is scheduled for now. `sync/sync.py` does its mechanical parts and
prints only what the agent needs, to keep a sync's context small:

1. `triage`: upstream's new commits, each with its files' manifest status
   and port; commits with nothing to port on one line.
2. For each commit that touches ported files, port the change by behaviour
   where the manifest says (`show` gives the diff without the data files).
3. Bump the submodule; `regen` regenerates the generated corpus, the oracle
   outputs, the synthetic mod lines and the generated ports; run the tests.
4. `record` updates the manifest's sync commits. Open a PR with the bump,
   the port and the upstream commit links. If tests still fail after a
   bounded number of attempts, open an issue with the upstream diff and the
   failing tests instead.

The deployed site follows upstream release tags; tracking `dev` daily keeps
each step small.

### Guardrails

- A sync never edits oracle outputs, the corpus, `tests/tolerances.toml` or
  the comparison rules by hand. Oracle outputs and the generated corpus are
  only regenerated with their tools, in the PR that bumps the submodule, and
  CI fails if they differ from what upstream produces.
- Every PR needs green CI before it is squash merged, by the owner or by
  the agent that opened it once it is happy with the change.
- Commit messages and port headers reference the upstream commit.

## Performance targets

Upstream takes 50 to 230 ms per recalc and 10 to 46 s for full node power on
the initial corpus (LuaJIT, headless). Targets, to be set with the engine:

- recalc after a build change on a big Full DPS build,
- full node power,
- anoint power,
- data download and startup time.

`cargo run --release -p equivalence --bin bench` times the typed engine's
calculations on corpus builds (every tenth by
default, `--all`, `--filter <id>`), the median of `--reps` runs, per build
and summed: loading a build, `init_env`, `perform` (`MAIN`), `build_outputs`
(`MAIN` and `CALCS` with Full DPS, against `calcs.buildOutput` twice), the
misc calculator, a recalc (`CalcsTab:BuildOutput`), one calculator override
(a node added or removed, with Full DPS) and node power at a depth of one
point (combined offence and defence, no cluster notables). The baseline and
each optimisation's numbers are in `docs/progress.md`.

## Phases

0. **Harness first.** Oracle runner and JSON dumper in CI, initial corpus,
   coverage reporting. Done.
1. **Data and mod parser.** Importer and mod parser at full parity.
   Done: every table `Data.lua` loads imports byte-identical to upstream's;
   all 41601 mod lines (every line upstream ships plus synthetic lines for
   rules no real line reaches) parse identically, and the engine preloads
   upstream's ModCache as upstream does. Tree data, stat descriptions and
   timeless jewel data are imported with the phases that need them.
2. **Core calcs.** Whole builds match. Done by translating upstream's whole
   program (see [Mirroring upstream](#mirroring-upstream)): every corpus build
   calculates to the oracle's outputs exactly, in `MAIN` and `CALCS` mode
   (`crates/equivalence/tests/calcs.rs`, retired with the translation: the
   typed engine's `build_output.rs` compares the same builds). Variants
   follow with the engine API.
3. **Engine API and WASM.** Done on the translation: build load and save
   (XML and build codes), edits, outputs, sidebar, calcs tab and breakdowns,
   tooltips and node power, natively and in the browser
   (`crates/session/tests`, `web/tests` compares the wasm engine with the
   native one). Open: incremental and parallel calcs and the performance
   targets, which come with the typed engine. The wasm size: 80 MB (15 MB
   gzipped) with the translation, 8.2 MB (2.0 MB gzipped) on the typed
   engine alone, as shipped.
4. **Frontend MVP.** Done: import a build code or XML, stat sidebar, passive
   tree with node power, calcs tab with breakdowns.
5. **Full frontend.** Skills, items (including crafting), config, notes, party,
   compare and the remaining features. Character import, then trade.
   Done: skills (socket groups, gems, main skill, Full DPS), items (slots,
   item sets, items from text, unique, rare and viscera templates, tooltips, and
   crafting with upstream's item editor: bases, affixes, variants, quality,
   influences, catalysts, cluster jewels, enchants, anoints, corruption),
   config, notes, party, tree (with upstream's art for trees from 3.20,
   copied from the submodule at build time), skill and config sets, export
   (code, link, XML) and builds saved in the browser. Compare
   (another build beside this one). The trade search as a link to the official
   site. Character import from the JSON of GGG's documented API
   (`importCharacter`), pasted, from a file or, on the host, after an OAuth
   login (it needs a registered client id). On the host, currency prices.
6. **Sync.** With the `sync` skill (`.claude/skills/sync/SKILL.md`), on
   request, against the oracle.
7. **Typed engine.** Done for everything the engine API serves: the typed
   engine answers every command the tests exercise, against the oracle, and
   the translation is deleted
   ([the sub-steps](drop-translation.md#step-4-in-sub-steps)). What is not
   ported yet is listed in `docs/progress.md`. The history follows: the
   whole translation was replaced with typed Rust, hot paths first, each
   step at parity with the translation and the oracle, then dropped with
   `luagen` and the Lua runtime; the engine API kept its JSON commands.
   Comparisons with "the translated" stores, tree, spec, item or tab below
   were against the translation; their tests were retired or compare with
   the oracle now. Before the typed engine, native replacements were
   installed into the running translation (`engine::install`): the queries
   of `ModStore`, `ModDB` and `ModList` took about 25% off edits and node
   power, a native `PassiveSpec:BuildPathFromNode` nothing; the lasting
   work is the typed engine.

   The typed engine starts with the mod core (`crates/engine/src/mods`):
   interned names, typed mods, tags and values, ModDB and ModList stores in
   one arena, and their queries, in plain Rust. `crates/equivalence/tests/mods.rs`
   (since retired, see docs/drop-translation.md) converted the stores of
   every corpus build's calculation and ran every
   query for every mod name and type present, with no cfg and with each
   active skill's, against the translated stores (565k queries, all equal).
   What the queries need from the rest of the engine (actors, outputs,
   items and gems) is the `Actors` trait, which the test answers from the
   translation until those parts are typed. `engine::mods::convert` turns
   upstream's mods as Lua values (the importer's data, the mod parser's
   output) into typed ones; every one of the 41601 parsed lines converts
   and encodes back to upstream's mods (`tests/mod_parser.rs`).

   The build model follows, bottom up: first the passive tree
   (`crates/engine/src/tree.rs`), typed nodes with their stat parses and
   mods, positions, links, jewel radii and lookup tables, equal to the
   translated tree for every tree version the corpus uses
   (`tests/tree.rs`). Then the passive spec (`crates/engine/src/spec.rs`):
   class and ascendancy, allocation, mastery selections, dependencies and
   paths, equal to the translated spec of every corpus build
   (`tests/spec.rs`); jewels that change the tree, tattoos and cluster
   jewel subgraphs follow. Then items (`crates/engine/src/item.rs`, with
   `item_data.rs` and `item_tools.rs`): an item's text parsed into its
   base, properties, sockets, variants, affixes and mod lines, rolled and
   scaled as upstream does, and the mods it grants in each slot with local
   mods applied and its weapon, armour, flask, tincture and jewel data,
   equal to the translated item for every corpus build item and every
   unique and rare template (`tests/item.rs`); crafting and text building
   follow with the UI. Then the configuration (`crates/engine/src/config.rs`):
   every option's apply function and the map mods' as plain Rust, the boss
   presets with the placeholders they set, and the custom modifier lines,
   equal to the translated Configuration tab for every corpus build and for
   every option set alone to each of its values (`tests/config.rs`). Then
   the Skills tab (`crates/engine/src/skills.rs`, with typed gem and skill
   data in `skill_data.rs`): skill sets and socket groups loaded from a
   build, each gem found and its level and requirements settled, equal to
   the translated tab for every corpus build (`tests/skills.rs`). Builds are
   read with `engine::xml`, upstream's XML reader. Then `initEnv`
   (`crates/engine/src/calc_setup.rs`) building typed stores, in slices
   each compared with the translated `calcs.initEnv`'s databases on the
   mods of the sources ported so far (`tests/calc_setup.rs`): first the
   base mods of the player and the enemy, the bandit, pantheon and
   configuration mods; then the tree before the items with its keystones;
   the items in their slots (`calc_items.rs`) with the radius jewels; the
   tree with the items, their granted passives and jewel functions
   (`calc_tree.rs`); the socket groups of granted skills and explosions,
   the active skills with their supports (`calc_skills.rs`, with the
   player as the queries' actor in `actor.rs`); and their mod lists
   (`calc_skill_mods.rs`). `calc_env.rs` chains them from a typed build
   (`build.rs`, with the Configuration tab's sets in `config_tab.rs`), so
   the whole setup runs from a build file alone.

   `calcs.perform` follows on the typed setup: one `Calc` holds the stores
   and actors and answers upstream's queries by name (`calc.rs`);
   `calc_perform.rs` runs perform's stages, `calc_defence.rs` and
   `calc_ehp.rs` the defence and its estimations, and `calc_offence*.rs`
   the offence, with a weapon pass's output kept apart from the actor's
   and seen by its cfg as `skillStats`. Skills' Lua functions
   (`preDamageFunc`, ...) are ported by hand per granted effect id
   (`calc_skill_funcs.rs`); the skill data records which ones an effect
   has, so a missing one fails loudly. Each skill's minion is an actor of
   its own whose skills' mod lists stand on its database, set up and
   calculated after the player (`calc_minion.rs`). `tests/perform.rs`
   compares the outputs and databases, the minion's with them, with the
   translation at each stage and after `calcs.perform`. `calcs.rs` ports
   `calcs.buildOutput` with the Full DPS table: one entry point from a
   loaded build to the player's and minion's outputs, which
   `tests/build_output.rs` compares with the oracle's own values, so the
   typed engine stands without the translation there. What is not ported
   yet is listed in `docs/progress.md`.

   Item text and data lines are matched with upstream's own patterns
   (`engine::pat`, Lua patterns on Rust strings), so the parse is
   upstream's. The game data and the passive trees come from
   `crates/gamedata` in their binary form: `tests/game_data.rs` checks
   that what it makes, written and read back, equals what the typed
   tables read from a started upstream's `data`.

   What calculations share (game data, the mod parser, trees, a build's
   shared parts, mods' shared pieces) is `Arc` and `Send + Sync`, checked
   at compile time, so calculations can run on threads natively (node
   power's candidates on a `rayon` pool); the browser has one thread per
   worker and splits node power over several workers.

   Upstream mutates shared data in a few places, and the typed engine does
   not copy that by accident: `modLib.mergeKeystones` sets the source of a
   tree keystone's mods to whatever else grants the keystone, so the tree
   itself changes after a calculation.

## Open questions

- Wasm threads instead of the worker pool.
- Corpus sources and where to store them.
- Hosting, and the site's name.
- PoE 2 later.

## Legal notes

- Upstream code is MIT (Copyright (c) 2016 David Gowor). Ported code keeps that
  notice, see `LICENSE`. pob-web is MIT as well.
- Upstream bundles libraries under other licenses (e.g. LGPL `base64.lua`,
  libcurl). None of them are copied here.
- Game data and art are (c) Grinding Gear Games and are never committed to this
  repository; they are generated from the submodule at build time.
- **Change from the original plan:** the deployed site has to serve game data
  and passive tree art, as PoB and pob.cool do. It stays unofficial and
  non-commercial, shows a GGG disclaimer and complies with takedown requests.
- The site and packages do not use the Path of Building name as their own.
- GGG API access: OAuth only with an application the user registered, never
  another app's client id; identifiable User-Agent with the user's contact, documented
  endpoints only, respect rate limits, never `POESESSID`; off until the user
  turns it on, and only from the host ([agent.md](agent.md#online-gggs-api)).
