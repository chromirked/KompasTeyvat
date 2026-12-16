use crate::public_pins::PinCategory;
use kt_core::atomic_io;
use kt_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const YATTA_API_BASE: &str = "https://gi.yatta.moe/api/v2/en";
const YATTA_ICON_BASE: &str = "https://gi.yatta.moe/assets/UI";
const FARMING_CACHE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) KompasTeyvat/1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialKind {
    LocalSpecialty,
    MobDrop,
    WorldBoss,
}

impl MaterialKind {
    pub const fn label_id(self) -> &'static str {
        match self {
            Self::LocalSpecialty => "Local Specialty",
            Self::MobDrop => "Mob Drop",
            Self::WorldBoss => "World Boss",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterSummary {
    pub id: String,
    pub name: String,
    pub element: String,
    pub rank: u8,
    pub icon_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterMaterial {
    pub id: String,
    pub name: String,
    pub kind: MaterialKind,
    pub icon_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MaterialMeta {
    id: String,
    name: String,
    raw_type: String,
    icon: String,
}

fn is_fresh(path: &Path, ttl: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < ttl)
}

fn build_client() -> CoreResult<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(18))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| CoreError::Sync(e.to_string()))
}

fn element_display(raw: &str) -> String {
    match raw {
        "Water" => "Hydro",
        "Fire" => "Pyro",
        "Ice" => "Cryo",
        "Electric" => "Electro",
        "Wind" => "Anemo",
        "Rock" => "Geo",
        "Grass" => "Dendro",
        other => other,
    }
    .to_owned()
}

pub fn parse_character_list(val: &Value) -> Vec<CharacterSummary> {
    let mut out = Vec::new();
    let Some(items) = val
        .get("data")
        .and_then(|d| d.get("items"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (id, item) in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        if name.is_empty() || name.eq_ignore_ascii_case("Traveler") {
            continue;
        }
        let element = element_display(item.get("element").and_then(Value::as_str).unwrap_or(""));
        let rank = item.get("rank").and_then(Value::as_u64).unwrap_or(4) as u8;
        let icon = item.get("icon").and_then(Value::as_str).unwrap_or("").trim();
        let icon_url = if icon.is_empty() {
            String::new()
        } else {
            format!("{YATTA_ICON_BASE}/{icon}.png")
        };
        out.push(CharacterSummary {
            id: id.clone(),
            name,
            element,
            rank,
            icon_url,
        });
    }
    out.sort_by(|a, b| b.rank.cmp(&a.rank).then_with(|| a.name.cmp(&b.name)));
    out
}

pub fn fetch_character_list(
    cache_dir: &Path,
    force_refresh: bool,
) -> CoreResult<Vec<CharacterSummary>> {
    let cache_path = cache_dir.join("yatta_avatars.json");
    if !force_refresh
        && is_fresh(&cache_path, FARMING_CACHE_TTL)
        && let Ok(raw) = std::fs::read_to_string(&cache_path)
        && let Ok(list) = serde_json::from_str::<Vec<CharacterSummary>>(&raw)
        && !list.is_empty()
    {
        return Ok(list);
    }

    let client = build_client()?;
    let url = format!("{YATTA_API_BASE}/avatar");
    let res: CoreResult<Vec<CharacterSummary>> = (|| {
        let val: Value = client
            .get(&url)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| CoreError::Sync(format!("yatta avatar list failed: {e}")))?;
        Ok(parse_character_list(&val))
    })();

    match res {
        Ok(list) => {
            if let Ok(bytes) = serde_json::to_vec(&list) {
                let _ = atomic_io::write_bytes_atomic(&cache_path, &bytes);
            }
            Ok(list)
        }
        Err(err) => {
            if let Ok(raw) = std::fs::read_to_string(&cache_path)
                && let Ok(list) = serde_json::from_str::<Vec<CharacterSummary>>(&raw)
                && !list.is_empty()
            {
                return Ok(list);
            }
            Err(err)
        }
    }
}

fn fetch_material_index(
    cache_dir: &Path,
    force_refresh: bool,
) -> CoreResult<HashMap<String, MaterialMeta>> {
    let cache_path: PathBuf = cache_dir.join("yatta_materials.json");
    if !force_refresh
        && is_fresh(&cache_path, FARMING_CACHE_TTL)
        && let Ok(raw) = std::fs::read_to_string(&cache_path)
        && let Ok(map) = serde_json::from_str::<HashMap<String, MaterialMeta>>(&raw)
        && !map.is_empty()
    {
        return Ok(map);
    }

    let client = build_client()?;
    let url = format!("{YATTA_API_BASE}/material");
    let res: CoreResult<HashMap<String, MaterialMeta>> = (|| {
        let val: Value = client
            .get(&url)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| CoreError::Sync(format!("yatta material list failed: {e}")))?;
        let mut map = HashMap::new();
        if let Some(items) = val
            .get("data")
            .and_then(|d| d.get("items"))
            .and_then(Value::as_object)
        {
            for (id, item) in items {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                let raw_type = item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                let icon = item
                    .get("icon")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                if !name.is_empty() {
                    map.insert(
                        id.clone(),
                        MaterialMeta {
                            id: id.clone(),
                            name,
                            raw_type,
                            icon,
                        },
                    );
                }
            }
        }
        Ok(map)
    })();

    match res {
        Ok(map) => {
            if let Ok(bytes) = serde_json::to_vec(&map) {
                let _ = atomic_io::write_bytes_atomic(&cache_path, &bytes);
            }
            Ok(map)
        }
        Err(err) => {
            if let Ok(raw) = std::fs::read_to_string(&cache_path)
                && let Ok(map) = serde_json::from_str::<HashMap<String, MaterialMeta>>(&raw)
                && !map.is_empty()
            {
                return Ok(map);
            }
            Err(err)
        }
    }
}

fn classify_material(raw_type: &str, name: &str) -> Option<MaterialKind> {
    let lower_type = raw_type.to_ascii_lowercase();
    let lower_name = name.to_ascii_lowercase();
    if lower_type.contains("localspecialty") {
        return Some(MaterialKind::LocalSpecialty);
    }
    if lower_type == "characterlevelupmaterial" {
        if lower_name.contains("sliver")
            || lower_name.contains("fragment")
            || lower_name.contains("chunk")
            || lower_name.contains("gemstone")
        {
            return None;
        }
        return Some(MaterialKind::WorldBoss);
    }
    if lower_type == "characterandweaponenhancementmaterial" {
        return Some(MaterialKind::MobDrop);
    }
    None
}

pub fn fetch_character_materials(
    char_id: &str,
    cache_dir: &Path,
    force_refresh: bool,
) -> CoreResult<Vec<CharacterMaterial>> {
    let cache_path = cache_dir.join(format!("yatta_char_{char_id}.json"));
    if !force_refresh
        && is_fresh(&cache_path, FARMING_CACHE_TTL)
        && let Ok(raw) = std::fs::read_to_string(&cache_path)
        && let Ok(list) = serde_json::from_str::<Vec<CharacterMaterial>>(&raw)
        && !list.is_empty()
    {
        return Ok(list);
    }

    let mat_index = fetch_material_index(cache_dir, force_refresh)?;
    let client = build_client()?;
    let url = format!("{YATTA_API_BASE}/avatar/{char_id}");
    let res: CoreResult<Vec<CharacterMaterial>> = (|| {
        let val: Value = client
            .get(&url)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| CoreError::Sync(format!("yatta avatar {char_id} failed: {e}")))?;

        let mut seen_kinds: HashSet<MaterialKind> = HashSet::new();
        let mut out = Vec::new();
        if let Some(asc) = val
            .get("data")
            .and_then(|d| d.get("ascension"))
            .and_then(Value::as_object)
        {
            let mut ids: Vec<&String> = asc.keys().collect();
            ids.sort();
            for mat_id in ids {
                let Some(meta) = mat_index.get(mat_id) else {
                    continue;
                };
                let Some(kind) = classify_material(&meta.raw_type, &meta.name) else {
                    continue;
                };
                if !seen_kinds.insert(kind) {
                    continue;
                }
                let icon_url = if meta.icon.is_empty() {
                    String::new()
                } else {
                    format!("{YATTA_ICON_BASE}/{}.png", meta.icon)
                };
                out.push(CharacterMaterial {
                    id: meta.id.clone(),
                    name: meta.name.clone(),
                    kind,
                    icon_url,
                });
            }
        }
        out.sort_by_key(|m| match m.kind {
            MaterialKind::LocalSpecialty => 0,
            MaterialKind::MobDrop => 1,
            MaterialKind::WorldBoss => 2,
        });
        Ok(out)
    })();

    match res {
        Ok(list) => {
            if let Ok(bytes) = serde_json::to_vec(&list) {
                let _ = atomic_io::write_bytes_atomic(&cache_path, &bytes);
            }
            Ok(list)
        }
        Err(err) => {
            if let Ok(raw) = std::fs::read_to_string(&cache_path)
                && let Ok(list) = serde_json::from_str::<Vec<CharacterMaterial>>(&raw)
                && !list.is_empty()
            {
                return Ok(list);
            }
            Err(err)
        }
    }
}

fn normalize_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn mob_drop_keywords(mat_name: &str) -> Vec<&'static str> {
    let lower = mat_name.to_ascii_lowercase();
    let table: &[(&[&str], &[&str])] = &[
        (&["nectar"], &["whopperflower"]),
        (&["slime"], &["slime"]),
        (&["mask"], &["hilichurl"]),
        (&["scroll"], &["samachurl"]),
        (&["arrowhead"], &["hilichurl shooter"]),
        (&["insignia"], &["treasure hoarder", "fatui"]),
        (&["handguard"], &["nobushi", "kairagi"]),
        (&["spectral"], &["specter"]),
        (&["fungal", "luminescent pollen", "crystalline cyst"], &["fungi"]),
        (&["red satin", "trimmed red silk", "rich red brocade"], &["eremite"]),
        (&["meshing gear", "mechanical spur", "artificed dynamic"], &["clockwork meka"]),
        (&["transoceanic", "xenochromatic"], &["fontemer aberrant"]),
        (&["juvenile fang", "seasoned fang", "tyrant's fang"], &["saurian"]),
        (&["whistle"], &["sauroform tribal"]),
        (&["tainted water"], &["tainted hydro"]),
        (&["rift core"], &["breacher primus"]),
        (&["hilt"], &["praetorian golem"]),
        (&["chaos"], &["ruin guard", "ruin hunter", "ruin drake", "ruin sentinel"]),
        (&["horn"], &["mitachurl", "lawachurl"]),
        (&["ley line"], &["abyss mage"]),
        (&["mist grass"], &["fatui cicin"]),
        (&["sacrificial knife"], &["fatui pyro agent"]),
        (&["bone shard"], &["geovishap"]),
        (&["statuette"], &["black serpent"]),
        (&["prism"], &["primal construct"]),
        (&["shell"], &["consecrated beast"]),
        (&["flower", "bud"], &["hilichurl rogue"]),
        (&["pocket watch", "operative"], &["fatui operative"]),
    ];
    let mut keys = Vec::new();
    for (needles, targets) in table {
        if needles.iter().any(|n| lower.contains(n)) {
            keys.extend_from_slice(targets);
        }
    }
    keys
}

pub fn match_farming_categories(
    materials: &[CharacterMaterial],
    categories: &[PinCategory],
    include_specialty: bool,
    include_mob: bool,
    include_boss: bool,
) -> Vec<i32> {
    let mut matched = Vec::new();
    for mat in materials {
        let allowed = match mat.kind {
            MaterialKind::LocalSpecialty => include_specialty,
            MaterialKind::MobDrop => include_mob,
            MaterialKind::WorldBoss => include_boss,
        };
        if !allowed {
            continue;
        }
        let norm_mat = normalize_name(&mat.name);
        let mut found_any = false;
        for cat in categories {
            let norm_cat = normalize_name(&cat.name);
            if norm_cat == norm_mat
                || (norm_mat.len() >= 5 && (norm_cat.contains(&norm_mat) || norm_mat.contains(&norm_cat)))
            {
                if !matched.contains(&cat.id) {
                    matched.push(cat.id);
                }
                found_any = true;
            }
        }
        if !found_any && mat.kind == MaterialKind::MobDrop {
            let kws = mob_drop_keywords(&mat.name);
            for kw in kws {
                for cat in categories {
                    let norm_cat = normalize_name(&cat.name);
                    if norm_cat.contains(kw) && !matched.contains(&cat.id) {
                        matched.push(cat.id);
                    }
                }
            }
        }
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_furina_specialty_and_whopperflower_mob_drop() {
        let mats = vec![
            CharacterMaterial {
                id: "101238".into(),
                name: "Lakelight Lily".into(),
                kind: MaterialKind::LocalSpecialty,
                icon_url: String::new(),
            },
            CharacterMaterial {
                id: "112038".into(),
                name: "Whopperflower Nectar".into(),
                kind: MaterialKind::MobDrop,
                icon_url: String::new(),
            },
            CharacterMaterial {
                id: "113057".into(),
                name: "Water That Failed To Transcend".into(),
                kind: MaterialKind::WorldBoss,
                icon_url: String::new(),
            },
        ];
        let cats = vec![
            PinCategory {
                id: 501,
                group_name: "Local Specialties".into(),
                name: "Lakelight Lily".into(),
                icon_url: String::new(),
                total_count: 78,
            },
            PinCategory {
                id: 601,
                group_name: "Enemies".into(),
                name: "Whopperflower".into(),
                icon_url: String::new(),
                total_count: 92,
            },
        ];
        let ids = match_farming_categories(&mats, &cats, true, true, false);
        assert_eq!(ids, vec![501, 601]);
        let spec_only = match_farming_categories(&mats, &cats, true, false, false);
        assert_eq!(spec_only, vec![501]);
    }
}
