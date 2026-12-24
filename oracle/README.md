# Oracle

Runs upstream at the pinned submodule commit headless on LuaJIT and records its
results. Everything the port is tested against comes from here, see
[Equivalence testing](../docs/design.md#equivalence-testing).

## Usage

```sh
git submodule update --init
oracle/setup.sh            # LuaJIT + rocks into .oracle/ (needs luarocks, make, cc)
oracle/run.py dump         # write tests/oracle/<id>.json for every corpus build
oracle/run.py check        # what CI runs: dump twice, compare with tests/oracle
oracle/run.py coverage     # line coverage, ~25 min on 4 cores, see below
oracle/run.py generate     # regenerate corpus/generated, see corpus/corpus.toml
oracle/run.py data-json    # upstream's data tables as JSON into target/oracle-data
```

Every command splits the corpus over one LuaJIT process per CPU; `--jobs N`
goes before the command (`oracle/run.py --jobs 3 dump`).

Only run `generate` and `dump` when the submodule, the corpus, the generator
or the dumper changed, and commit the result in the same PR. Never edit `tests/oracle` by hand; CI fails
if the files differ from what upstream produces.

## Files

| File | Purpose |
| --- | --- |
| `setup.sh` | Builds LuaJIT at the commit upstream's `Dockerfile` names, installs `luautf8` and `luacov` |
| `headless.lua` | Starts upstream via `src/HeadlessWrapper.lua` and loads builds |
| `../corpus/generate.lua` | Generates corpus builds with upstream's build API |
| `dump.lua` | Writes calc outputs as JSON |
| `modparser.lua` | Writes mod parser outputs as JSON lines |
| `data.lua` | Writes hashes of upstream's raw data tables |
| `tables.lua` | Writes LuaJIT's `pairs` order for random number-keyed tables (`tables.jsonl`), which `lua::value::Table` reproduces |
| `api.lua` | The engine API's commands (`{"cmd": ...}`), driving upstream's build mode the way its UI does; the typed engine answers the same JSON |
| `json.lua` | The exact JSON encoder both use |
| `session.lua` | The engine API (`api.lua`) on upstream on LuaJIT, JSON lines on stdin and stdout, with requests of its own; see [The live oracle](#the-live-oracle) |
| `character.lua` | A made-up character (GGG's `Character` JSON) from the open build, for the character import's tests |
| `values.lua` | Upstream's tables for the tests of typed structures (`crates/equivalence/tests/{item,tree,game_data}.rs`): items, passive trees, the data table, encoded with their sharing and functions and read back by `equivalence::lua_json` |
| `luacov.lua` | luacov config: `Modules/Calc*.lua` and `Modules/ModParser.lua` |
| `run.py` | Reads `corpus/corpus.toml` and runs the scripts above |

## The live oracle

`session.lua` answers the engine API's JSON requests (`{"cmd": ...}`) on
upstream itself, one per line, as `pob serve` does on the typed engine.
`Session::oracle` (`crates/session/src/reference.rs`) starts it; the tests
that use it run in CI with `oracle/setup.sh`'s LuaJIT. Besides the engine
API it answers requests of its own, by the start of the line:

| Request | Answer | Used by |
| --- | --- | --- |
| `{"cmd":"oracleOutputs","xml":..,"id":..}` | loads a build as `dump.lua` does and answers its `MAIN` and `CALCS` outputs in `dump.lua`'s JSON | `crates/equivalence/tests/oracle_variants.rs` |
| `{"cmd":"oracleCalculator","xml":..,"id":..,"cases":[..]}` | loads a build and answers `calcsTab.miscCalculator`: the base outputs and `calcFunc(override)`'s per case, nodes and items by id | `crates/equivalence/tests/calculator.rs` |
| `{"cmd":"oracleModWeights","xml":..,"id":..,"cases":[..]}` | loads a build and answers `TradeQueryGenerator`'s mod weights per case (a slot, stat weights, the trade popup's options), each group of mods weighed by key, and with `query` the search `FinishQuery` makes of them | `crates/equivalence/tests/mod_weights.rs` |
| `{"cmd":"oracleValue","fn":..,"params":..}` | one of `values.lua`'s values | `crates/equivalence/tests/{item,tree,game_data}.rs` |
| `{"cmd":"oracleCharacter","xml":..,"id":..,"guardian":true}` | loads a build and answers a made-up character of it, in the form of GGG's API (`character.lua`), with an Animated Guardian or cluster jewels (`"withClusters":true`) when asked | `crates/session/tests/character.rs` |
| `{"cmd":"oracleLastError"}` | the last error with its source position (the answers leave it out, as the typed engine's errors have none) | the session test, to tell upstream failures apart |

The session test (`crates/session/tests/typed.rs`) takes it as its only
reference. Upstream gives some answers in
`pairs` order over string keys, which LuaJIT seeds per process; the test
compares those in a canonical form, each case listed with its reason in
`docs/drop-translation.md`. Upstream also keeps state from the builds a
process loaded before, so a build that differs is asked of a fresh process
before it counts as a difference.

## Output format

One file per corpus build, `tests/oracle/<id>.json`:

```text
{
  "MAIN":  { "player": <player.output>, "minion": <minion.output, if any> },
  "CALCS": { "player": <player.output>, "minion": <minion.output, if any> }
}
```

`MAIN` and `CALCS` are `build.calcsTab.mainEnv` and `calcsEnv`, the two
`calcs.buildOutput` runs upstream does after every change. `player.output`
includes the Full DPS results (`SkillDPS`, `FullDPS`, `FullDotDPS`); its
`Minion` field is the same table as `minion.output` and is left out.

Encoding:

- Finite numbers are written with `%.17g`, which round-trips every double, so
  values compare bitwise.
- Non-finite numbers are `{"$num": "inf"}`, `{"$num": "-inf"}` and
  `{"$num": "nan"}`.
- Lua tables with keys `1..n` are arrays, all others objects with sorted keys.
  Number keys become strings. An empty table is `{}`.
- `sourceGem` and `sourceItem` (in `ReqStrItem` and friends) point at game
  objects; they are written as `{"$gem": nameSpec}` and `{"$item": name}`, the
  names upstream shows for them. `sourceSkill`, the active skill whose modifiers
  apply to a gem's requirement, is left out.
- Anything else that is not plain data (functions, cycles, class instances)
  makes the dumper fail, so new kinds of output cannot slip through unnoticed.

## Mod parser outputs

`tests/oracle/modparser.jsonl` (`modparser.lua`) holds `modLib.parseMod`'s
result for every mod line upstream knows, one JSON object per line, sorted by
line:

```text
{"extra": <unparsed rest or false>, "line": <mod line>, "mods": <mod list or false>}
```

`false` stands for nil. Lines come from upstream's ModCache, everything
upstream parses on startup (uniques, rares, the latest tree), every tree
version, every item mod, enchantment and crafting table, and the corpus
builds. Each line is parsed live, with the ModCache emptied first. Jewel functions inside
`JewelFunc` mods are closures and are written as `{"$func": true}`; what they
do is tested through whole builds.

## Data outputs

`tests/oracle/data.jsonl` (`data.lua`) holds, for every table `Data.lua`
loads from `src/Data` (plus the constants it defines itself and the
`ModFlag`, `KeywordFlag` and `SkillType` globals), the FNV-1a hash and length
of its canonical JSON, with functions written as `{"$func": "<file>:<line>"}`:

```text
{"bytes": <length>, "fnv": "<16 hex digits>", "key": "Skills"}
```

Hashes keep the file small; `run.py data-json` writes the full JSON to
`target/oracle-data/` for comparing when a table differs.

## How upstream is run

- **ModCache.** Upstream preloads `Data/ModCache.lua`, the parse results of
  every mod line it ships, written with 14 significant digits. Builds are
  calculated with it, as on desktop, so the engine preloads the same cache.
  (`HeadlessWrapper.lua` says setting `CI` skips the cache, but the flag it
  sets is never read.) The mod parser outputs bypass the cache, see above.
- **Build import.** `.xml` builds go through `loadBuildFromXML`. `.json`
  character files go through the same `ImportTab` calls as upstream's
  `TestImport_spec`; `HeadlessWrapper`'s own `loadBuildFromJSON` does not
  handle the API's nesting under `character`.
- **Build codes** cannot be loaded headless (`Inflate` is a stub), so the corpus
  stores XML.

## Generated builds

`corpus/generate.lua` builds characters through upstream's own API (class and
ascendancy selection, `AllocNode`, socket groups, `ItemsTab:AddItem` with
uniques and rare templates from upstream's item databases, config inputs) and
saves them with upstream's `Save` functions, so every generated build is one
upstream can load. All randomness comes from a seeded xorshift PRNG over
sorted lists, and saving swaps in a sorted `pairs()` because upstream writes
XML attributes, config entries and item text in hash order. CI regenerates
the corpus and fails if it differs from `corpus/generated`.

## Determinism

LuaJIT seeds its string hash from the OS on every start, so `pairs()` visits
keys in a different order in each process. Upstream sums modifiers in
`pairs()` order in places, which could make results differ in the last bits.
Measured at upstream `v2.67.2` on the initial corpus:

- outputs are byte-identical across separate processes (5 runs),
- byte-identical whether a build is loaded alone or after other builds, in any
  order (`check` splits the corpus over a different number of processes in
  each of its two runs),
- byte-identical under the coverage hook, where LuaJIT mostly interprets
  instead of running JIT-compiled traces.

`run.py check` repeats these checks on every CI run. If a build ever turns
out to be order dependent, that is a finding for the comparison rules, not
something to paper over in `tests/tolerances.toml`.

## Coverage

`run.py coverage` reruns the dumper under luacov, one stats file per process,
merged afterwards (the pure Lua hook: `cluacov`
is built against PUC Lua internals and crashes under LuaJIT), checks that the
outputs are unchanged and writes to `target/oracle-coverage/`:

- `summary.txt`: hits, misses and coverage per file,
- `uncovered.txt`: every line the corpus never runs, as `file:line: source`,
- `luacov.report.out`: the full annotated report.

CI publishes the summary on the run page and the files as an artifact.
