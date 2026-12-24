//! The engine's typed game data, made at build time from upstream's data
//! files: the importer evaluates them, [`data_lua`] does what
//! `Modules/Data.lua` does on top of them, and the engine's typed tables
//! are read from the result and encoded in its binary form
//! (`engine::codec`). No Lua runs when the engine loads it.

pub mod data_lua;
mod enchantments;
mod jsonc;
pub mod mod_parser;
mod query_mods;
mod uniques;

use engine::calc_setup::SetupData;
use engine::config::ConfigData;
use engine::config_tab::OptionDefault;
use engine::game_data::{GameData, TreeVersion, WorldArea};
use engine::item_data::ItemData;
use engine::mod_parser::{ModParser, ParserData};
use engine::skill_data::SkillData;
use engine::tree::PassiveTree;
use lua::Key;
use lua::{TableRef, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

/// Upstream's `data` table as `Data.lua` leaves it (the parts ported so
/// far), with the globals of `Data/Global.lua`
pub struct Source {
    pub src_dir: PathBuf,
    pub globals: TableRef,
    pub data: TableRef,
}

impl Source {
    /// Imports upstream's data files from its `src/` directory and
    /// processes them.
    pub fn load(src_dir: &Path) -> Result<Source> {
        let raw = importer::import(src_dir).map_err(|e| e.to_string())?;
        let src = Source {
            src_dir: src_dir.to_path_buf(),
            globals: raw.globals,
            data: raw.data,
        };
        data_lua::process(&src)?;
        engine::data::Data::new(src.globals.clone(), src.data.clone());
        Ok(src)
    }

    /// An importer with the globals and `data` upstream's modules see
    pub fn importer(&self) -> importer::Importer {
        let mut im = importer::Importer::new(&self.src_dir);
        for (k, v) in self.globals.entries() {
            if let Key::Str(name) = k {
                im.env.globals.insert(name.to_str_lossy().into_owned(), v);
            }
        }
        im.env
            .globals
            .insert("data".into(), Value::Table(self.data.clone()));
        im
    }

    /// `treeVersionList` of `GameVersions.lua`, oldest first
    pub fn tree_versions(&self) -> Result<Vec<String>> {
        let mut im = self.importer();
        im.load("GameVersions", vec![]).map_err(|e| e.to_string())?;
        let list = im.global("treeVersionList");
        let list = list.as_table().ok_or("no treeVersionList")?.array();
        let versions: Vec<String> = list
            .iter()
            .map(|v| v.as_str().map(|s| s.to_str_lossy().into_owned()))
            .collect::<Option<_>>()
            .ok_or("treeVersionList holds a non-string")?;
        if versions.is_empty() {
            return Err("treeVersionList is empty".into());
        }
        Ok(versions)
    }

    /// `treeVersions` of `GameVersions.lua`: each version's display, number
    /// and link prefix
    pub fn tree_version_info(&self, versions: &[String]) -> Result<Vec<TreeVersion>> {
        let mut im = self.importer();
        im.load("GameVersions", vec![]).map_err(|e| e.to_string())?;
        let all = im.global("treeVersions");
        let all = all.as_table().ok_or("no treeVersions")?;
        versions
            .iter()
            .map(|v| {
                let t = all.get_str(v);
                let t = t
                    .as_table()
                    .ok_or_else(|| format!("no treeVersions[{v}]"))?;
                let s = |k: &str| {
                    t.get_str(k)
                        .as_str()
                        .map(|s| s.to_str_lossy().into_owned())
                        .ok_or_else(|| format!("treeVersions[{v}].{k}"))
                };
                Ok(TreeVersion {
                    display: s("display")?,
                    num: t
                        .get_str("num")
                        .as_number()
                        .ok_or_else(|| format!("treeVersions[{v}].num"))?,
                    url: s("url")?,
                })
            })
            .collect()
    }

    /// The stat descriptions of the gems' quality stats, in the scopes of
    /// their skills, and of the timeless jewels' passives' stats in
    /// `stat_descriptions`, which Find Timeless Jewel's Generate describes
    /// (`Data/StatDescriptions`)
    pub fn stat_descriptions(
        &self,
        skills: &SkillData,
    ) -> Result<engine::stat_describer::StatDescriptions> {
        let mut scopes = std::collections::BTreeSet::new();
        let mut stats = std::collections::HashSet::new();
        for e in skills.skills.values() {
            if let Some(s) = &e.stat_description_scope {
                scopes.insert(s.clone());
            }
            stats.extend(e.quality_stats.iter().map(|(s, _)| s.clone()));
        }
        let mut im = self.importer();
        let legion = im
            .load1("Data/TimelessJewelData/LegionPassives", vec![])
            .map_err(|e| e.to_string())?;
        for list in ["nodes", "additions"] {
            let Some(t) = legion.as_table().map(|t| t.get_str(list)) else {
                continue;
            };
            for (_, n) in t.as_table().map(|t| t.entries()).unwrap_or_default() {
                let Some(st) = n.as_table().map(|n| n.get_str("stats")) else {
                    continue;
                };
                for (k, _) in st.as_table().map(|t| t.entries()).unwrap_or_default() {
                    if let Some(k) = k.to_value().as_str() {
                        stats.insert(k.to_str_lossy().into_owned());
                    }
                }
            }
        }
        scopes.insert("stat_descriptions".to_string());
        let names: Vec<String> = scopes.into_iter().collect();
        engine::stat_describer::StatDescriptions::from_lua(
            &names,
            &mut |name| {
                im.load1(&format!("Data/StatDescriptions/{name}"), vec![])
                    .map_err(|e| e.to_string())
            },
            &stats,
        )
    }

    /// `data.monsterExperienceLevelMap`
    pub fn monster_experience_levels(&self) -> Result<Vec<f64>> {
        let map = self.data.get_str("monsterExperienceLevelMap");
        map.as_table()
            .ok_or("no monsterExperienceLevelMap")?
            .array()
            .iter()
            .map(|v| {
                v.as_number()
                    .ok_or_else(|| "a level that is no number".to_string())
            })
            .collect()
    }

    /// `data.worldAreas`: the areas the minions are found in, by id, the
    /// first of each name, which `SpawnListControl`'s tooltip looks for
    pub fn world_areas(&self, setup: &SetupData) -> Result<Vec<WorldArea>> {
        let mut im = self.importer();
        let areas = TableRef::new();
        im.load("Data/WorldAreas", vec![Value::Table(areas.clone())])
            .map_err(|e| e.to_string())?;
        let mut spawns: HashSet<&str> = setup
            .minions
            .values()
            .flat_map(|m| m.spawn_location.iter().map(String::as_str))
            .collect();
        let mut areas = areas.entries();
        areas.sort_by_key(|(k, _)| match k {
            Key::Str(s) => s.as_bytes().to_vec(),
            _ => Vec::new(),
        });
        let mut out = Vec::new();
        for (_, area) in areas {
            let area = area.as_table().ok_or("an area that is no table")?.clone();
            let name = area.get_str("name");
            let name = name.as_str().ok_or("an area without a name")?;
            let name = name.to_str_lossy();
            if !spawns.remove(&*name) {
                continue;
            }
            let list = |k: &str| match area.get_str(k) {
                Value::Nil => Ok(Vec::new()),
                l => uniques::strings(&l),
            };
            out.push(WorldArea {
                name: name.into_owned(),
                description: list("description")?,
                bosses: list("bossVarieties")?,
                level: area.get_str("level").as_number().ok_or("no area level")?,
                monsters: list("monsterVarieties")?,
            });
        }
        Ok(out)
    }

    /// `poePlannerVersions` of `GameVersions.lua`, by number
    pub fn poe_planner_versions(&self) -> Result<Vec<(f64, String)>> {
        let mut im = self.importer();
        im.load("GameVersions", vec![]).map_err(|e| e.to_string())?;
        let all = im.global("poePlannerVersions");
        let all = all.as_table().ok_or("no poePlannerVersions")?;
        let mut out: Vec<(f64, String)> = all
            .borrow()
            .iter()
            .filter_map(|(k, v)| match k {
                Key::Int(n) => Some((n as f64, v.as_str()?.to_str_lossy().into_owned())),
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(out)
    }

    /// The options' defaults, from `Modules/ConfigOptions.lua` evaluated as
    /// data: its functions are ported by name in `engine::config`
    pub fn option_defaults(&self) -> Result<Vec<OptionDefault>> {
        Ok(engine::config_tab::option_defaults(&self.config_options()?))
    }

    /// The options of the Configuration tab as its controls show them
    pub fn config_vars(&self) -> Result<Vec<engine::config_tab::ConfigVar>> {
        let data = Value::Table(self.data.clone());
        Ok(engine::config_tab::config_vars(
            &self.config_options()?,
            &data,
        ))
    }

    /// `Modules/ConfigOptions.lua`'s `varList`
    fn config_options(&self) -> Result<Value> {
        let mut im = self.importer();
        for g in ["string", "table"] {
            im.env
                .globals
                .entry(g.into())
                .or_insert_with(|| Value::Table(TableRef::new()));
        }
        im.load1("Modules/ConfigOptions", vec![])
            .map_err(|e| e.to_string())
    }

    /// The labels of `data.jewelRadius` for a tree version
    /// (`data.setJewelRadiiGlobally`)
    pub fn jewel_radius(&self, version: &str) -> Result<Vec<String>> {
        let mut nums = version.split('_').filter_map(|p| p.parse::<u32>().ok());
        let (major, minor) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0));
        let set = if major <= 3 && minor <= 15 {
            "3_15"
        } else {
            "3_16"
        };
        let radii = self.data.get_str("jewelRadii");
        let list = radii.as_table().map(|t| t.get_str(set)).unwrap_or_default();
        list.as_table()
            .ok_or("no jewel radii")?
            .array()
            .iter()
            .map(|r| {
                r.as_table()
                    .and_then(|r| {
                        r.get_str("label")
                            .as_str()
                            .map(|s| s.to_str_lossy().into_owned())
                    })
                    .ok_or_else(|| "a jewel radius without a label".to_string())
            })
            .collect()
    }

    /// The mod parser's typed tables, with upstream's mod cache
    pub fn mod_parser_data(&self) -> Result<ParserData> {
        mod_parser::parser_data(&self.src_dir)
    }

    /// The mod parser, read from its binary form
    pub fn mod_parser(&self) -> Result<ModParser> {
        ModParser::decode(&self.mod_parser_data()?.encode())
    }

    /// A tree version's passive tree, with the timeless jewels' keystones
    pub fn tree(&self, version: &str, parser: &ModParser, latest: bool) -> Result<PassiveTree> {
        self.tree_loader()?.tree(version, parser, latest)
    }

    /// What loads the passive trees, free of the Lua state, so threads can
    /// share it
    pub fn tree_loader(&self) -> Result<TreeLoader> {
        let radii = self.data.get_str("jewelRadii");
        Ok(TreeLoader {
            src_dir: self.src_dir.clone(),
            radii: [
                engine::tree::jewel_radii(&radii, "3_15")?,
                engine::tree::jewel_radii(&radii, "3_16")?,
            ],
        })
    }

    /// The timeless jewels' data, their look-up tables read from the
    /// source directory when first needed
    pub fn timeless(&self, parser: &ModParser) -> Result<engine::timeless::Timeless> {
        timeless(&self.src_dir, parser)
    }

    pub fn global(&self, name: &str) -> Value {
        self.globals.get_str(name)
    }

    pub fn items(&self) -> Result<ItemData> {
        ItemData::from_lua(&self.value(), &self.global("colorCodes"))
            .map_err(|e| format!("item data: {e}"))
    }

    pub fn skills(&self) -> Result<SkillData> {
        SkillData::from_lua(
            &self.value(),
            &self.global("colorCodes"),
            &self.global("SkillType"),
        )
        .map_err(|e| format!("skill data: {e}"))
    }

    pub fn setup(&self) -> Result<SetupData> {
        SetupData::from_lua(
            &self.value(),
            &self.global("ModFlag"),
            &self.global("KeywordFlag"),
        )
        .map_err(|e| format!("setup data: {e}"))
    }

    pub fn config(&self) -> Result<ConfigData> {
        ConfigData::from_lua(&self.value(), &self.global("SkillType"))
            .map_err(|e| format!("config data: {e}"))
    }

    fn value(&self) -> Value {
        Value::Table(self.data.clone())
    }

    /// The mods of the item editor's Add Modifier popup
    pub fn craft(&self) -> Result<engine::item_data::CraftData> {
        let mut im = self.importer();
        let delve = im
            .load1("Data/DelveDropOnly", vec![])
            .map_err(|e| e.to_string())?;
        let incursion = im
            .load1("Data/IncursionDropOnly", vec![])
            .map_err(|e| e.to_string())?;
        engine::item_data::CraftData::from_lua(&Value::Table(self.data.clone()), &delve, &incursion)
    }

    pub fn game_data(&self) -> Result<GameData> {
        let versions = self.tree_versions()?;
        let skills = self.skills()?;
        let setup = self.setup()?;
        Ok(GameData {
            items: self.items()?,
            stat_descriptions: self.stat_descriptions(&skills)?,
            skills,
            world_areas: self.world_areas(&setup)?,
            setup,
            config: self.config()?,
            option_defaults: self.option_defaults()?,
            config_vars: self.config_vars()?,
            jewel_radius: self.jewel_radius(versions.last().unwrap())?,
            tree_version_info: self.tree_version_info(&versions)?,
            poe_planner_versions: self.poe_planner_versions()?,
            monster_experience_levels: self.monster_experience_levels()?,
            tree_versions: versions,
            uniques: self.uniques()?,
            rares: self.rares()?,
            viscera: self.viscera()?,
            item_base_lists: self.item_base_lists()?,
            enchantments: self.enchantments()?,
            vestigial_mod_mappings: self.vestigial_mod_mappings()?,
            craft: self.craft()?,
            query_mods: self.query_mods()?,
        })
    }
}

/// A timeless jewel's look-up table as upstream ships it, by its name
/// without spaces (`LethalPride`): a zlib stream in `<name>.zip`, or split
/// over `<name>.zip.part0`, `part1`, ...
/// Loads the passive trees from upstream's source directory
pub struct TreeLoader {
    src_dir: PathBuf,
    /// The jewel radii before 3.16 and since
    radii: [Vec<(f64, f64)>; 2],
}

impl TreeLoader {
    /// A tree version's passive tree, with the timeless jewels' keystones
    pub fn tree(&self, version: &str, parser: &ModParser, latest: bool) -> Result<PassiveTree> {
        let mut im = importer::Importer::new(&self.src_dir);
        let data = im
            .load1(&format!("TreeData/{version}/tree"), vec![])
            .map_err(|e| e.to_string())?;
        // As `engine::tree::jewel_radii` picks the set
        let mut nums = version.split('_').filter_map(|p| p.parse::<u32>().ok());
        let (major, minor) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0));
        let radii = &self.radii[usize::from(!(major <= 3 && minor <= 15))];
        let mut tree = PassiveTree::new(version, &data, radii, parser, latest)?;
        let legion = im
            .load1("Data/TimelessJewelData/LegionPassives", vec![])
            .map_err(|e| e.to_string())?;
        tree.add_legion_keystones(&legion, parser)?;
        let tattoos = im
            .load1("Data/TattooPassives", vec![])
            .map_err(|e| e.to_string())?;
        tree.add_tattoos(&tattoos, parser)?;
        Ok(tree)
    }
}

/// The timeless jewels' data from upstream's source directory, their
/// look-up tables read when first needed
pub fn timeless(src_dir: &Path, parser: &ModParser) -> Result<engine::timeless::Timeless> {
    let mut im = importer::Importer::new(src_dir);
    let legion = im
        .load1("Data/TimelessJewelData/LegionPassives", vec![])
        .map_err(|e| e.to_string())?;
    let mapping = im
        .load1("Data/TimelessJewelData/NodeIndexMapping", vec![])
        .map_err(|e| e.to_string())?;
    let names = im
        .load1("Data/TimelessJewelData/AbyssNotableNames", vec![])
        .map_err(|e| e.to_string())?;
    let src_dir = src_dir.to_path_buf();
    let loader = move |name: &str| {
        let packed = timeless_lut_packed(&src_dir, name)
            .ok_or_else(|| format!("no timeless jewel data for {name}"))?;
        miniz_oxide::inflate::decompress_to_vec_zlib(&packed)
            .map_err(|e| format!("timeless jewel data for {name}: {e:?}"))
    };
    engine::timeless::Timeless::from_lua(&legion, &mapping, &names, parser, Box::new(loader))
}

pub fn timeless_lut_packed(src_dir: &Path, name: &str) -> Option<Vec<u8>> {
    let dir = src_dir.join("Data/TimelessJewelData");
    if let Ok(b) = std::fs::read(dir.join(format!("{name}.zip"))) {
        return Some(b);
    }
    let mut parts = Vec::new();
    for k in 0.. {
        match std::fs::read(dir.join(format!("{name}.zip.part{k}"))) {
            Ok(b) => parts.extend(b),
            Err(_) => break,
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// The typed game data of upstream's `src/` directory, encoded.
pub fn build(src_dir: &Path) -> Result<Vec<u8>> {
    Ok(engine::codec::encode(&Source::load(src_dir)?.game_data()?))
}
