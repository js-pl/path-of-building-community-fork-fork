# Phase 7 progress

Where the typed engine stands and what comes next, for picking the work up
again. The design is in `docs/design.md` (phase 7); this file is the state.

## Handoff

The typed engine answers the whole engine API the web app and the tests use,
and upstream itself is the only reference: the translation of upstream's
program is deleted (the sub-steps of
[drop-translation.md](drop-translation.md#step-4-in-sub-steps)). To pick
the work up:

1. `git submodule update --init --depth 50` (the upstream submodule) and
   `oracle/setup.sh` (LuaJIT and its rocks into `.oracle/`, for every test
   against the live oracle).
2. `cargo test --release -p equivalence` runs the typed engine against the
   oracle: the corpus's whole builds (`build_output`, against
   `tests/oracle`), the variant families (`oracle_variants`), calculator
   overrides (`calculator`), items, trees and the game data (`item`,
   `tree`, `game_data`), the mod parser and the data tables.
3. `cargo test --release -p session --test typed` runs the session test
   against upstream's own session (`oracle/session.lua`), as CI does;
   `SESSION_PHASES=calcs,tree` limits it to some of its phases.
4. Upstream to sync with: the `sync` skill (`.claude/skills/sync/SKILL.md`).

## State

- **Typed.** Everything the engine API serves: loading and saving builds
  (XML and codes, byte for byte), the passive tree with jewels that change
  it (timeless, Intuitive Leap and the like, Impossible Escape, Split
  Personality), tattoos and cluster jewel subgraphs, items with crafting
  (the item editor and its popups), skills and gems, the configuration,
  `initEnv`, `perform` with breakdowns, triggers and mirages, Full DPS, the
  sidebar and the Calcs tab, tooltips, node, item, gem and anoint power,
  party, notes, and the item, skill, tree and config sets. The shipped
  wasm module (2 MB gzipped) holds no Lua interpreter.
- **Reference.** The oracle only: `tests/oracle` (whole builds, mod parser,
  data) and the live `oracle/session.lua` (sessions of edits, variant
  builds, calculator overrides, upstream's tables), see
  `oracle/README.md`. Retired tests
  and the argument for each are in
  [drop-translation.md](drop-translation.md#retired-tests).
- **Known upstream quirks** the tests compare around: answers in `pairs`
  order over string keys (LuaJIT seeds its string hash per process), each
  case canonicalised narrowly and listed with its reason in
  [drop-translation.md](drop-translation.md#the-oracle-session-step-2) ("Left to explain"); state
  upstream keeps from builds loaded earlier in a process (a differing
  build is asked of a fresh oracle); and the shared-state quirks in
  [Upstream quirks met so far](#upstream-quirks-met-so-far).
- **Not ported**: see [Not ported yet](#not-ported-yet). Each case is a
  `not ported: ...` error, which the tests count as a skip or, in the
  session test, fail on unless listed in `KNOWN_FALLBACKS` (today only
  cases where upstream itself fails, and one alignment of upstream's
  shared state on a fresh oracle session).

## History

The handoffs while the typed engine was built against the translation, kept
for the reasoning behind the code. Test names here may be retired since.

Last session's branch: `claude/typed-power-calcs` (calculation overrides
and the calculators, then node power). To pick the work up:

1. `git submodule update --init --depth 50` (the upstream submodule).
2. Build the tests once: `cargo test --release -p equivalence --test
   perform --no-run` (the translated crate takes about 15 minutes the
   first time).
3. Check the state: `cargo test --release -p equivalence --test
   build_output` (the typed engine against the oracle, under a minute),
   `--test perform` (both tests in parallel, about 14 minutes), `--test
   calc_setup` (about 4 minutes) and `--test breakdown` (about 3
   minutes).

State at the handoff:

- `engine::calcs::build_outputs` is `CalcsTab:BuildOutput`:
  `calcs.buildOutput(build, "MAIN")` with `calcs.calcFullDPS`, then
  `calcs.buildOutput(build, "CALCS")` without breakdowns: all 61 corpus
  builds equal the oracle's `MAIN` and `CALCS` outputs
  (`tests/build_output.rs`). Energy Blade (gen-0031) reruns the setup with
  `AffectedByEnergyBlade` and swaps in generated weapons, which the items
  tab holds under reserved negative ids (`ItemsTab::generated`). Doom
  Blast's trigger sources are ported (all four `doomBlastSource` modes);
  the corpus reaches only the default, Vixen's.
- `perform.rs` and its variants test skip no build.
- Breakdowns (`engine::breakdown`, `Actor::breakdown`, only with
  `env.buildBreakdown`): all of `CalcBreakdown.lua`, and every breakdown of
  `calcs.perform`, `calcs.defence`, `calcs.buildDefenceEstimations`, the
  triggers, the offence (a weapon's pass under `MainHand.`/`OffHand.`, the
  `damageTypes` tables, `applyDmgTakenConversion`), the skills' functions
  and `calcs.buildOutput`, for the player and the minion: equal to the
  translated `calcs.buildOutput(build, "CALCS")` for every corpus build,
  key for key (`tests/breakdown.rs`), and for the skills whose functions
  write breakdowns as the main skill of a corpus build, in each of their
  parts (61 variants, `skill_function_breakdowns_match_upstream`).
  Mirages calculate in `CALCULATOR` mode, without breakdowns, so the
  player's stay. Mirages of skills with minions are ported: the copy's
  minion is made on the databases of the calculation the skill comes
  from and is its calculation's `env.minion`, and its output goes with
  the copy's as `output.Minion`. `mirages_match_upstream` and
  `mirage_breakdowns_match_upstream` calculate The Saviour's and
  Tawhoa's Felling's mirages of Dominating Blow in each template, from
  the sidebar and the Calcs tab (8 builds each); the copy's gem level
  and quality go to the breakdown of the output it replaced, so no build
  falls back any more. `calcs_inputs_match_upstream` compares the Calcs tab's
  outputs and breakdowns for its other inputs: the buff modes `COMBAT`,
  `BUFFED` and `UNBUFFED` (whose Full DPS sets up on base databases with
  that mode's conditions, `calc_env::init_env_on`), another main socket
  group, a gem's own skill part and second active skill (46 variants).
  PvP scaling is ported, offence and defence.
- Calculation overrides (`engine::calc_override::Override`: nodes added
  and removed, an item replaced or taken off, a flask or tincture
  toggled, conditions) run through the typed `initEnv`
  (`calc_env::init_env_with`), and `engine::calculator::MiscCalculator`
  is `calcs.getMiscCalculator`: its base and override calculations equal
  the translated `calcFunc`'s for every corpus build, over a sample of
  overrides each (`tests/calculator.rs`, 1063 overrides, about 2
  minutes).
- Node power (`engine::power::node_power`, `CalcsTab:PowerBuilder` with
  `data.powerStatList`, `CalculatePowerStat` and the combined offence and
  defence): every spec node's power, the masteries' by effect, cluster
  notables and `powerMax` equal the translated `PowerBuilder`'s
  (`tests/power.rs`, a build in ten with a depth of one point and three
  cluster notables; `POWER_FULL=1` runs every node). Full node power of
  gen-0004 (2618 nodes with power): typed 14 to 22 s with the build's
  own calculations, the translation 42 to 51 s (one thread, a loaded
  machine).
- Item, gem and anoint power (`engine::compare`): the Items tab's item
  database sort (`ItemDBControl:ListBuilder`), the Skills tab's gem
  dropdown DPS sort (`GemSelectControl:DPSBuilder`) and the anoint popup
  sort (`NotableDBControl:ListBuilder`) each run the build's calculator
  over the candidates and sort by a power stat, like node power. A gem
  swap changes the socket group, not a `CalcOverride`, so it runs on a
  build of its own (`MiscCalculator::calculate_on`, the calculator's
  cache reused). The candidates run on a thread pool (`engine::parallel`,
  which node power now shares); results keep the candidates' order, so
  they do not depend on the thread count. `tests/compare.rs` compares
  each candidate's power with the translated `calcFunc`'s over sampled
  corpus builds (6 items, 6 gems and 5 anoints a build), with the Lua
  build out of `TREE` view mode so `useFullDPS` governs; the 4-thread
  run equals the sequential one. Not wired into the typed session yet.
- Jewels that let nodes be allocated without a connection (Intuitive
  Leap, Thread of Hope, Impossible Escape: `intuitiveLeapLikesAffecting`,
  the dependencies and paths around them) and tattoos (`hashOverrides`,
  `Data/TattooPassives` in the typed tree, `allocatedTattooTypes`) are in
  the spec: `tests/spec.rs` loads generated corpus builds with such a
  jewel socketed and unconnected nodes in its radius allocated
  (`jewel_specs_match_upstream`, 28 specs) and with tattoos on a keystone,
  attribute nodes and a mastery (`tattoo_specs_match_upstream`, 10), and
  `tests/perform.rs` calculates the tattooed builds
  (`tattoos_match_upstream`).
- Timeless jewels: types 1 to 6 (Glorious Vanity, Lethal Pride, Brutal
  Restraint, Militant Faith, Elegant Hubris, Heroic Tragedy) and the
  Abyss jewels (types 7 to 11: Tecrod, Ulaman, Kurgal, Amanamu and
  Zorath's eye jewels): the legion passives and `NodeIndexMapping`
  (`engine::timeless::Timeless`, made by `gamedata::Source::timeless`),
  the look-up tables decompressed from the submodule's `.zip` files when
  a build first needs them (a loader the caller gives; a table it lacks
  is a `missing data file` error, and the loader is asked again next
  time), the rest in `engine::codec`'s binary form (`Timeless::encode`,
  shipped in the bundle), and the conquered nodes of
  `BuildAllDependsAndPaths` (replacements, additions, rolled values,
  `ReconnectNodeToClassStart`). The Abyss jewels' tables are read by
  socket, Zorath's by the nodes of the allocated path from its socket to
  the class start (`GetShortestPathToClassStart`) and one node of every
  ascendancy (`DataAbyssJewelLookUpTableHelper.lua`).
  `timeless_specs_match_upstream` and `timeless_match_upstream` socket
  each jewel and conqueror with a seed of its own in generated corpus
  builds: every fifth build's socket with the most allocated nodes in
  its radius (each jewel in all its variants, the legacy ones in every
  third of those builds), and in every build each socket with allocated
  keystones in its radius, with one legacy jewel in turn (113 specs,
  3893 nodes replaced), against the translation with `Inflate` installed
  (headless upstream has none, so the oracle cannot run them). A
  conquered Necromantic Aegis no longer sends the shield's mods to the
  minions (`env.allocNodes[45175].dn` is the spec's node). The Abyss
  variants run last: a conquered node's `setSource` rewrites the mod
  parser's cached mods, which the legion keystones share, so a keystone
  conquered later in the same translation names another node as its
  mods' source; `tests/spec.rs` aligns those sources.
- Every trigger configuration of `configTable` is ported, with the
  helmet's Focus, Snipe, Manaforged Arrows, the uptime of Battlemage's and
  Infernal Cry, Kitava's Thirst (`minimumCostPerUse`) and the active
  part's cooldown of Automation and the like; so are Tawhoa's Chosen,
  overcapped lightning resistance's mana and a minion's curses on itself.
  `triggers_match_upstream` (`equivalence::variants::trigger_variants`)
  calculates every gem a configuration's key names, a support with each
  of a spell, hex, mark and warcry it supports, next to the main skill of
  a melee, bow, wand and spell build, in each of its active skills (379
  variants), and every unique a key names or that triggers skills,
  equipped, with a spell socketed in its slot (372) and as each socket
  group it grants next to a slam and a spell (257). CI runs each gem,
  item, socket group and main skill in one of its templates (287
  variants); `TRIGGERS_FULL=1` runs them in all (1008, half an hour).
  `MODS_LINES=<file>` adds the lines of a file to the mod variants, such
  as the uniques' lines a sync changed.
  `mods_match_upstream` gives builds mod lines as custom modifiers.

What remains for the full migration, in order:

1. `CalcSections.lua` (which breakdown each cell shows) belongs to the
   session API.
2. Variants of the Calcs tab's other minion and stage selections.
3. The fast path of node power: candidates run on a base environment
   built once. Natively the candidates' calculations already run on a
   `rayon` pool (`power::node_power_with`: a recording pass lists them,
   the pool calculates them, the sequential pass combines them, so
   results do not depend on the thread count; `tests/fast_path.rs`
   compares 1 and 4 threads with the sequential path). The browser splits
   the same list over its workers (`web/src/engine/pool.ts`,
   `session::typed::node_power`; `node_power_parts` compares split and
   unsplit). In Chromium on 4 cores, 3 workers instead of 1, gen-0004:
   offence and defence 5.5 s to 3.6 s with the workers' start, Combined
   DPS 14.6 s to 5.9 s, another stat chosen during a search 17.1 s to 6.1 s.
   Item, gem and anoint comparisons are on the calculator
   (`engine::compare`, see Done); the typed session sorts the anoint
   popup and the Skills tab's gem dropdown (`gemList` of a group's gem
   slot, `session::typed::gem_select`) and the Items tab's item databases
   (`controls` of `items.uniqueDB`, `items.rareDB`, `items.visceraDB` and
   their inputs:
   `ItemDBControl`'s filters, list and sort by a stat, a database flask
   or tincture toggled through `Override::toggle_item`, the leagues and
   item types `LoadLeaguesAndTypes` adds when the list is first used, and
   `items.selectDB`, which list shows; `session::typed::item_db_list`)
   with them; the session test's `power`
   phase compares them. The Full DPS skills of one calculation on threads were
   tried (#100, closed) and are not worth it at current pass times: each
   skill calculated ahead from the first setup and taken only where the
   skills before it left the same base databases and cache, identical
   results, but a Full DPS pass takes 5 to 45 ms and the gain was 0.85x
   to 1.7x per build and within noise over the corpus, for speculative
   runs and state matching in the Full DPS path (branch
   `claude/full-dps-threads`).
   Comparing the gem dropdown found two engine gaps, fixed: Iron Grip and
   Iron Will add the skill's own actor's strength damage bonus (a
   minion's for a minion's skill), and the typeless `mod(name, nil, ...)`
   of Corrupting Cry Support's stat map, which no query finds upstream, is
   left out instead of failing every calculation with the support.
   `tests/compare.rs` compares each gem candidate's whole player and
   minion outputs with the translation's.
4. `Data.lua` into the importer, so no Lua runs at load: `crates/gamedata`
   makes the typed data at build time (`engine::game_data::GameData` and
   one `PassiveTree` per tree version, in `engine::codec`'s binary form),
   and the equivalence tests' `TypedData` reads it from there. The mod
   parser too: `gamedata::mod_parser` makes its typed tables and upstream's
   ModCache at build time (`engine::mod_parser::rules`, 2.8 MB, 0.6 MB
   compressed, read in about 30 ms, where evaluating `ModParser.lua` and
   `ModCache.lua` at load took about 1.1 s), and parsing a line runs no Lua
   (closures compute on `mod_parser::val`, results are typed mods). Left:
   the `from_lua` constructors only run at build time now and can move
   into `gamedata`. `pob bundle` ships the binary form (see "Shipping the
   typed engine to the browser"); the wasm module built without the
   translation reads it and runs no Lua at load.
5. The engine API (`crates/session`): replace `session.lua`'s commands,
   which drive upstream's UI classes (controls, tooltips, item crafting,
   tree, Calcs tab cells), with Rust on the typed engine; then drop the
   translation, `luagen` and the Lua runtime (`docs/design.md`, phase 7).
   Started: `session::Dispatcher` answers each command with the typed
   session (`session::typed`) where it is ported, else with the
   translated one, which replays the typed requests that change the
   build before it answers (`Prefer::Translated` forces the
   translation; `pob serve --typed`, typed only `pob serve`). Typed: `loadXml`, `loadCode`,
   `state` (the sidebar: `BuildDisplayStats.lua`, the stat list,
   warnings, class and skill selection controls; the engine's side in
   `engine::sidebar`) and `outputs` (the sidebar calculation's player
   and minion outputs, new). `crates/session/tests/typed.rs`: equal JSON
   to the translation's for all 61 corpus builds (typed load 12.5 s,
   translated 74 s in total). A typed load that fails and any command only the translation has that
   changes the build hand the build to the translation until the next
   load. `nodePower` is typed (`engine::power::node_power` on a
   `MiscCalculator`), equal to the translation's on gen-0001 and gen-0002
   for combined offence/defence and Full DPS (`SESSION_POWER=<id>` runs
   others); the browser's background worker, which only loads builds and
   runs node power, no longer needs the translation.

   The Calcs tab is typed (`session::typed::calcs`): `calcs` (the
   sections of `CalcSections.lua`, evaluated by the session's build
   script, `CheckFlag`, `formatCalcStr`), `breakdown`
   (`CalcBreakdownControl:SetBreakdownData`) and `controls` for the
   tab's and the sidebar's controls, on the `CALCS` calculation made when
   first asked for; `build_output` keeps that calculation's stores and
   actors (`engine::calcs::CalcsView`) and the offence its other cfgs
   (`bleedCfg`, `dotFireCfg`, ...). Equal to the translation for all 61
   corpus builds, every cell's breakdown (14611; typed 1.3 s in total,
   translated 128 s with its loads). Upstream's tree keeps the source
   `modLib.mergeKeystones` last gave a keystone's mods, also across
   builds: a session that loaded another build with an item granting
   the keystone shows that item as the source of the tree's keystone
   mods; the test takes the typed source for such tree keystone rows (46
   rows over the corpus, counted). The session tests share one typed
   data and one translated session (`typed_session_matches_translated`,
   about 3.5 GB).

   Tree edits are typed (`session::typed::tree`): `clickNode`
   (`PassiveSpec:AllocNode` with its path, `DeallocNode` with its
   dependents, ascendancy and bloodline selection, multiple choice
   options), `selectMastery`, `resetTree`, with the cluster jewel
   subgraphs rebuilt after an edit
   (`PassiveSpec::rebuild_cluster_jewel_graphs`), then both calculations
   again as a frame does; and the views `treeState`, `nodePath`,
   `masteryOptions`, `treeSpecs`, `powerStats`. A typed edit is queued
   for the translation, which replays it when it next answers.
   `tree_edits_match_translated`: random click sequences (6 per build,
   masteries with a random effect, large cluster sockets taken off and
   put back, then a reset) on every corpus build give the translation's
   `treeState`, `state`, `outputs`, `nodePath` and `masteryOptions` after
   each step (417 edits: typed 16 s, translated 89 s with its replays).
   Builds with Intuitive Leap and the like are typed too.
   Bloodline nodes are told by their ascendancy being an alternate one
   (the typed tree has no `isBloodline`). `nodeTooltip` stays on the
   translation.

   The tree's geometry is typed (`session::typed::geometry`): `tree`
   gives the spec's nodes with positions, icons and class art, the
   connectors (`PassiveTree:BuildConnector`'s pairs, arcs on a shared
   orbit) and the classes. The typed tree imports each node's `icon`,
   `orbitRadii`, the bounds and the connector pairs; the cluster jewel
   subgraphs' nodes get their positions on the proxy's group and their
   icons, and `PassiveSpec::sub_graphs` their connectors
   (`linkNodes`). `geometry_matches` (`SESSION_PHASES=geometry`): equal
   to the translation's for every corpus build and for an empty build on
   each of the 41 tree versions; `tree_edits_match` compares it after the
   large cluster sockets are taken off and put back, and
   `trees_match_upstream` the imported icons, connectors, radii and
   bounds. Ported on the way: `BuildAllDependsAndPaths`'
   `ReplaceNode(node, self.tree.nodes[id])` where the data lists its
   nodes as an array (2_6): each node with an id up to the node count
   takes the name, lines, mods and icon of the node at that place
   (`PassiveTree::keyed_as`), in the calculations too.

   Skills edits are typed (`session::typed::skills`): `skills`,
   `gemList`, `setMainSocketGroup`, `setSocketGroup`, `addSocketGroup`,
   `removeSocketGroup`, `setGem` (with `ProcessSocketGroup`'s level reset
   when the gem's natural maximum changes), `removeGem`,
   `selectSkillSet`, and `control` of the skill selection controls of the
   sidebar (`build.mainSocketGroup`, `mainSkill`, `mainSkillPart`, stage
   and mine counts, minion and minion skill) and of the Calcs tab
   (`calcs.*`, with `mode` and `showMinion`). `displayLabel` is kept on
   the socket groups as upstream sets it (every group on each sidebar
   calculation; `displaySkillList` only on the groups it uses). A
   drop-down's `SetSel` selects before its handler runs, so a hidden
   `mainSkillPart` keeps the selection, and one whose handler fails on an
   empty main group (`displaySkillList[mainActiveSkill]` is nil) keeps it
   with upstream's error. Ported on the way:
   `ProcessSocketGroup` clearing the cost of a triggered granted skill's
   level on the shared skill data, and `next(levels)` in
   `validateGemLevel` in the data's order (`GrantedEffect::first_level`).
   `skills_edits_match`: random edit sequences (15 per build, as the
   nightly run; `SESSION_STEPS` sets another count) give the
   translation's `skills`, `state`, `outputs`, `calcs` and controls after
   each step, and an edit upstream refuses gives its error. The Calcs
   tab's skill controls are refreshed before its cells, and a mirage's
   copy as the Calcs tab's main skill (Reflection) brings the calculation
   it was made in (`CopyEnv`, upstream's `newEnv`), which the cells on its
   `skillModList` are queried on.
   After the sequence every group goes into Full DPS, one at a time.
   `calcFullDPS` sets up on `specEnv`'s cached databases, which become
   the parents of its environment's own (`Store::base`): `More` rounds
   each store's product apart (Frost Bomb's Full DPS in
   3.13-dual-wield-cospris-coc: `round(1.19 * 1.2) * 1.24` against the
   main calculation's `round(1.19 * 1.2 * 1.24)`), and a `ReplaceMod` of
   a base mod (`Multiplier:ImpaleStacks`, `MomentumStacks` from the
   config) changes them for the skills after.

   Saving is typed (`session::typed::save`): `saveXml` and `saveCode`
   are `buildMode:SaveDB` with every tab's `Save`, byte for byte the
   translation's for 60 corpus builds, after the tree and skills edit
   sequences, and in both
   round trips (a file saved by either loads in the other to the same
   file, sidebar and outputs). `Item:BuildRaw` is `engine::item_raw`;
   saving re-parses each item from it as `BuildAndParseRaw` does. What
   the typed build does not hold (notes, the Party tab's settings, import, tree
   view and timeless jewel settings, item set links, trade weights)
   comes from the loaded file as the tabs' `Load` keeps it. Ported on
   the way, as upstream leaves them nil: `includeInFullDPS` of a group
   without it, `mainActiveSkill` of a group made in the session until
   the calculation picks it (and its write-back of the clamped index;
   the minions' `skillMinionSkill` and `skillMinionSkillCalcs` likewise
   go back to the gems, the Calcs tab's from the sidebar's calculation,
   which has the same minion skills),
   `enableGlobal2` of the gems the calculations make,
   `secondaryAscendClassId="nil"`. A build that exports its buffs for its
   party (`exportParty`) saves the `ExportedBuffs` of its Calcs tab's
   calculation (`engine::party::BuffExports::texts`, upstream's
   `exportBuffs`). Typed saves take 0.2 to 1.5 s over the corpus (the first save
   re-parses every item), the translation's 2.2 s; the browser's
   background node power, which saves the build first, no longer
   replays the typed edits on the translation (its load alone took
   about 1.2 s per corpus build).

   The Party tab is typed in the engine (`engine::party`, the session's
   `party` view command is not): the `party` phase of
   `typed_session_matches_translated` gives every other corpus build
   socket groups with a link, an aura, a curse or warcry, makes it
   export its buffs and compares sidebar, outputs, Calcs tab and file;
   then each such build takes another's exported buffs as its party
   members' (and every fourth hand-written party stats and every link's
   mods) and is compared again (`PARTY_STEP=1` for all builds). Where
   the typed engine fails on a party build (upstream exports no
   `MaxLifeLeechRatePercent` for Vampiric Link, and a `varList` read
   back from text, also in what `buildOutput` collects for the
   Configuration tab), the translation fails too. Exported mods whose
   keystone source upstream's `mergeKeystones` changed on the tree's
   shared mods are aligned, as `align_keystone_sources` does.

   Items, sets and specs are typed (`session::typed::items`, `sets`):
   `items` (`UpdateSockets`' labels, which slots show, what fits each
   slot in `ItemsTab.items`' `pairs` order), `equipItem`, `deleteItem`
   (with upstream's `allocNodes[index]` quirk on other specs' jewel
   sockets), `selectItemSet`, `selectTreeSpec` (every spec loaded, the
   sockets' jewels moved between them, also to a spec on another tree
   version, which carries its own tree: phase `overlays` switches every
   eighth build to copies of its spec on 3_15 and 3_25 and back),
   `selectConfigSet`, `copySocketGroup`,
   `pasteSocketGroup` and the level box's `control`.
   `PopulateSlots` now empties abyssal sockets past their item's count.
   `items_edits_match`: random sequences of these (6 per build) give the
   translation's items, skills, sidebar, outputs, specs and controls
   after each step and its file at the end (357 edits: typed 7 s,
   translated 71 s with its replays). Saving first makes the Calcs
   tab's calculation, as a frame does, for its write-backs to the gems.

   The Compare tab (`session::typed::compare` and its siblings): the
   builds imported to compare with (`compareImport`), each a session of
   its own without a Party tab, calculated when it is imported or changed
   itself and never by an edit of the open build; their set and skill
   selectors, the summary of the stats, skills, items with their tooltips
   and copies, the options of both builds and their changes, the calcs
   with their tooltips and buffs, the tree's differences from the other
   build's or another spec of its own (`compareTree`, `nodeTooltip` with
   `against`) and the other's tree beside it (`compare: true`), and the
   power report (`comparePower`). The report changes copies of the build,
   where upstream changes the open one and takes it back, which can cost
   it its last socket group or change its damage type: `oracle/api.lua`
   puts those right. The `compare` phase imports two corpus
   builds into each other one, changes either and compares every view.
   On the web it is the Compare tab (`web/src/ui/CompareTab.tsx`), whose
   Tree view is the Tree tab's with the other build's differences drawn on
   it, or both trees side by side; the Tree tab compares with another of
   the build's own trees the same way. The power report is calculated once
   a metric is picked. A build opened in the browser drops the builds
   beside it, as upstream; the host keeps them over undo and redo. Not
   ported: Buy similar (trade), importing a compared character again, the
   other tree's version selector, and the radius rings of its jewels.
   Quirks of upstream's shared tables are aligned in the test: a
   keystone's mods with the source an earlier build gave them, the order
   of mods with the same value, the reminder text a tattoo wipes from the
   tree's own node, and the item name mods lose to the report's copies.

   Loadouts beyond upstream's (`session::typed::loadout_parts`): Duplicate
   (`build.duplicateLoadout`) copies the open loadout under a new name, as
   sets upstream reads as a loadout. The only set of a kind stays shared
   when other loadouts use it, where upstream's Copy takes those off the
   list, and the tree keeps its bloodline. The tests open the results in
   upstream (`loadouts_are_duplicated`).
   `compareLoadout` (`compare_loadout`) puts another loadout beside the
   build in the Compare tab: a copy of the build switched to it, made again
   when the tab is asked after an edit. The test compares its views with
   upstream's of the build saved with that loadout open
   (`loadouts_are_compared`).
   `bringOver` replaces the tree, gear, gems or options of the open loadout
   with a copy of another's. Where other loadouts use the set by its link
   ids (`{1,2}`), they keep it and the open one gets its own;
   `bringOverPlan` says so before. In the browser `undo` right after goes
   back to the build before (`Dispatcher::brought`); on the host it is a
   step as any other (`loadout_parts_are_brought_over`).

   Tooltips, notes and the party view are typed
   (`session::typed::tooltip`, `node_tooltip`, `item_tooltip`, `notes`,
   `party`): `socketGroupTooltip` (`SkillsTab:AddSocketGroupTooltip`;
   the setup now keeps each gem's `displayEffect`, whether supports are
   superseded and whom they support, and `displayGemList`),
   `nodeTooltip` (`PassiveTreeView:AddNodeTooltip` with its stat
   comparisons on the misc calculator; the tree keeps the nodes'
   `reminderText` and `flavourText`), `itemTooltip` and `previewItem`
   (`ItemsTab:AddItemTooltip` and `AddItemStatDifferences`: every slot
   the item fits, or the named slot, flasks' and tinctures' effective
   stats; the item data keeps `data.flavourText` and the bases' flavour
   text), `buildMode:CompareStatList` with `lowerIsBetter` and
   `compPercent` read from `BuildDisplayStats.lua` at build time,
   `notes`, `setNotes` (saving turns escaped colour codes back, as
   `NotesTab:Save` does) and `party`.
   `tooltips_match` (every corpus build: every socket group's and
   item's tooltip, three items in their own slot, the first item as a
   preview, 10 nodes on and around the tree and the allocated sockets,
   notes and party, then notes set and a node clicked) gives the
   translation's: 1133 item tooltips (typed 19 s, translated 54 s), 695
   node tooltips (10 s, 44 s), 379 socket group tooltips, 59 previews,
   182 notes and 61 party views; 40 requests fell back (listed by the
   test). Upstream's `ProcessSocketGroup` clears a triggered granted
   skill's level cost on the shared skill data for the rest of the
   process (gen-0010's Farrul's Chase triggers Intimidating Cry at level
   20), so a build loaded later in the same session sees that level
   without a cost: taking off Ashes of the Stars in gen-0018 drops its
   level 21 Intimidating Cry to 20, which costs 20 mana in a fresh
   translation and in the typed engine but 0 after gen-0010 was loaded.
   The test asks a request that differs again of a fresh translation
   with the same edits before it, and counts it as aligned when that one
   agrees (2 requests, both gen-0018's amulet, when gen-0010 runs
   earlier in the same shard of phase `tooltips`; with the default 3
   shards they run apart and none needs aligning). `tests/calculator.rs`
   now also takes off the amulet, and recalculates a build that differs
   on a fresh translation the same way (gen-0018 again). Comparing a jewel that changes the
   tree (timeless, Intuitive Leap, Impossible Escape) is
   `buildSpecForJewelComparison`: a copy of the spec with the jewel in
   the socket and its paths built again, which the calculator's
   calculation takes as `override.spec`
   (`MiscCalculator::calculate_on_spec`). Toggling a previewed flask
   or tincture that is not in the build (`toggleFlask = item`) adds it:
   it joins a copy of the items tab under a free negative id
   (`MiscCalculator::calculate_on`). Upstream keeps `displayEffect`,
   `displayGemList`, `finalModList` and `jewelRadiusData` on its objects
   across calculations; the typed tooltips read the sidebar's last
   calculation. A socket's threshold lines sum each radius node's
   `finalModList`: the calculation's for allocated nodes and those near
   a radius jewel (`extraRadiusNodeList`, now kept as well), else the
   node's own `modList`, which `CalcsTab:BuildOutput` sets on every
   node first. Tattooed and conquered nodes show their replacement's
   reminder text, none when it has none (`ReplaceNode` empties the
   node's table), and a tattoo's own only when the tree node has one:
   `BuildAllDependsAndPaths` puts the tree node back before each tattoo,
   which empties the tattoo's table otherwise. The emptied table can be
   the shared tree node's, read through the spec node's metatable, so
   later builds of the process lose that reminder text too: phase
   `overlays` (the tattoo and timeless jewel builds of
   `equivalence::variants`, which the corpus has none of) asks a
   tooltip that differs again of a fresh translation and aligns it when
   that one agrees (11 of 218). An allocated mastery's tooltip with a
   popup open compares reallocating it (`addNodes` of the node), as
   upstream does for the mastery popup's options; `config_edits_match`
   asks for one while a class change popup is open (and checks that
   the mastery's path is itself: masteries link to no node, so none
   depends on one). The party view with imported data shows the labels
   `ParseBuffs` gives (auras, warcries, links and curses with their
   effect, sorted; extra auras and other effects with their mods; the
   enemy modifiers by name, recorded as `Party::load` reads them), or
   the texts in edit boxes with the advanced info shown, in the order of
   their positions on a tab never drawn (width 0). `layoutControls`
   positions the controls by name: on the first layout `ShowAdvanceTools`
   sees the notes unwrapped, then the notes' width wraps them at every
   space (no string has a width headless) for every later control and
   layout; `party_match` asks for the view twice on every party build.
   The tab's controls are typed too (`typed/party_tab.rs`): the import
   code (codes, links, invalid text) to each destination, appended or
   replacing, Import, Clear, Disable Party Effects, Rebuild All, Show
   Advanced Info and the edit boxes, with upstream's split between the
   boxes' texts, the labels and the parsed actor (an edited box is parsed
   only by Rebuild All or an import; Disable Party Effects empties the
   actor alone; party member stats accumulate over imports, as
   `clearInputText` leaves `actor.modDB`). `party_controls_match`
   changes them at random on party builds (about 260 edits) and compares
   the tab, sidebar, outputs, a control's tooltip and the saved file.
   The Tree tab's
   controls that open no popup are typed (`typed/tree_tab.rs`): the
   search (saved as `TreeView`'s `searchStr`; one other than the saved
   leaves the build unsaved, as `Build:OnFrame` counts
   `treeTab.searchFlag`), the heat map, its node power depth (which
   `nodePower` then searches within) and the power report's toggle; the
   spec, compare and heat map stat drop-downs get their lists only when
   the tab draws, so selecting in them headless changes nothing, and the
   compare checkbox's spec only the drawing reads. `tree_controls_match`
   (in the `tree` phase) changes them at random on every fourth build and
   compares the sidebar, outputs, tooltips, node power and the saved
   file. Its popups are typed too: Reset Tree/Tattoos (Remove All
   Tattoos: `RemoveTattooFromNode` of each tattooed node, its override
   dropped, `allMasteryOptions` false, and the tree node's reminder text,
   which a tattoo without one emptied at load, left empty; the tattoo's
   shared reminder text is emptied only where the other trees' loads
   already did; `overlays_match` removes them on every tattoo variant,
   and on a tattooed copy with the first tree's tattoos left), the version drop-down's
   Convert / Copy + Convert (`ConvertToVersion`: a spec restored from the
   active one's undo state on the other version, with its tattoos (the
   state's `hashOverrides`: those on nodes the version has replace them,
   the others are kept and saved; `overlays_match` converts the tattoo
   variants to 3_25), inserted after it, the
   old one removed or kept, `SetActiveSpec` once with its loadout sync and
   version drop-down), Convert to the latest version and Convert all
   (each spec on another version in turn, then the active one again), the
   "Tree Converted" message; `tree_controls_match` presses their buttons
   at random, and compares node power after them. Find Timeless Jewel's
   settings are typed (`typed/timeless_search.rs`): the build's
   `timelessData` (loaded, saved, kept for the next opening), jewel type,
   conqueror, socket (its list by nearest keystone), the socket filter
   with its node distance and the protected notables, devotion and Abyss
   ascendancy choices, the node weight sliders and node drop-down writing
   the desired and fallback lists, the lists' edit boxes, Reset, the trade
   choices the tab remembers, and the tooltips; `find_timeless_jewel_match`
   drives them on three builds. Its Search is typed too
   (`typed/timeless_seeds.rs`), the Abyss jewels' included (the affected
   nodes from their tables, Zorath's along the socket's path to the class
   start in its `pairs` order and the build's ascendancy, rolls from the
   components): the desired and
   fallback rows read as weights (required, minimum, the totals, protected
   notables), each seed scored from the jewel's look-up table on the
   socket's notables, one seed after the other (on `engine::parallel`
   a search took longer for types 1 to 6 on 4 cores, the look-up table
   reads sharing a lock; only the Abyss search gained, 4.8 s to 1.4 s on
   one socket), the results by
   total weight (the radius and the seeds kept in LuaJIT's `pairs` order,
   so ties come out the same), All
   Sockets, and the results list: rows, selection, each row's tooltip (the
   nodes it changes, the jewel's stat differences) and double click, which
   adds the jewel and with Socket Jewel sockets it.
   `timeless_search_match` searches each jewel type on two builds. Upstream
   fails on a required weight before a minimum given as text (it compares
   the text with a number); the typed search fails the same way.
   Generate is typed (`setupFallbackWeights`): each passive of the jewel
   type added to the calculator as a node of its own
   (`calc_override::mod_list_node`), weighed by what it adds to the
   fallback mode's stat, written to the fallback list; a line the parser
   does not know weighs nothing (`AddList(nil)`); a passive with several
   stats (Glorious Vanity's, the Abyss jewels') gets a mod list per stat
   (`buildStatModLists`: that stat at 100, the others at 0, described by
   `StatDescriptions::describe_stats` in `stat_descriptions`, whose
   descriptions of the legion passives' stats the game data keeps) and a
   weight per stat. The tooltips that show a node (a conqueror's
   keystone, from the tree or the legion keystones; an Abyss ascendancy
   notable, the legion node; a protected notable, the tree's) are
   `AddNodeTooltip(..., returnEarly)` of the node's data. The trade URL
   is not ported, and neither is Militant Faith's item while a devotion variant is Any (upstream picks
   one at random). Against the oracle, a row tooltip's node names and the
   results list are compared unordered (the `pairs` order of the tree
   data's string keys orders the radius, and with it the order weights
   add up in, so totals that tie on one side differ in the last bit on
   the other).
   Upstream names the Abyss additions the game only numbers
   (`data.abyssNotableNames`, `PassiveTree`); the typed timeless data does
   too. Two engine fixes came out of a General's Cry
   build converted to a newer tree: the skill types General's Cry adds to
   its main skill reach the skill's cfgs (upstream's `skillCfg.skillTypes`
   is the skill's table), and a socket in a cluster jewel's subgraph has
   no radius (`env.spec.nodes[id]`, not the tree's proxy). The Configuration tab's search
   and Show All Configurations are typed (`ConfigUi` in `typed/config.rs`):
   an option shows when its label matches the search (magic characters
   escaped, `string.matchOrPattern`) and its rules pass, or Show All is on
   and `configVisibility.isShowAllExcluded` keeps it (`ifOption`,
   `ifSkill...`, `legacy`, "recently" and the like in the label); the set
   drop-down is filled only when the tab draws, so selecting in it headless
   changes nothing. `config_edits_match` mixes them into its edits. The
   custom modifier groups' controls are typed too: Add Mod Group and each
   shown group's title, enable box, text and delete button, its
   `controls` and the enable box's tooltip (the stats with the group
   toggled; its two `BuildModList`s set `buildFlag` through the options'
   notified placeholders, so the frame calculates again). The groups'
   controls are `configTab.<index>`, after every control the tab made: two
   per section, one per option and its label, then each
   `UpdateCustomModsControls` appends one per group of the active set (the
   old ones stay, hidden; `ConfigUi::blocks`). Add Mod's Mod Browser is
   typed (`typed/mod_browser.rs`, `Modules/ConfigModBrowser.lua`): the
   supported lines of the tree's nodes (lines the tree combined with the
   next, `StatLine::combined`; bloodline and ascendancy sources) and
   mastery effects, of the crafted, item (by their `tradeHashes`), veiled
   and beastcraft mods at mid range, one per template, sorted; the
   search's fuzzy ranking, the rows' sources, Add and a double click
   appending the line to the group (whose controls move to new indices
   then, as upstream's). `mod_browser_match` drives it on two builds;
   against the oracle a row's sources are compared unordered (`pairs`
   order of string keys). The hidden groups' controls stay on the
   translation. A radius jewel's
   "Attributes in Radius" is the data of its last radius function, as
   each sets `jewelRadiusData[nodeId]` in turn (Transcendent Flesh's
   40 Str in gen-0029).
   The translated runtime's `%d` of `-2^63` printed two
   minus signs; it now prints LuaJIT's.

   The Configuration tab, class changes, undo and new builds are typed
   (`session::typed::config`, `undo`): `config` (each option control's
   visibility from its `ifCond`, `ifSkill`, ... rules on the sidebar's
   calculation, whose `env.conditionsUsed`, `skillsUsed`, ... tables
   `engine::sidebar::ConfigUsed` records; values, placeholders the
   options' functions set, tooltips), `control` of the option controls
   with `BuildModList` and the recalculation, of the class, ascendancy
   and bloodline drop-downs (with `IsClassConnected` and the class change
   popup, whose Continue `popupButton` and `closePopup` are typed; the
   typed session's popups are these, so any other button gets the
   translation's "no popup button" error without falling back),
   `undo` (the active spec's `UndoHandler`, also with tattoos and
   cluster jewel subgraphs: `RestoreUndoState` keeps the subgraphs, and
   `ImportFromNodeList` allocates again every subgraph node
   `BuildClusterJewelGraphs` ever allocated anew, `allocExtendedNodes`,
   which upstream never empties; `tree_edits_match` undoes at random
   too) and `newBuild`. The options'
   metadata comes from `Modules/ConfigOptions.lua` at build time
   (`engine::config_tab::ConfigVar` in the game data), with
   `data.enemyIsBossTooltip` evaluated from `Data.lua`.
   `config_edits_match` (phase `config`): random sequences of option,
   class drop-down, popup, config set and undo edits (6 per build) give
   the translation's `config`, sidebar, outputs and tree after each step
   and its file at the end; then a new build with a class change and its
   undo. With `SESSION_STEPS=12`: 707 edits, typed 13.5 s, translated
   129 s with its replays. A build loaded after a class change popup
   opened keeps it, as upstream's popups belong to `main` (the
   dispatcher carries the typed popups over; a popup the translation
   opened while the build was on it is not carried). Saviour's mirage as
   the main skill falls back. As upstream's `main:OnFrame` gives input
   to the front popup alone, both sessions answer a `control` of another
   host while a popup is open with `control <path> is behind a popup`
   and change nothing (`tab_controls_behind_a_popup_fail`); the web UI's
   popups cover the tabs and always offer Cancel (`closePopup`).

   A typed error starting with `UPSTREAM_ERROR` is one upstream answers
   the same request with (`no node <id>` of `clickNode`,
   `nodePath` and `nodeTooltip`): the dispatcher answers it as the
   request's error and keeps the typed build.

   The session test records each request the typed engine gave to the
   reference while it held the build (`Paired::fallbacks`, with the
   command and why); `typed_session_matches_oracle` prints them
   per phase and fails on any not in its `KNOWN_FALLBACKS`.

   Left to the translation until it was dropped, so `not ported` now (the
   rest of each area is typed):
   - Read-only views: `controls` of other tabs (also `party.*`).
   - Tooltips in the cases above that fall back.
   - Items and crafting: the item editor's enchant, anoint, corrupt,
     add implicit, custom and crucible modifier popups, its modifier
     sorting by power (`craftingSorting`), the Foulborn mutation
     checkboxes.
     Typed (`session::typed::item_editor`, `item_db`, `item_popups`):
     `addItem`, `editItem`, `setDisplayItem` and `saveDisplayItem`
     (`AddItem` with its auto-equip, `CreateDisplayItemFromRaw`,
     `CopyAnointsAndEldritchImplicits`, `AddDisplayItem` with the
     Forbidden jewels' counterparts, `SetDisplayItem` with the affix
     drop-downs' lists, `UpdateAffixControl` without the sort by power,
     and `UpdateClusterJewelControls`/`CraftClusterJewel`, which craft a
     crafted cluster jewel again; `Item:Craft` is `engine::item_craft`),
     `itemDb` (`main.uniqueDB`, `main.rareDB` and `main.visceraDB`:
     `data.uniques`, `data.rares` and `data.viscera` with the uniques of `Generated.lua`, made in
     `gamedata::uniques` from the importer's literals of the file, and
     its tree-dependent ones from the typed tree; Pearl of Tsoatha's
     lines come from a port of `describeStats` for its one stat
     description), `craftItem` (Craft Item, and Edit Item Text for a
     unique or relic) with `control` of their `popup.*` inputs,
     `popupButton` and `closePopup`, and `displayItem`
     (`session::typed::item_display`: the tooltip of `item_tooltip.rs`
     on a copy without an id, as upstream compares by identity, and the
     editor's controls as `layoutControls` lists them, placed by their
     anchors as `Control:GetPos` does; a flask in the editor is toggled
     in a copy of the items tab under a free id), with `control` of the editor's
     controls (`session::typed::item_editor_controls`: variants and
     version, sockets and links, influences, quality, catalysts, cluster
     jewel skill and node count, affixes and their rolls, range lines,
     custom modifier removal, the Foulborn mutation checkboxes
     (`Item:MutateMod` in `engine::item_craft`), and the Save, Edit and
     Cancel buttons;
     upstream's state on the controls, such as the edits' text and the
     sliders' values, is kept in `item_editor::Editor`), the Enchant Item
     popup (`session::typed::item_enchant`, with `data.enchantments` from
     `gamedata::enchantments` and `engine::item_enchant`: skill, all
     skills, source, sort by a power stat's calculation with the
     enchanted item, enchantment; Enchant, Remove, Cancel), Corrupt Item
     (`session::typed::item_corrupt`: Corrupted, Scourge and Glimpse of
     Chaos implicits in upstream's sort order, sorted by power, Scourge
     pairs, and a unique's corrupted roll ranges) and Anoint Item
     (`session::typed::item_anoint`: the notable list of
     `NotableDBControl`, searched with `matchOrPattern`, sorted by name or
     a power stat with the anointed item; the translated session's
     `describePopups` builds and lists it, with its search and sort, and
     `control` selects a row) and Add Implicit to Item
     (`session::typed::item_add_implicit`: Searing Exarch and Eater of
     Worlds implicits grouped and sorted as `AddImplicitPopup` does, a
     unique's vestigial implicits from `data.vestigialModMappings` and
     `main.uniqueDB.byTitle`, or a custom line; sorted by power) and Add
     Modifier to Item (`session::typed::item_add_modifier`: bench,
     essence, veiled, beastcraft, Necropolis, fossil, drop-restricted,
     prefix and suffix mods from `item_data::CraftData`, or a custom
     line; sorted by power) and Add Crucible Modifier
     (`session::typed::item_crucible`: each crucible node's mods of
     `data.crucible`, the item's own selected), and the Modifier sorting
     drop-down (`craftingSorting`, which both sessions now list with the
     editor's controls: the affix lists' series by the power of a stat,
     their middle tier added to the item, re-parsed), and
     `controlTooltip` (`session::typed::item_popup_tooltips`, the
     translated session's `api.controlTooltip`): the hover tooltip of a
     popup's drop-down entry or button (`tooltipFunc`,
     `AddModComparisonTooltip`, the enchanted, anointed or saved item's
     `AddItemTooltip`, a notable's anoint comparison; their calculations
     include the Full DPS, as `calcFunc(override)` without `useFullDPS`
     does, and a power sort's only when it sorts by Full DPS). Upstream caches
     applied enemy modifiers by identity, so a flask's copy in the editor
     applies its `EnemyModifier`s again (`apply_enemy_modifiers` counts
     equal mods). A rebuild of cluster subgraphs that shared an id
     (upstream asserts, and its shared tree data stays broken for the
     builds after) falls back on the edit that makes it. The Items tab's
     item list (`session::typed::item_list`, `ItemListControl` as
     `items.itemList` and its inputs): its rows and selection as drawing
     updates them, a row's click with Ctrl (equip) or twice (edit), the
     loadout filter (with `buildMode:SyncLoadouts`'s loadouts), Sort, Del
     Unused, Del All and Delete with their confirmations, and a row's
     tooltip; the item databases' rows (`items.uniqueDB`,
     `items.rareDB`, `items.visceraDB`): a click with Ctrl (added and equipped) or twice
     (edited), and their tooltips with a database item's source. The
     translated session's `control` clicks any list's row
     (`SelectIndex`, then `OnSelClick` with the keys held) and
     `describeControl` lists any list's rows. Manage Item Sets
     (`session::typed::item_sets`, `items.setManage`): the sets' list with
     a double click to activate a set, Copy, New, Rename (and F2) with the
     name popup, Delete with its confirmation, and a row's tooltip
     (`AddItemSetTooltip`); the shared list beside it is empty, as only
     dragging fills it. Manage Skill Sets and Manage Config Sets
     (`skills.setManage`, `configTab.setManage`) the same, their unnamed
     list as `popup.1` (a config set's copy is deep: `copyTable` without
     `noRecurse`). The translated session lays out a popup's lists with
     their own buttons, and unnamed lists by their index. A fractional
     enemy level (the config edit "3.5") falls back: upstream's
     `monsterAccuracyTable[3.5]` is nil and its calculation fails.
     Manage Passive Trees (`session::typed::spec_sets`, the Items tab's
     `specButton`): the specs' list (unnamed, `popup.1`) with a double
     click to activate a spec, Copy (a new spec restored from the
     selected one's undo state, without its bloodline as upstream's
     `CreateUndoState` reads none), New (the latest tree with the build's
     classes), Rename and F2 with the name popup, Delete with its
     confirmation; the undo states move with the specs. A tattooed
     spec's copy keeps its tattoos (the undo state's `hashOverrides`;
     phase `overlays` copies the tattoo variants' specs). Import Tree
     and Export Tree (`session::typed::tree_import`, the popup's unnamed
     `popup.2` and `popup.3`, Done `popup.4`): a link of the official
     tree's or poeskilltree's format, its version validated as
     `validateTreeVersion` does (`treeVersions`' numbers and links are
     game data now), decoded into a new spec that becomes the active one,
     or the message `DecodeURL` returns for a broken one; poeplanner's
     format (`DecodePoePlannerURL`: little endian, `poePlannerVersions`
     as game data); the active spec's link (`EncodeURL` with its
     version's prefix). A link's masteries take their lines at once, as
     `AllocateMasteryEffects` sets the node's; one whose effect the tree
     lacks deallocates its node, and one on a node the tree lacks (an
     old tree's link) is a third failure of upstream's own: it indexes
     nil and leaves its session broken, so the typed session falls back
     with `(upstream fails)`. PoEURL links and shrinking start a
     download, which the session has none of: their button is disabled
     with its message, as upstream leaves it (`tree_links_import_and_export`,
     the build's own trees in both formats with their masteries, and the
     popup driver). Rows dragged
     within a list reorder it (`control` with `sel` and `moveTo`, which
     the translated session runs as ListControl's drop on a mutable
     list does, `session::typed::list_order`): the item list while
     unfiltered, the item, skill and config sets, the specs (the active
     spec and the loadouts follow), the shared items and sets, and the
     skills tab's socket groups (the main socket group and the Calcs
     tab's skill follow theirs; `skills_edits_match`). The build's
     loadouts (`session::typed::loadouts`): `buildMode:SyncLoadouts`
     after loading and after every switch, rename, addition or deletion
     of a set or spec, its drop-down's selection, and the sets a changed
     selection switches to (a new spec named as the active one's
     loadout activates it), calculated once per request.
     The Items tab's own controls (`session::typed::items_tab_controls`,
     `items_tab_controls_match` and a step of `items_edits_match`): the
     item set and passive tree drop-downs (`setSelect`, `specSelect`;
     their lists are what the tab's draw sets them to, which the
     translated session now sets before it reads or uses them), the set
     drop-down's tooltip (`AddItemSetTooltip`, which fails past the
     list), the weapon set buttons (the main socket group moves to the
     first group in a slot of the set used), Craft item... and Create
     custom... (Edit Item Text, empty without an item), and the Manage...
     buttons' descriptions. Trade for these items and Buy similar query
     the trade site and are not ported. Porting them needs
     network access from the session (upstream's `launch:DownloadPage`,
     asynchronous, with `TradeQueryRateLimiter`'s rate limits and the
     POESESSID the user gives) and the trade API: `api/trade/data/static`
     and `api/trade/data/stats` (the stat ids, which
     `TradeQueryGenerator` maps the item's mods to and caches as
     `QueryMods.lua`), `api/trade/search/<league>` and
     `api/trade/fetch/...` for the results (`TradeQuery`,
     `TradeQueryRequests`), the leagues and realms (`PoEAPI`), and the
     DPS of each result's item in the slot to sort and weigh them
     (`TradeQuery`'s item comparison, a misc calculation per item). Buy
     similar (`displayItemBuySimilar`, `CompareBuySimilar`) builds a
     search URL from the item's mods and opens it (`OpenURL`), which a
     web session would hand to the browser.
     The build's own controls (`session::typed::build_controls`,
     `build_controls_match`): the view mode buttons, the loadouts
     drop-down with New Loadout's name popup (a latest-tree spec and an
     item, skill and config set named after it), the level scaling
     button (auto mode re-estimates the level and rebuilds again when it
     changes), the tooltips of the level box (experience multiplier by
     area level, from `data.monsterExperienceLevelMap`, which gamedata
     now derives), the main socket group and the minion drop-down, and
     the descriptions of Back, Save, Save As and Manage Spectres....
     Their clicks (`build_buttons_match`), where the session has no
     file and stays in the build: Save and Save As give the build's XML
     (`saveXml`) and count the changes as saved (`SaveDBFile` with the
     XML as the file), Back without changes reports the build closed
     (`{"closed": true}`, `CloseBuild`), Back with changes opens Save
     Changes (Cancel, Don't Save, which reports it closed, and Save,
     which saves and reports it closed), and the loadouts' Help >> shows
     the help file's Loadouts section (`help.txt`, which upstream's About
     popup shows). Upstream's session cannot do these (file access,
     leaving the build): `session::Paired` replays none of them on it, and
     Save Changes' buttons as the popup's closing. Before that, Manage
     Spectres...: the Spectre Library (`session::typed::spectre_library`,
     `spectre_library_match`) with the build's spectres and all spectres
     by name, the search by names, skills or both, the rows' tooltips,
     adding (Add, a double click, a drag), reordering, Remove and Delete,
     and Save.
     The Skills tab's socket group list (`session::typed::group_list`,
     `skills_group_list_match`): rows (labels with their gem colours,
     disabled, active and Full DPS marks), the selection, which shows the
     group (`SetDisplayGroup`), the rows' tooltips (empty for a group the
     sidebar's calculation never listed), New, Delete with its
     confirmation (an empty group goes at once), the Delete key and
     Delete All, and the keys over a row (`OnHoverKeyUp`, `control` with
     `hover`, `hoverKey` and the keys held, which the translated session
     runs with the list's hover methods answering that row): Ctrl and the
     right button toggle Full DPS, the right button makes the row the
     main socket group, Ctrl and the left button enable or disable it.
     Upstream holds the shown group and the selection by
     reference; socket groups carry an identity (`GroupUid`, which clones
     keep and equality ignores) for them. Every rebuild clamps the Calcs
     tab's skill to the list, as the Calcs tab's calculation does.
     The shown group's controls (`session::typed::group_detail`,
     `skills_group_detail_match`): label, socketed-in slot (with its
     tooltips; an imbued support moves with the group to a slot without
     one), enabled, Full DPS, an item's group's count and the note on its
     source. Upstream sets their texts and states only when it shows a
     group and when they are edited, so they are kept as such. The
     The item sockets line, Optimise Sockets (the selected slot's item
     gets a socket of its colour per gem of the groups socketed in it,
     linked by group, then its abyssal ones) and the imbued support's
     label, box and clear button (`session::typed::skills_sockets`,
     `skills_sockets_match`); choosing an imbued support by name is not
     ported.
     The shown group's gem slots (`session::typed::gem_slots`,
     `skills_gem_slots_match`): the slots the tab has made so far (it
     makes them as groups need them and keeps them), their texts and
     states as a group is shown and as they are edited, the count's
     tooltip, a gem's level, quality, enabled box, count and Vaal skill
     boxes, and deleting gems. Choosing a gem by name
     (`GemSelectControl`), typing in the slot after the last gem (which
     adds one) is ported apart; the enabled box's tooltip compares the
     stats with the gem toggled. The quality box's tooltip describes the
     gem's quality stats at 20% (`describeStats`,
     `engine::stat_describer`, with the descriptions of the gems' quality
     stats that gamedata takes from `Data/StatDescriptions` in their
     skills' scopes and the scopes' parents) and compares the stats at 20
     quality (`skills_quality_tooltips_match`).
     The Skills tab's set drop-down and gem options
     (`session::typed::skills_controls`, `skills_controls_match`): the
     skill set drop-down, Sort gems by DPS and its stat, the default gem
     level (with its entries' tooltips) and quality, the support gem
     filter and legacy gems, kept as session state that the gem list
     reads and the build saves (a value no entry has keeps the entry
     selected, as upstream's `SelByValue` does). A gem slot's gem list
     (`gemList` with a group) is an edit: upstream's DPS loop puts back
     only the slot's gem data and level, so the selections each pending
     gem's calculation writes on the gems (`skillMinion`, `skillPart`,
     ...) carry on to the next and stay, and the save shows them: the
     typed list runs the pending gems' skill setups one after another on
     the group's gems. It takes them in data order, the order of a fresh
     gem table; `pairs` over the slot's table is random in LuaJIT, and in
     the translation keeps the order of an earlier fill, so after the
     options widen the list the order can differ. A candidate whose
     calculation fails upstream leaves its gem in the slot. One does in
     the corpus, an upstream bug: `hasGlobalEffect` is set when a skill's
     stat with a `GlobalEffect` mod is first looked up in
     `data.skillStatMap`, so a Vaal transfigured gem's base skill (Cleave
     of Rage) is active in the first `initEnv` and gone from the next;
     triggered by General's Cry it is the main skill, and `calcs.mirages`
     does not find it again (`UPSTREAM_GEM_LIST_FAILS` in
     `skills_gem_select_match`). The typed engine sets the flag from the
     shared stat maps at load (`engine::data`), as every calculation
     after a skill's first one upstream sees it, the intended behaviour
     (the gem's disabled effect stays off); only a fresh process's first
     calculation of such a skill differs
     (`vaal_global_effect_matches_after_the_first_calculation`). The list also shows its group and the
     shown one again (`SetDisplayGroup`), and gives the slot's name box a
     sort cache by DPS.
     Choosing a gem by name in a gem slot (`GemSelectControl`'s text,
     `skills_gem_select_match`): the box's list drops (a sort cache by
     support and name unless the one it has still holds), the first gem
     of `BuildList(text)` (the names that are the text, its initials,
     start with it, contain it, each round with the text's tag) is
     chosen, and the slot's gem changes to it, calculated only when the
     text is its name; the slot after the last gem adds one. A text
     with tags (`:tag`, `:-tag`, and the aliases `active`, `int`, `str`,
     `dex`, `aoe`) keeps the names with them (or without). The imbued
     support's box lists the supports that can support the group's
     skills by the skills' own types (`canGrantedEffectSupportActiveSkill`
     with `imbuedSupport`, `engine::calc_skills::effect_supports_imbued`),
     sorted by name, and only a text that is a support's name imbues it
     into the group's slot; another text clears the slot's.
     The shared item list and shared item sets
     (`session::typed::shared_lists`, `items.sharedItemList` and Manage
     Item Sets' `popup.sharedList`): rows (the list shown while the editor
     is empty), selection, a double click to edit, Delete and Rename with
     their popups, row tooltips, and drags (`control` with `dragTo` and
     `at`, which the translated session runs as ListControl's drop does)
     between the item list, the databases and the shared list, and
     between the build's and the shared item sets. Items dropped on an
     item slot (`slots.<name>`, `session::typed::slot_drops`: the slot
     takes the build's item, or a copy of another list's with its
     quality normalised, if it fits) or on the sidebar's minion
     drop-down while it shows an item set (`EquipItemInSet` into that
     set, for the slots the main skill's minion uses;
     `items_dropped_on_slots_and_minion_sets` on gen-0006's Animate
     Guardian's Weapon). They outlive the
     build: a typed session hands them to the next build it loads, and
     after the translation held a build the next typed session reads
     them from it (`sharedLists`, a view of both sessions: each item's
     text and quality, the sets' slots in `pairs` order;
     `shared_lists_survive_a_fallback`).
     A shared set dragged into the build gives its items ids in the
     `pairs` order of its slot names, which the session's tables keep in
     the order they were set (LuaJIT's string hashes are seeded, so
     upstream's own order is not reproducible), and the slots do not
     offer its items until they are populated again (no
     `PopulateSlots`). All in `items_edits_match` (a third of the builds
     share their active set, drag it back and reorder both lists), with
     database items and Forbidden jewels in its pool. The translation's
     tooltip comparison can carry another build's change of upstream's
     shared data (gen-0010's before gen-0018's: a mana cost); the test
     asks a `displayItem` whose lines differ again of a fresh translation
     with the edits since the load. The same gap shows in outputs: upstream clears a
     triggered granted skill's level cost on the shared skill data for
     the rest of the process, the typed engine for the build only
     (`calc_offence::cost_cleared`), so gen-0018 without its amulet
     differs after gen-0010 in one translated session (CI's shards keep
     them apart). The display item
     is held typed, so `displayItem` answers on the translation after
     its replays. A load with an item popup open falls back (the
     popup's buttons act on the tab it came from). A load drops the
     requests queued for the translation, except that the popups and
     the shared lists outlive the build: queued requests that may have
     changed them (a click, a drag, a popup's input, button or close)
     are replayed first. A spec's tattoos are saved (`<Overrides>`, as
     `PassiveSpec:Save` writes them). Ported on the way:
     `initEnv`'s write-back of the clamped `build.mainSocketGroup` (an
     item granting the main socket group replaced).
   - Cluster subgraph id collision (`PassiveSpec:BuildSubgraph`): a
     subgraph's id is built from its socket's expansion index and the
     jewel's size (`0x10000 + index << 6 or << 9 + sizeIndex << 4`), so
     two cluster jewels in sockets with the same index can get the same id
     (seen after random edits that equip or edit cluster jewels). Upstream
     keeps only the second in `subGraphs`; the first stays linked to its
     socket, and the next `BuildClusterJewelGraphs` asserts (`Entrance for
     subGraph not linked to parent socket???`): in the next edit, and in
     the session test also on loading the next build, which leaves the
     translation broken for every build after. The typed spec builds both
     subgraphs fine, so it could not match what upstream gives from then
     on; it marks the collision (`PassiveSpec::sub_graph_collision`) and
     the edit that makes it falls back (`SUB_GRAPH_COLLISION`, a known
     fallback), and the test starts a fresh session after it.
   - Engine gaps that make a build fall back: none over the corpus.
     Combust (gen-0028), the character level's auto mode, tattoos and
     tree edits with Intuitive Leap no longer do; specs in the old URL
     format (`PassiveSpec:DecodeURL`) are typed, and `commands_match`
     loads every tenth build with its specs as tree links.

## Done

The whole of `calcs.initEnv` runs typed from a build file:
`engine::build::Build::load` reads the XML, `engine::calc_env::init_env`
chains the slices in upstream's order. Each slice is compared with the
translated `initEnv` for every corpus build in
`crates/equivalence/tests/calc_setup.rs` (`items_setup_matches_upstream`
covered everything from the items on; 61 builds compared), since retired
for the oracle's whole-build coverage (docs/drop-translation.md, "Retired
tests").

| Upstream | Typed |
|---|---|
| `Build.lua` load | `build.rs` |
| `ConfigTab:Load`, config sets, defaults | `config_tab.rs` (options in `config.rs`) |
| `ItemsTab` slots and sets | `items_tab.rs` |
| `PassiveSpec:Load` | `spec.rs` |
| `PassiveSpec:BuildClusterJewelGraphs`, `BuildSubgraph`, legacy cluster ids | `spec_cluster.rs`: the subgraphs' nodes are the spec's own (`SpecNode::synth`) |
| base mods, bandit, pantheon, config | `calc_setup.rs` (`base_dbs`) |
| tree before items, `mergeKeystones` | `calc_setup.rs` (`build_mod_list_for_node_list`) |
| radius jewel functions | `jewel.rs` |
| items into `itemModDB`, radius jewel list | `calc_items.rs` |
| merge, granted passives, tree with jewels, `ExtraJewelFunc` rerun | `calc_tree.rs` |
| granted skill and explosion socket groups, support lists, `createActiveSkill` | `calc_skills.rs` |
| the player and enemy as query actors (`ItemCondition`, ...) | `actor.rs` |
| `buildActiveSkillModList`, `mergeSkillInstanceMods`, `buildSkillInstanceStats` | `calc_skill_mods.rs` |
| `SkillsTab:UpdateSocketGroups` (`matchesSocket`) | `skills.rs` |

`engine::calcs::build_outputs` gives a build's player and minion outputs
of the sidebar's and the Calcs tab's calculations, with the Full DPS table
and the cost warnings, compared with the oracle's own `MAIN` and `CALCS`
outputs (`tests/oracle/<id>.json`) in
`crates/equivalence/tests/build_output.rs`, bitwise and key for key: all 61
builds equal in both.

`calcs.perform` runs typed after the setup (`engine::calc_perform::perform`,
then `defence`, `defence_estimations` and `player_offence`), compared with
the translated state at `calcs.defence`, `calcs.buildDefenceEstimations`,
`calcs.triggers` and after `calcs.perform` (outputs, the player's and
enemy's databases, every skill's mod list) in
`crates/equivalence/tests/perform.rs`: all 61 builds compared through
the offence; the gaps below would be skipped. `skill_functions_match_upstream`
does the same for every gem with skill functions, in each of its parts, as
the main skill of a corpus build with fitting weapons (238 variants, about
13 minutes).

| Upstream | Typed |
|---|---|
| `calcs.perform` | `calc.rs` (stores and queries), `calc_perform.rs` |
| `calcs.defence` | `calc_defence.rs` |
| `calcs.buildDefenceEstimations` | `calc_ehp.rs` |
| `calcs.offence` | `calc_offence.rs` (setup, skill types, durations, costs), `calc_offence_hit.rs` (speed and hit passes), `calc_offence_ailments.rs`, `calc_offence_dot.rs` (DoT, combined DPS) |
| skills' `preDamageFunc`, ... | `calc_skill_funcs.rs`, by granted effect id: all of them, the minions' tested only through the corpus |
| `calcs.createMinionSkills`, `initMinionModDB`, `addMinionModifiers`, the minion's defence and offence | `calc_minion.rs`; the minion branches of perform, defence and offence in place |
| `PartyTab:Load`, `ParseBuffs`, `exportBuffs`, `modLib.parseFormattedSourceMod`, `formatSourceMod` | `party.rs`: the build's `<Party>` section and `exportParty` (`Build::party`) |
| `env.partyMembers` in `initEnv` and `perform`: the party's enemy mods, its actor (`PARTY`, the player's `partyMembers`), auras, aura debuffs, warcries, links, curses, extra auras and other effects, the `...EqualToPartyMember` stats; `buffExports` | `calc_setup.rs`, `calc_perform.rs` (`party_buffs`), `calc_defence.rs`, `calc_ehp.rs`, `calc_offence*.rs`; `calc_party.rs` (the end of perform's exports) |
| `calcs.buildActiveSkill`, `GlobalCache` | `calc_cache.rs`: a `Recalculator` reruns a copy of the build with another main skill and caches its results by `cacheSkillUUID` |
| `calcs.triggers` | `calc_triggers.rs`: `defaultTriggerHandler`, the rotation simulation and the configurations the corpus needs |
| `calcs.mirages`, `calcs.copyActiveSkill` | `calc_mirage.rs`: the copy is the main skill of a calculation of its own in `CALCULATOR` mode (`Recalc::mirage`), its mod list on snapshots of the database it comes from; a copy of a skill with a minion has a minion of its own, made on those databases (`calc_minion.rs`), whose output the copy's carries as `output.Minion`; General's Cry in `calc_offence.rs` |
| `calcs.buildOutput` (`MAIN`, `CALCS`), `calcs.calcFullDPS` | `calcs.rs`: `build_outputs` from a loaded build, the Full DPS skills each calculated by itself and their rows sorted as the sidebar sorts them; a calculator's `Recalculator` recalculates where upstream's `CALCULATOR` mode does. The Calcs tab's calculation (`CalcMode::Calcs`: its own main skill, buff mode and gem selections, `BuffList`, `CombatList`, `CurseList`, `DisplayDamage`, ...) reuses the sidebar's Full DPS results and `env.multipliersUsed` |
| `calcs.getMiscCalculator`, `CalcOverride` in `initEnv` | `calculator.rs`, `calc_override.rs` (the override and the allocation it gives) |
| `CalcsTab:PowerBuilder`, `data.powerStatList` | `power.rs`; the candidates on a thread pool through `parallel.rs` |
| `ItemDBControl:ListBuilder`, `GemSelectControl:DPSBuilder`, `NotableDBControl:ListBuilder` (the item, gem and anoint sorts) | `compare.rs`: the calculator over the candidates on a thread pool (`parallel.rs`); a gem swap runs on a build of its own (`MiscCalculator::calculate_on`) |
| `CalcBreakdown.lua`, the calculations' `breakdown.*` | `breakdown.rs` (types and helpers); the breakdowns where each calculation writes them, into `Actor::breakdown` |

Every skill with a minion has an actor of its own after the player and the
enemy (`Perform::minions`); its skills follow the player's in
`Perform::lists` from `Perform::n_player` on, their mod lists on the
minion's database. `env.minion` is the main skill's. The test compares the
minion's output (as the player's `output.Minion`), its database and its
skills' mod lists at each stage, and after the minion's own defence and
offence.

The typed engine's game data comes from `crates/gamedata`, through its
binary form (`TypedData::load`, `equivalence::game_data`); no upstream
host is needed for it. `tests/game_data.rs` checks it against
`from_lua` on a started host's `data` (items, skills, setup and config:
6.2 MB, 1.6 MB compressed, read in about 0.15 s natively, where starting
upstream's host takes about 10 s; the 41 trees: 31 MB, 13.6 MB
compressed, about 12 ms each to read, 0.5 s each to make).

## Performance

`cargo run --release -p equivalence --bin bench` (see `docs/design.md`,
"Performance targets"): the sum over the default sample (6 builds) of each
operation's median of 5 runs, in ms, typed against the translation, on a
shared 4-core machine (expect noise of 10 to 30 %):

Each column is typed ms (speedup over the translation in the same run,
which is steadier than the ms on a shared machine), after each change:

| operation | translation | baseline | shared build | cheap copies | names | setup reuse | mimalloc |
|---|---|---|---|---|---|---|---|
| load | - | 594 | 486 | 475 | 526 | 553 | 356 |
| init_env | 50.4 | 25.1 (2.0x) | 13.8 (3.3x) | 11.3 (4.1x) | 8.8 (5.4x) | 8.8 (6.1x) | 2.9 (18.2x) |
| perform | 108 | 55.5 (1.9x) | 27.6 (3.8x) | 24.3 (4.4x) | 25.6 (4.0x) | 29.9 (4.1x) | 9.4 (11.0x) |
| build_outputs | 653 | 705 (0.9x) | 290 (2.0x) | 235 (2.5x) | 249 (2.6x) | 168 (3.8x) | 63.3 (9.2x) |
| misc calculator | 298 | 230 (1.3x) | 84.6 (3.1x) | 60.9 (4.2x) | 62.4 (4.4x) | 47.8 (5.8x) | 19.2 (14.5x) |
| recalc | 1069 | 793 (1.3x) | 371 (2.4x) | 286 (3.0x) | 302 (2.9x) | 221 (4.2x) | 81.8 (11.1x) |
| override | 211 | 99.8 (2.1x) | 47.3 (3.9x) | 34.6 (5.1x) | 33.0 (5.6x) | 30.6 (6.5x) | 13.0 (13.9x) |
| node power (depth 1) | 35836 | 8014 (4.5x) | 4341 (6.8x) | 3265 (8.6x) | 3407 (8.5x) | 2884 (10.9x) | 1413 (19.1x) |

- shared build: a build's copies share its spec and config (`Rc`); every
  calculation copies the build, and copying the spec's nodes and the
  config sets was a third of `build_outputs`.
- cheap copies: a mod's tags (`Tags`, copy on write), a build's items
  and the spec nodes' stats are shared between copies (`Rc`): copying
  mods into each calculation's databases was a fifth of it.
- names: symbol maps and the interner hash with FxHash, a per-thread
  cache of recent names skips the interner's lock and its names'
  scattered bytes, and a list query no mod's name matches gives the empty
  result without copying the list (each node's mods were copied for
  five queries); `Sym::new` went from 14 % to 8 % of node power in the
  profile (the bench gain is within its noise).
- setup reuse: the setup's databases move into the calculation and the
  main skill's cache instead of being copied; calculations that differ
  only in their main skill (the Full DPS skills, the cost warnings' and
  other lookups' recalculations) copy one setup instead of each running
  `init_env` (`calc_env::reuse_setup`), and a build's base databases are
  set up once per set of inputs (`calc_env::BaseDbs`).
  `tests/fast_path.rs` checks both against setting each up afresh.
- mimalloc: the native binaries (`pob`, the tests and the bench) use
  mimalloc as the global allocator; glibc's malloc (`_int_malloc`,
  `malloc_consolidate`) was a third of the calculations' time. The
  browser keeps Rust's own allocator, so fewer allocations still count
  there.

Full node power (`--power-depth 0`, every node, combined offence and
defence) on the same sample: typed 18.4 s, the translation 361 s
(19.6x). Before Cryogenesis' added damage redirection and the
non-unique jewel functions of `ModParser.lua`
(`nonUniqueJewelsTransformDamage`, `nonUniqueJewelsGrantAttribute`)
were ported, a node at some depth failed with `not ported` on most
builds, and the session's `nodePower` answered with the translation
after the failed typed run, so it measured no speedup. The session's
`nodePower` on gen-0001: typed 4.3 s, translated 26.9 s; with Full DPS
14.1 s and 69.6 s. No corpus build falls back.

Where the time goes now (perf, node power of gen-0049): `perform` about
half (the offence a quarter), `init_env` a third (`calc_tree::setup`,
the skills' mod lists), and `Sym::new` a fifth: the queries take their
names as strings (`Calc::sum(.., &["Life"])`, often `format!`ed), so
symbols made once per call site are the next step. What calculations share (game data, the
mod parser, trees, a build's shared parts, mods' tags, sources and
values) is `Arc` and `Send + Sync`, asserted at compile time in
`engine/src/lib.rs` (`MiscCalculator` included; its base databases'
cache is a `Mutex`), so candidates and Full DPS skills can run on
threads. `Arc` costs nothing measurable on one thread: six alternating
`--typed-only` runs each, best (mean) ms, `Rc` against `Arc`: perform
10.6 (11.7) / 9.7 (11.2), build_outputs 70.0 (74.3) / 63.6 (75.9),
recalc 91.8 (95.7) / 82.8 (97.3), node power 1549 (1581) / 1368 (1564).

Node power on threads (`bench --typed-only --threads N`, two runs each,
ms, on the shared 4-core machine with another job loading it by about
2.5): without the pool 1388 / 1611, 1 thread 1638 / 1590, 2 threads
1006 / 841, 4 threads 863 / 682. Full node power (`--power-depth 0`,
load about 3.3): without the pool 17948 / 17538, 1 thread 18276, 2
threads 9895, 4 threads 9716 / 9505 (the other job takes the other
cores). The browser stays on one thread.

The mod parser (`cargo run --release -p equivalence --example
parser_bench`): its typed data is made in about 2 s at build time and
read in 25 to 45 ms (before: 1.1 s of Lua evaluation at load); the
48668 oracle lines parse at about 2000 to 2800 lines/s from a fresh
parser (before: about 2600; the scan over every pattern dominates) and
at 2 to 3 million lines/s from its cache (before: 0.6 to 0.75 million,
copying Lua tables).

## Not ported yet

What the engine and the session answer `not ported: ...` for, by area
(the error texts in `crates/engine` and `crates/session/src/typed`):

- **Calculations:** nothing known. What is left are guards against data
  upstream does not have today: a skill function (`calc_skill_funcs`) or a
  radius jewel function (`jewel`) without a port, which the
  `skill_functions` and `jewel_functions` variants reach all of, and a
  cell's modifier type or a table as a breakdown value.
- **Tree and jewels:** timeless jewels of an unknown type, conqueror or
  devotion variant, a socket not listed or without nodes in radius.
  Upstream's data has none of these.
- **Trade** (network access): the trade URL, Trade for these items and
  Buy similar, with the `controls` and tooltips of their buttons.
- **Downloading a linked build** in the session: a party link's Go starts
  a download that never answers, as upstream's headless one. The web app
  downloads the code itself: on `pob host` through the host, from all of
  upstream's sites; in the browser alone where the site lets it, which is
  only rentry.co (`access-control-allow-origin`), and for the others it
  links to the raw code to paste.
- **Where upstream fails too** (`(upstream fails)`): rebuilding cluster
  subgraphs that shared an id; an enemy level without a monster accuracy.
  Also copying a loadout to a name with a new link id, deleting one beside
  one of an older tree, and editing the trees after selecting one that is
  not there.
  With upstream's own error text: a party buff whose `GlobalEffect` has no
  effect type (`list[nil] = ...`), exporting a modifier whose value is a
  modifier with tags (its number and string keys do not sort), Remove All
  Tattoos with a tattoo on a node the tree lacks.
- **Different by nature:** a function in an exported modifier is written
  with its address, which changes by process in upstream (typed: 0).

What the session answers otherwise than upstream on purpose, beyond the
buttons that leave the build (see the sidebar's above). What upstream
answers with an error the session answers with the same one, as far as the
edit got (`UPSTREAM_ERROR`):

- `controls` leaves out labels and controls that are not there or hidden,
  and gives no tooltip for them; the drop-downs upstream fills when it draws
  are empty in both.
- A gem saved without a level or quality loads; upstream's load fails.
- A gem slot's name can be chosen after its count or quality; upstream
  fails.
- Sorting the anoints by a stat without an item sorts by name; upstream's
  coroutine dies.
- Loading a build closes the item popups; upstream's stay open and act on
  the build it dropped.
- Selecting a tree that is not there keeps the active one; upstream is left
  without one.

### In `initEnv`

- `override.extraJewelFuncs` given by the caller: upstream has no caller
  that gives it
- `limitDisabled` (a jewel over its limit gives the tree nothing from the
  next `BuildAllDependsAndPaths` on) follows the sidebar's calculation.
  Upstream marks the shared item in every calculation, so there it can
  also follow the overrides of the last tooltip or power calculation
- Two timeless jewels that reach the same node (possible until the limit
  marks one): the last in `pairs(spec.jewels)` conquers it, an order that
  upstream's `PopulateSlots` makes follow LuaJIT's seed, so upstream's
  answer changes by process; the engine gives one of its two

## Coverage

`oracle/run.py coverage` over the corpus (luacov, lines missed of
`Calc*.lua`): CalcTriggers 539 (42.8% hit), CalcOffence 1201, CalcPerform
883, CalcDefence 504, CalcSetup 301, Calcs 156, CalcMirages 94,
CalcActiveSkill 52, CalcSections 25, CalcTools 17, CalcBreakdown 15,
CalcFormat 3; `target/oracle-coverage/uncovered.txt` lists them. The
variant tests reach far more of CalcTriggers and CalcMirages than the
corpus but run on the live oracle, not under luacov. Of `configTable`'s
82 keys the trigger variants reach 63; not reached: `call to arms`,
`cospri's malice`, `fissure`, `focus`, `foulborn kitava's thirst`,
`ghostly artillery`, `hex on trap`, `hextouch`, `maloney's mechanism`,
`manaforged arrows`, `mjolner`, `ngamahu's flame`, `nova`, `shockwave`,
`void shockwave`, `supporttriggerfirespellonhit`, `trigger craft`,
`vixen's entrapment`, `FieryImpactHeistMaceImplicit` (their sources: an
item's crafted or enchanted trigger, a helmet enchant, a minion's
trigger, or a source skill the templates lack).

## Next

The sync to upstream's 3.30 (the `sync` skill:
upstream `dev` is ahead with the 3.30 trees and flask mods), and the open
work of phase 5 in `docs/design.md` (the login for character import, trade).

## Character import

`importCharacter` (`crates/session/src/typed/character_import.rs`, the items
in `character_items.rs`) imports a character's JSON, in the form of GGG's
documented API, as upstream's Import tab does: the tree with masteries,
tattoos and cluster jewels, the items, gems, weapon swap and Animated
Guardian, with upstream's options, into the open build or a new one. Nothing
downloads characters yet. `crates/session/tests/character.rs` compares the
saved builds and outputs with upstream's, on characters the oracle makes up
from the corpus (`oracle/character.lua`) and on one written by hand.

Upstream's behaviour that looks unintended is kept: the Animate Guardian gem
is not given the guardian's item set, the socket groups are not put back in
their old order, and a guardian's abyss jewels go into the player's slots.
Ours differs where upstream depends on chance or stops with a Lua error:

- All equipped items are deleted; upstream can leave a quiver or an abyss
  jewel in the list, by the order of `pairs`.
- The guardian's item set is listed once, not twice.
- An item without an id is a new one, not any other item without one.
- The options that use the level are set at once, not when one changes.
- A class, tattoo or socket that does not exist is an error, and the build
  stays as it was. Unknown items and gems are left out and named.

## Shipping the typed engine to the browser

The browser ships the typed engine alone (`web/scripts/build-wasm.mjs`,
`cargo build -p wasm`): no Lua interpreter is linked, and commands the
typed engine does not have are `not ported: <cmd>` errors
(`Dispatcher::typed`); a `newBuild` or a `loadXml`/`loadCode` opens a
build on the typed engine, and the browser frontend works for everything
the typed session answers (sidebar, outputs, Calcs tab and breakdowns,
tree edits and geometry, skills, items and the item editor,
configuration, class drop-downs, undo, save, node power). The module
opens a new build on start (the typed `newBuild`); its file matches
upstream's also after a skill is added (the `new` phase of
`typed_session_matches_oracle`). Until sub-step 7 a `translation` cargo
feature linked upstream's translated program as the fallback of the
other commands.

Data no longer goes through Lua at load. `pob bundle <out>` ships the
typed engine's data in `engine::codec`'s binary form (`session::bundle`):
`core.bin` holds the game data, the mod parser (with upstream's ModCache)
and the current tree, each compressed; every tree version is a separate
file under `files/`, fetched when a build needs an older one. So are
the timeless jewels' data (`typed/timeless.bin`, 47 kB) and each jewel's
look-up table (`typed/timeless/<Name>.bin`, upstream's zlib stream, 0.9 to
30 MB): a build with a timeless jewel asks for them, the worker fetches
them and retries (`session::bundle::decode_timeless`). `tests/bundle.rs`
in `equivalence` loads a build with each of the 11 jewels on the data
read from a bundle, adding the files each asks for, and gets the same
sidebar, outputs and tree as on the data made from source. `pob serve` answers with the typed engine alone too.

The frontend takes `not ported` answers as such
(`isNotPorted` in `web/src/engine/client.ts`, `web/src/ui/NotPorted.tsx`): an edit the engine
does not have shows a notice instead of an error, a view it does not have
(notes, party, the item database) a note in its place, the controls of
commands that answered `not ported` are disabled, and tooltips it does
not have are left out.

### Size and load time

wasm module (release `web` profile, `strip = true`) and the `core.bin` it
loads with:

| build | wasm | wasm gzip | core.bin |
|---|---|---|---|
| with the translation | 87.7 MB | 17.1 MB | 33.7 MB |
| typed engine only | 8.2 MB | 2.0 MB | 2.6 MB |

(The 78 MB baseline in `docs/design.md` was before the typed session and
the Calcs tab data were linked; the translation build is 80 MB without
them.) The typed module's code is 7.5 MB unstripped: 5.8 MB engine, 0.5 MB
core, 0.5 MB alloc, 0.3 MB session, 0.2 MB hashbrown, 0.06 MB of the Lua
runtime (`ljtab` and `pattern`, which the typed engine uses for upstream's
table layout and item patterns); no translated program, no Lua evaluator.

Time to the first sidebar in headless Chromium (the frontend built with
Vite, served by a plain static server that sends `application/wasm` so the
module streams and compiles while it downloads, two engine workers each
loading the module and the bundle), median of 3 runs:

| build | localhost | 50 Mbit/s, 40 ms |
|---|---|---|
| with the translation | ~13.5 s | ~48 s |
| typed engine only | ~0.85 s | ~4.0 s |

Each worker logs `engine ready in <n> ms` with the module-compile and
bundle-read splits (`web/src/engine/worker.ts`). The static server does
not gzip; a real host serving the gzipped sizes above cuts the transfer
further. The translated module takes about 14 s just to compile and
instantiate per worker, so it dominates regardless of the link.

## Upstream quirks met so far

The typed port keeps upstream's results but not its shared mutable state;
the tests align these:

- An item tooltip's comparison without the item calculates on the build's
  own gems, so a skill only usable then (Dominating Blow without the bow)
  gets its first minion written on its gem, and hovering an item changes
  the saved file. The typed tooltips change no build; the session test
  leaves the oracle's extra `skillMinion` out
  (`compare_saves_after_hovers`).
- `hasGlobalEffect` is set when a calculation first looks a skill's stat
  up in `data.skillStatMap` (`skillStatMapMeta`, `processMod`), so it
  depends on what the process calculated before: a fresh process's first
  calculation of a Vaal transfigured gem with its second effect disabled
  still has the second skill, and the gem select's DPS sort skips General's
  Cry, Intimidating Cry, Chain Hook, Cleave of Rage, Rage and Blind
  (`canSupport or hasGlobalEffect`) unless they were calculated before.
  The typed engine has the flags as after every skill's first calculation
  (`engine::data`); `game_data` compares with
  upstream after the lookups, and
  `vaal_global_effect_matches_after_the_first_calculation` shows the fresh
  process's difference.
- `modLib.setSource` in `mergeKeystones` rewrites the tree's shared keystone
  mods, so their source depends on earlier calculations
- `grantedEffect.fromItem = true` marks a support on the shared skill data
  for every later calculation; typed, the mark holds within one
- `CalcPerform` writes `warcryPowerBonus` onto the tag the skill data shares
  with every copy of the mod; the typed perform should keep it local
- a few skill mods pass a tag where the flags go; such mods take flags no
  query matches (upstream fails if one is queried)
- inline `ModParser.lua` functions have no name or upvalues in the
  translation, so tests accept the typed function there
- `skillModList:More("MORE", cfg, "Accuracy")` in `calcs.offence` passes
  the string as the cfg: the typed offence queries with an empty cfg
- the sidebar (`buildMode:AddDisplayStatList`) sorts `output.SkillDPS` in
  place with `table.sort`, so the oracle has the rows in that order:
  `calcs::lua_sort` is Lua 5.1's `auxsort`, for the order of equal rows
- `calcFullDPS` reuses its first setup for each skill (`accelerate`); the
  typed one sets each skill up afresh, with equal results on the corpus
- a weapon pass's cfg sees the pass's output live as `skillStats`: take
  the cfg again (`pcfg`) after setting outputs a later query reads; the
  Calcs tab's cells and breakdowns read `weapon1Cfg`/`weapon2Cfg` after
  the calculation, with `output.MainHand`/`OffHand` as `skillStats`
  (Undeniable's attack speed per 150 Accuracy)
- the Calcs tab's `SkillDPS` keeps `calcFullDPS`'s order: only the
  sidebar's table is sorted
- `pairs` over number-keyed tables (allocated nodes, the spec's nodes,
  mastery selections) visits keys in LuaJIT's hash order, which decides
  the order float sums are taken in: keep such tables in
  `lua::ljtab::LjMap`, filled in upstream's order, including `t[k] = nil`
  on missing keys (`ResetNodes`), which gives the key a slot
- a breakdown that upstream assigns from another (`breakdown.HitChance =
  handBreakdown.HitChance`) shares the table: setting `breakdownSource`
  on the actor's crit chance sets it on the hand's too
- the self hit sources' breakdowns join in `pairs` order over upstream's
  handler table; typed they join in a fixed order, equal while a build has
  one source
- only the sidebar's calculation (`MAIN`) adds and removes the socket
  groups of granted skills; a calculator with an item taken off keeps
  the skills it granted
- a calculator's lookups of other skills' results share `GlobalCache`
  with every calculation before in `CALCULATOR` mode, and Saviour's
  mirages take a cached result without calculating it again: typed,
  each calculator calculation starts from the cache of the calculator's
  base calculation, so calculations stay independent of their order
- `SkillsTab:ProcessGemInstance` empties the cost of the level of a
  triggered skill an item or a node grants on the shared skill data
  (`levels[level].cost = {}`), for every later calculation and build:
  typed, the costs of such a level are empty within the build
  (`Perform::cost_cleared`); `tests/perform.rs` restores the translation's
  costs before each build
- a mirage's copy is cached under the copied skill's uuid, so a later
  calculation without a fresh `GlobalCache` finds the copy's results
  (`TotalDPS`, `Speed`) for that skill: `tests/perform.rs` and
  `tests/breakdown.rs` wipe the cache before their translated
  calculation, as a frame's does
- after a mirage that replaces the main skill (the Saviour, Tawhoa's
  Chosen), `calcs.perform` writes the gem level and quality into the
  output table the copy's replaced, so they show only when no skill was
  found for the mirage
- the build's `EstimatePlayerProgress` sets the level of the auto mode
  after a calculation and rebuilds the configuration's mods without
  calculating again: the shown outputs are the previous level's
- the Manage Loadouts popup: deleting the active loadout when it is the
  first leaves its deleted tree as the build's tree until another is
  chosen, and a reorder keeps the active tree's number, so another tree is
  the active one of the list than the build's (`TypedSession::specs`,
  `other_specs`); a copy or a custom loadout named with another link id
  fails half-way, as does deleting beside a loadout whose tree is of an
  older version, whose title the look-up does not find (`not ported: ...
  (upstream fails)`)
- the item list's loadout filter leaves out the loadouts drop-down's New
  Loadout, which is Manage now: `^7^7Manage` is among its loadouts
- the spectre library filters the list its sort works on in place: the
  order without a search is the last sorts' (ties), and the row a search
  selects is the first before it is sorted. A gem level that is no number
  fails once a spectre was selected
- a gem slot's name typed short of a gem's name changes the slot's gem
  without a calculation; the outputs' `ReqStrItem.sourceGem` is that gem,
  so upstream's last outputs name the new one: typed, the one calculated
  (`skills_gem_select_match`)
- `pairs` over string keys (and over `tree.nodes`, whose string key `root`
  mixes in) follows LuaJIT's string hash, seeded per process: upstream
  itself gives these in another order from run to run. The typed engine
  keeps the data's or the first insertion's order (the translation's);
  the oracle tests compare them order-free where they reach them
  (`unordered` and the skips in `tests/typed.rs`, `tree.rs`,
  `game_data.rs`, see `docs/drop-translation.md`). Where the order
  changes what a user sees:
  - which party curses apply over the curse limit, the party label's
    `otherEffects` lines (`PartyTab`, `CalcPerform`)
  - buffs merged into the mod database (`pairs(buffs)`): breakdown
    source rows, float sum order
  - max hit and damage taken breakdown rows by damage type
  - a unique's `{variant:..}` base-type lines in its text, saved items
    and builds (`BuildRaw`, `pairs(baseLines)`)
  - a unique's flavour text when it has several (`ItemsTab`)
  - a shared item set's slots (`Main.lua`'s settings, `sharedLists`) and
    the item ids of a set dragged back into a build
  - the order of tied mods in the crafting, corruption and Add Modifier
    lists (`pairs` then an unstable `table.sort`)
  - the Find Timeless Jewel search: the abyss path's ascendancies
    (`pairs(ascendancyOffsets)`) and `nodesInRadius` (filled in
    `pairs(tree.nodes)` order) decide the order of a seed's weight sum
    (ties) and of its node names
  - the gem named for a granted effect several gems share
    (`gemForSkill`, last of `pairs(data.gems)`), and the `Skill:` source
    of a mod table a gem shares with its transfigured variants
    (`processMod`, last of `pairs(data.skills)`)
  - first match wins, so the order picks among ties (none in the corpus
    and data the oracle tests run, or those tests would not be stable):
    which affix id a mod line maps to when several share it
    (`Item:ParseRaw`, `pairs(self.affixes)`), the base of a magic item
    two base names match equally long (`pairs(data.itemBases)`), a mod
    line matching two patterns of one length (`ModParser`'s `scan`,
    `pairs(jewelFuncList)`), a notable or cluster node name two grouped
    nodes share (`notableMap`, `clusterNodeMap`), and a duplicate unique
    name or title across item types (`pairs(data.uniques)`)
  - `string:matchOrPattern` with one alternative that matches and one
    malformed (`life|[`) finds the line or fails the search, by run; the
    typed engine answers true whenever a well-formed alternative matches

  Number keys hash the same in every LuaJIT process (`LjMap`, verified
  against LuaJIT by `tests/oracle/tables.jsonl`), so those tables follow
  LuaJIT's order, including the legacy cluster conversion's
  (`legacyClusterNodeMap` and the orbit index maps of
  `BuildLegacyClusterOrbitMappings`, which the 3.13 corpus builds with
  cluster jewels go through).
- `Flag(...) and x` outputs are nil, not false, without the flag
  (`SustainableTrauma`); `output.x = output.x * a * b` must keep Lua's
  association to stay bit-exact

## Working notes

- `build_output` checks the typed engine alone against the oracle in
  about 20 seconds, without starting upstream: run it first
- Equivalence tests take about 5 minutes each (`cargo test --release -p
  equivalence --test <name>`); `CALCS_FILTER=<substring>` limits the builds
  (`fn-` for the skill variants, whose ids are `fn-<skill>-<part>-<template>`)
- A test over hundreds of builds runs them in shards, processes of their
  own with an oracle session each (`testkit::run_shards`)
- Missing ports return errors starting with `not ported`; the tests count
  them as skips and print the reasons, the quickest list of what to do next
- Run `cargo fmt --all` last, then `cargo clippy --all-targets -- -D
  warnings` and `sync/check.py`, as CI does
- Never write into `upstream/PathOfBuilding/src`: it is the reference
- Update `sync/manifest.toml` with every newly ported file
