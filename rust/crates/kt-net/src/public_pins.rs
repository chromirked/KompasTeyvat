use kt_core::atomic_io;
use kt_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime};

const HOYOLAB_PUBLIC_API: &str = "https://sg-public-api-static.hoyolab.com/common/map_user/ys_obc";
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_ICON_BYTES: usize = 256 * 1024;
const MAX_GUIDE_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_MEM_ICON_ENTRIES: usize = 48;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) KompasTeyvat/1.0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PinCategory {
    pub id: i32,
    pub group_name: String,
    pub name: String,
    pub icon_url: String,
    pub total_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PublicPin {
    pub id: String,
    pub map_id: i32,
    pub label_id: i32,
    pub lat: f64,
    pub lng: f64,
    pub floor_id: Option<String>,
    pub is_underground: bool,
    pub icon_sign: i32,
    pub z_level: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MapPinBundle {
    pub map_id: i32,
    pub categories: Vec<PinCategory>,
    pub pins: Vec<PublicPin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinGuideTip {
    pub text: String,
    pub image_url: Option<String>,
    pub image_png: Option<Arc<Vec<u8>>>,
    pub author: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinGuideInfo {
    pub pin_id: String,
    pub map_id: i32,
    pub title: String,
    pub tips: Vec<PinGuideTip>,
}

fn parse_i32_any(v: Option<&Value>) -> Option<i32> {
    let v = v?;
    v.as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn parse_f64_any(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    v.as_f64()
        .filter(|n| n.is_finite())
        .or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite())
        })
}

fn parse_id_string(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(s) = v.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_owned());
    }
    v.as_i64().map(|n| n.to_string())
}

pub fn normalize_catalog_lang(lang: &str) -> &'static str {
    if lang.trim().to_ascii_lowercase().starts_with("id") {
        "id-id"
    } else {
        "en-us"
    }
}

pub fn parse_hoyolab_public_bundle(
    map_id: i32,
    tree_json: &Value,
    points_json: &Value,
) -> MapPinBundle {
    let mut cat_meta: HashMap<i32, (String, String, String)> = HashMap::new();
    let mut cat_order: Vec<i32> = Vec::new();

    if let Some(groups) = tree_json
        .get("data")
        .and_then(|d| d.get("tree"))
        .and_then(Value::as_array)
    {
        for group in groups {
            let group_name = group
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Other")
                .trim()
                .to_owned();
            if let Some(children) = group.get("children").and_then(Value::as_array) {
                for ch in children {
                    let Some(id) = parse_i32_any(ch.get("id")) else {
                        continue;
                    };
                    let name = ch
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let icon = ch
                        .get("icon")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    if !cat_meta.contains_key(&id) {
                        cat_order.push(id);
                    }
                    cat_meta.insert(id, (group_name.clone(), name, icon));
                }
            }
        }
    }

    if let Some(lbls) = points_json
        .get("data")
        .and_then(|d| d.get("label_list"))
        .and_then(Value::as_array)
    {
        for lbl in lbls {
            let Some(id) = parse_i32_any(lbl.get("id")) else {
                continue;
            };
            let name = lbl
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let icon = lbl
                .get("icon")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            cat_meta.entry(id).or_insert_with(|| {
                cat_order.push(id);
                ("Other".to_owned(), name, icon)
            });
        }
    }

    let mut counts: HashMap<i32, usize> = HashMap::new();
    let mut pins = Vec::new();
    if let Some(raw_pts) = points_json
        .get("data")
        .and_then(|d| d.get("point_list"))
        .and_then(Value::as_array)
    {
        pins.reserve(raw_pts.len());
        for p in raw_pts {
            let Some(id) = parse_id_string(p.get("id")) else {
                continue;
            };
            let Some(label_id) = parse_i32_any(p.get("label_id")) else {
                continue;
            };
            let (Some(lng), Some(lat)) = (
                parse_f64_any(p.get("x_pos")),
                parse_f64_any(p.get("y_pos")),
            ) else {
                continue;
            };
            let floor_id = p
                .get("point_group")
                .and_then(|pg| parse_id_string(pg.get("floor_id")));
            let icon_sign = parse_i32_any(p.get("icon_sign")).unwrap_or(0);
            let z_level = parse_i32_any(p.get("z_level")).unwrap_or(0);
            let is_underground = icon_sign == 1 || floor_id.is_some();
            *counts.entry(label_id).or_insert(0) += 1;
            pins.push(PublicPin {
                id,
                map_id,
                label_id,
                lat,
                lng,
                floor_id,
                is_underground,
                icon_sign,
                z_level,
            });
        }
    }

    let categories: Vec<PinCategory> = cat_order
        .into_iter()
        .filter_map(|id| {
            let total = counts.get(&id).copied().unwrap_or(0);
            if total == 0 {
                return None;
            }
            let (group_name, name, icon_url) = cat_meta.remove(&id)?;
            Some(PinCategory {
                id,
                group_name,
                name,
                icon_url,
                total_count: total,
            })
        })
        .collect();

    MapPinBundle {
        map_id,
        categories,
        pins,
    }
}

fn bundle_cache_path(cache_dir: &Path, map_id: i32, lang: &str) -> PathBuf {
    cache_dir.join(format!("public_pins_{map_id}_{lang}.json"))
}

fn is_fresh_file(path: &Path, ttl: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < ttl)
}

pub fn fetch_public_map_bundle_lang(
    map_id: i32,
    lang: &str,
    cache_dir: &Path,
    force_refresh: bool,
) -> CoreResult<MapPinBundle> {
    let norm_lang = normalize_catalog_lang(lang);
    let cache_path = bundle_cache_path(cache_dir, map_id, norm_lang);
    if !force_refresh
        && is_fresh_file(&cache_path, CACHE_TTL)
        && let Ok(raw) = std::fs::read_to_string(&cache_path)
        && let Ok(bundle) = serde_json::from_str::<MapPinBundle>(&raw)
        && !bundle.pins.is_empty()
    {
        return Ok(bundle);
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| CoreError::Sync(e.to_string()))?;

    let tree_url = format!("{HOYOLAB_PUBLIC_API}/v1/map/label/tree?map_id={map_id}&app_sn=ys_obc&lang={norm_lang}");
    let pts_url = format!("{HOYOLAB_PUBLIC_API}/v2/map/point/list?map_id={map_id}&app_sn=ys_obc&lang={norm_lang}");

    let fetch_result: CoreResult<MapPinBundle> = (|| {
        let tree_val: Value = client
            .get(&tree_url)
            .header("Origin", "https://act.hoyolab.com")
            .header("Referer", "https://act.hoyolab.com/")
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| CoreError::Sync(format!("label/tree failed: {e}")))?;

        let pts_val: Value = client
            .get(&pts_url)
            .header("Origin", "https://act.hoyolab.com")
            .header("Referer", "https://act.hoyolab.com/")
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| CoreError::Sync(format!("point/list failed: {e}")))?;

        Ok(parse_hoyolab_public_bundle(map_id, &tree_val, &pts_val))
    })();

    match fetch_result {
        Ok(bundle) => {
            if let Ok(json_bytes) = serde_json::to_vec(&bundle) {
                let _ = atomic_io::write_bytes_atomic(&cache_path, &json_bytes);
            }
            Ok(bundle)
        }
        Err(err) => {
            if let Ok(raw) = std::fs::read_to_string(&cache_path)
                && let Ok(bundle) = serde_json::from_str::<MapPinBundle>(&raw)
                && !bundle.pins.is_empty()
            {
                return Ok(bundle);
            }
            Err(err)
        }
    }
}

pub fn clean_guide_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !out.ends_with(' ') && !out.ends_with('\n') {
                    out.push(' ');
                }
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_pin_guide_response(
    map_id: i32,
    pin_id: &str,
    fallback_title: &str,
    val: &Value,
) -> PinGuideInfo {
    let mut tips = Vec::new();
    let info = val.get("data").and_then(|d| d.get("info"));
    if let Some(info_obj) = info {
        let text = info_obj
            .get("content")
            .and_then(Value::as_str)
            .map(clean_guide_html)
            .unwrap_or_default();
        let img = info_obj
            .get("img")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.starts_with("http"))
            .map(str::to_owned);
        let editor = info_obj
            .get("editor_name")
            .or_else(|| info_obj.get("author_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Account Deleted"))
            .unwrap_or("HoYoLAB Map");
        if !text.is_empty() || img.is_some() {
            tips.push(PinGuideTip {
                text,
                image_url: img,
                image_png: None,
                author: editor.to_owned(),
            });
        }
    }

    if let Some(list) = val
        .get("data")
        .and_then(|d| d.get("content_list"))
        .and_then(Value::as_array)
    {
        for item in list.iter().take(4) {
            let text = item
                .get("content")
                .and_then(Value::as_str)
                .map(clean_guide_html)
                .unwrap_or_default();
            let img = item
                .get("img")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| s.starts_with("http"))
                .map(str::to_owned);
            let author = item
                .get("nickname")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("Komunitas HoYoLAB")
                .trim()
                .to_owned();
            if !text.is_empty() {
                tips.push(PinGuideTip {
                    text,
                    image_url: img,
                    image_png: None,
                    author,
                });
            }
        }
    }

    // Keep the main photo and show the first available note on the same card.
    if tips.len() > 1 && tips[0].text.is_empty() {
        let note = tips.remove(1);
        tips[0].text = note.text;
        tips[0].author = note.author;
    }

    PinGuideInfo {
        pin_id: pin_id.to_owned(),
        map_id,
        title: fallback_title.to_owned(),
        tips,
    }
}

fn fetch_downscaled_guide_png(client: &reqwest::blocking::Client, url: &str) -> Option<Arc<Vec<u8>>> {
    let resp = client
        .get(url)
        .header("Referer", "https://act.hoyolab.com/")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().ok()?;
    if bytes.is_empty() || bytes.len() > MAX_GUIDE_IMAGE_BYTES {
        return None;
    }
    let img = image::load_from_memory(&bytes).ok()?;
    let small = if img.width() > 420 || img.height() > 240 {
        img.thumbnail(420, 240)
    } else {
        img
    };
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(Arc::new(out.into_inner()))
}

fn complete_guide(
    info: &mut PinGuideInfo,
    lang: &str,
    fallback: impl FnOnce(&str) -> Option<PinGuideInfo>,
) {
    if info.tips.first().is_some_and(|tip| !tip.text.is_empty()) {
        return;
    }
    let (other, label) = if lang == "id-id" { ("en-us", "EN") } else { ("id-id", "ID") };
    if let Some(mut alt) = fallback(other)
        && let Some(first) = alt.tips.first_mut()
    {
        if first.image_url.is_none() {
            first.image_url = info.tips.first().and_then(|tip| tip.image_url.clone());
        }
        if !first.text.is_empty() {
            for tip in &mut alt.tips {
                tip.author.push_str(&format!(" · {label}"));
            }
            info.tips = alt.tips;
            return;
        }
        if info.tips.is_empty() {
            info.tips = alt.tips;
        }
    }
    let message = if lang == "id-id" {
        "Teks panduan HoYoLAB belum tersedia untuk pin ini."
    } else {
        "No HoYoLAB guide text available for this pin."
    };
    if let Some(first) = info.tips.first_mut() {
        first.text = message.into();
    } else {
        info.tips.push(PinGuideTip {
            text: message.into(),
            image_url: None,
            image_png: None,
            author: "HoYoLAB Map".into(),
        });
    }
}

pub fn fetch_pin_guide(
    map_id: i32,
    pin_id: &str,
    fallback_title: &str,
    lang: &str,
) -> CoreResult<PinGuideInfo> {
    let norm_lang = normalize_catalog_lang(lang);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| CoreError::Sync(e.to_string()))?;

    let request = |locale: &str, timeout: u64| -> CoreResult<PinGuideInfo> {
        let url = format!(
            "{HOYOLAB_PUBLIC_API}/v1/map/point/info?map_id={map_id}&point_id={pin_id}&app_sn=ys_obc&lang={locale}"
        );
        let val: Value = client
            .get(url)
            .timeout(Duration::from_secs(timeout))
            .header("Origin", "https://act.hoyolab.com")
            .header("Referer", "https://act.hoyolab.com/")
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| CoreError::Sync(format!("point/info failed: {e}")))?;
        Ok(parse_pin_guide_response(map_id, pin_id, fallback_title, &val))
    };
    let mut info = request(norm_lang, 8)?;
    complete_guide(&mut info, norm_lang, |other| request(other, 3).ok());
    if let Some(first) = info.tips.first_mut()
        && let Some(ref img_url) = first.image_url
    {
        first.image_png = fetch_downscaled_guide_png(&client, img_url);
    }
    Ok(info)
}

#[derive(Clone)]
pub struct PublicIconCache {
    inner: Arc<IconCacheInner>,
}

struct MemIconLru {
    map: HashMap<String, Vec<u8>>,
    order: VecDeque<String>,
}

impl MemIconLru {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &str) -> Option<&Vec<u8>> {
        self.map.get(key)
    }

    fn insert(&mut self, key: String, val: Vec<u8>) {
        if val.len() > MAX_ICON_BYTES {
            return;
        }
        if !self.map.contains_key(&key) {
            if self.map.len() >= MAX_MEM_ICON_ENTRIES
                && let Some(old) = self.order.pop_front()
            {
                self.map.remove(&old);
            }
            self.order.push_back(key.clone());
        }
        self.map.insert(key, val);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

struct IconCacheInner {
    cache_dir: PathBuf,
    mem: Mutex<MemIconLru>,
    label_urls: Mutex<HashMap<(i32, i32), String>>,
    inflight: Mutex<HashSet<String>>,
    icon_gen: AtomicU64,
    tx: mpsc::Sender<String>,
}

impl PublicIconCache {
    pub fn new(cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let (tx, rx) = mpsc::channel::<String>();
        let rx = Arc::new(Mutex::new(rx));
        let inner = Arc::new(IconCacheInner {
            cache_dir,
            mem: Mutex::new(MemIconLru::new()),
            label_urls: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashSet::new()),
            icon_gen: AtomicU64::new(1),
            tx,
        });
        for idx in 0..3 {
            let worker_inner = Arc::downgrade(&inner);
            let worker_rx = Arc::clone(&rx);
            let _ = thread::Builder::new()
                .name(format!("kt-icon-dl-{idx}"))
                .spawn(move || icon_download_worker(worker_inner, worker_rx));
        }
        Self { inner }
    }

    pub fn generation(&self) -> u64 {
        self.inner.icon_gen.load(Ordering::Acquire)
    }

    pub fn clear_ram_cache(&self) {
        self.inner
            .mem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub fn register_bundle_icons(&self, bundle: &MapPinBundle) {
        let mut map = self.inner.label_urls.lock().unwrap_or_else(|e| e.into_inner());
        for cat in &bundle.categories {
            if !cat.icon_url.is_empty() {
                map.insert((bundle.map_id, cat.id), cat.icon_url.clone());
            }
        }
    }

    pub fn get_url_bytes_or_request(&self, url: &str) -> Option<Vec<u8>> {
        let trimmed = url.trim();
        if trimmed.is_empty() || !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return None;
        }
        if let Some(bytes) = self
            .inner
            .mem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(trimmed)
        {
            return Some(bytes.clone());
        }
        let disk_path = Self::disk_path_for_url(&self.inner.cache_dir, trimmed);
        if let Ok(bytes) = std::fs::read(&disk_path)
            && !bytes.is_empty()
            && bytes.len() <= MAX_ICON_BYTES
        {
            self.inner
                .mem
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(trimmed.to_owned(), bytes.clone());
            return Some(bytes);
        }
        let should_queue = self
            .inner
            .inflight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(trimmed.to_owned());
        if should_queue && self.inner.tx.send(trimmed.to_owned()).is_err() {
            self.inner
                .inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(trimmed);
        }
        None
    }

    pub fn get_label_bytes_or_request(&self, map_id: i32, label_id: i32) -> Option<Vec<u8>> {
        let url = self
            .inner
            .label_urls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(map_id, label_id))
            .cloned()?;
        self.get_url_bytes_or_request(&url)
    }

    fn disk_path_for_url(dir: &Path, url: &str) -> PathBuf {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in url.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        dir.join(format!("ico_{h:016x}.bin"))
    }
}

fn icon_download_worker(
    cache: std::sync::Weak<IconCacheInner>,
    rx: Arc<Mutex<mpsc::Receiver<String>>>,
) {
    let client = std::cell::OnceCell::new();
    loop {
        let url = {
            let Ok(guard) = rx.lock() else {
                return;
            };
            match guard.recv() {
                Ok(u) => u,
                Err(_) => return,
            }
        };
        let Some(inner) = cache.upgrade() else { return };
        let disk_path = PublicIconCache::disk_path_for_url(&inner.cache_dir, &url);
        let client = client.get_or_init(|| {
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(8))
                .user_agent(USER_AGENT)
                .build()
        });
        if let Ok(client) = client
            && let Ok(resp) = client
            .get(&url)
            .header("Referer", "https://act.hoyolab.com/")
            .send()
            && resp.status().is_success()
            && let Ok(bytes) = resp.bytes()
            && !bytes.is_empty()
            && bytes.len() <= MAX_ICON_BYTES
        {
            let vec = bytes.to_vec();
            let _ = atomic_io::write_bytes_atomic(&disk_path, &vec);
            inner
                .mem
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(url.clone(), vec);
            inner.icon_gen.fetch_add(1, Ordering::Release);
        }
        inner
            .inflight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_public_tree_and_points_without_login() {
        let tree = json!({
            "retcode": 0,
            "data": {
                "tree": [{
                    "id": 2,
                    "name": "Oculi",
                    "children": [{
                        "id": 101,
                        "name": "Anemoculus",
                        "icon": "https://upload-os-bbs.hoyolab.com/anemo.png"
                    }]
                }]
            }
        });
        let pts = json!({
            "retcode": 0,
            "data": {
                "point_list": [
                    { "id": 9001, "label_id": 101, "x_pos": 120.5, "y_pos": -45.25, "icon_sign": 0, "z_level": 0 },
                    { "id": 9002, "label_id": 101, "x_pos": 200.0, "y_pos": 10.0, "icon_sign": 1, "z_level": 1, "point_group": { "group_id": 5, "floor_id": 12 } }
                ]
            }
        });
        let bundle = parse_hoyolab_public_bundle(2, &tree, &pts);
        assert_eq!(bundle.categories.len(), 1);
        assert_eq!(bundle.categories[0].name, "Anemoculus");
        assert_eq!(bundle.categories[0].total_count, 2);
        assert_eq!(bundle.pins.len(), 2);
        let mut legacy = serde_json::to_value(&bundle).unwrap();
        for pin in legacy["pins"].as_array_mut().unwrap() {
            pin["icon_url"] = json!(bundle.categories[0].icon_url);
            pin["name"] = json!(bundle.categories[0].name);
        }
        assert_eq!(
            serde_json::from_value::<MapPinBundle>(legacy).unwrap(),
            bundle
        );
        assert!(!bundle.pins[0].is_underground);
        assert!(bundle.pins[1].is_underground);
        assert_eq!(bundle.pins[1].floor_id.as_deref(), Some("12"));
    }

    #[test]
    fn guide_uses_local_notes_before_requesting_another_language() {
        let data = json!({"data": {
            "info": {"content":"<p>&nbsp;</p>", "img":"https://example.org/photo.png"},
            "content_list":[{"content":"<b>Behind the wall</b>"},{"content":"Use the ladder"}]
        }});
        let mut guide = parse_pin_guide_response(2, "1", "Chest", &data);
        complete_guide(&mut guide, "en-us", |_| panic!("unexpected fallback"));
        assert_eq!(guide.tips[0].text, "Behind the wall");
        assert_eq!(guide.tips[0].image_url.as_deref(), Some("https://example.org/photo.png"));
        assert_eq!(guide.tips[1].text, "Use the ladder");
    }

    #[test]
    fn guide_fallback_keeps_photo_even_if_translation_is_missing() {
        let data = json!({"data":{"info":{"img":"https://example.org/photo.png"}}});
        for lang in ["id-id", "en-us"] {
            let mut guide = parse_pin_guide_response(2, "1", "Chest", &data);
            complete_guide(&mut guide, lang, |other| {
                assert_ne!(lang, other);
                let note = json!({"data":{"info":{"content":"Climb up"}}});
                Some(parse_pin_guide_response(2, "1", "Chest", &note))
            });
            assert_eq!(guide.tips[0].text, "Climb up");
            assert_eq!(guide.tips[0].image_url.as_deref(), Some("https://example.org/photo.png"));
            let mut guide = parse_pin_guide_response(2, "1", "Chest", &data);
            complete_guide(&mut guide, lang, |_| None);
            assert!(guide.tips[0].image_url.is_some());
            assert!(!guide.tips[0].text.is_empty());
        }
    }

    #[test]
    fn guide_without_text_in_either_language_keeps_the_original_image() {
        let data = json!({"data":{"info":{"img":"https://example.org/photo.png"}}});
        let mut guide = parse_pin_guide_response(2, "1", "Chest", &data);
        complete_guide(&mut guide, "id-id", |_| {
            Some(parse_pin_guide_response(2, "1", "Chest", &Value::Null))
        });
        assert_eq!(guide.tips[0].image_url.as_deref(), Some("https://example.org/photo.png"));
        assert!(guide.tips[0].text.contains("belum tersedia"));
    }

    #[test]
    fn parses_pin_guide_html_and_ignores_editor_avatars() {
        let payload = json!({
            "retcode": 0,
            "data": {
                "info": {
                    "content": "<p>Climb the <b>ruin pillar</b> &amp; glide north.</p>",
                    "img": "https://upload-static.hoyoverse.com/guide_sample.png"
                },
                "correct_user_list": [
                    { "name": "SomeEditor", "img": "https://hyl-static-res-prod.hoyolab.com/avatar/avatar1.png" }
                ]
            }
        });
        let guide = parse_pin_guide_response(2, "13329", "Anemoculus", &payload);
        assert_eq!(guide.tips.len(), 1);
        assert_eq!(guide.tips[0].text, "Climb the ruin pillar & glide north.");
        assert_eq!(
            guide.tips[0].image_url.as_deref(),
            Some("https://upload-static.hoyoverse.com/guide_sample.png")
        );
    }

    #[test]
    fn idle_workers_release_every_cache_after_last_owner() {
        for count in 0..5 {
            let cache = PublicIconCache::new(std::env::temp_dir());
            let inner = Arc::downgrade(&cache.inner);
            let copies = vec![cache.clone(); count];
            drop(cache);
            assert_eq!(inner.upgrade().is_some(), count > 0);
            drop(copies);
            assert!(inner.upgrade().is_none());
        }
    }
}
