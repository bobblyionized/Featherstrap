//! The font library: Fontsource's catalogue of open-source fonts (it includes the Google
//! Fonts collection). Listing needs no key; a chosen font's regular .ttf is downloaded
//! from the same project's CDN and handed to the font mod.

use crate::{deployment, mods, paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const LIST_URL: &str = "https://api.fontsource.org/v1/fonts";
const FILE_BASE: &str = "https://cdn.jsdelivr.net/fontsource/fonts";
const CACHE_FOR: Duration = Duration::from_secs(24 * 3600);
const MAX_FONT_BYTES: usize = 25 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontEntry {
    pub id: String,
    pub family: String,
    pub category: String,
    /// Kept for choosing the file; not part of what the page needs.
    #[serde(default)]
    pub weights: Vec<u32>,
    #[serde(default, rename = "defSubset")]
    pub def_subset: String,
}

fn cache_file() -> PathBuf {
    paths::base().join("fonts_cache.json")
}

/// Font ids become part of a URL and a file name.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn parse_list(reply: &Value) -> Vec<FontEntry> {
    let mut out: Vec<FontEntry> = reply
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let id = f.get("id")?.as_str()?.to_string();
            let family = f.get("family")?.as_str()?.trim().to_string();
            let weights: Vec<u32> = f.get("weights")?.as_array()?.iter().filter_map(|w| w.as_u64().map(|w| w as u32)).collect();
            let styles: Vec<&str> = f.get("styles")?.as_array()?.iter().filter_map(Value::as_str).collect();
            // Roblox text needs an upright face, and icon fonts are no use as a text font.
            let category = f.get("category").and_then(Value::as_str).unwrap_or("other").to_string();
            if !valid_id(&id) || family.is_empty() || weights.is_empty() || !styles.contains(&"normal") || category == "icons" {
                return None;
            }
            let subsets: Vec<&str> = f.get("subsets")?.as_array()?.iter().filter_map(Value::as_str).collect();
            if !subsets.contains(&"latin") {
                return None;
            }
            Some(FontEntry { id, family, category, weights, def_subset: "latin".to_string() })
        })
        .collect();
    out.sort_by(|a, b| a.family.to_lowercase().cmp(&b.family.to_lowercase()));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

pub fn list() -> anyhow::Result<Vec<FontEntry>> {
    let cached: Option<Vec<FontEntry>> = std::fs::metadata(cache_file())
        .ok()
        .and_then(|m| m.modified().ok())
        .filter(|t| SystemTime::now().duration_since(*t).map(|age| age < CACHE_FOR).unwrap_or(false))
        .and_then(|_| std::fs::read_to_string(cache_file()).ok())
        .and_then(|t| serde_json::from_str(&t).ok());
    if let Some(list) = cached.filter(|l: &Vec<FontEntry>| !l.is_empty()) {
        return Ok(list);
    }
    let http = deployment::client()?;
    let fetched = http
        .get(LIST_URL)
        .timeout(Duration::from_secs(25))
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json::<Value>())
        .map(|v| parse_list(&v));
    match fetched {
        Ok(list) if !list.is_empty() => {
            let _ = std::fs::create_dir_all(paths::base());
            if let Ok(bytes) = serde_json::to_vec(&list) {
                let _ = std::fs::write(cache_file(), bytes);
            }
            Ok(list)
        }
        other => {
            if let Err(e) = &other {
                crate::log(format!("fonts: list failed: {e}"));
            }
            // An old list is still a usable list.
            std::fs::read_to_string(cache_file())
                .ok()
                .and_then(|t| serde_json::from_str::<Vec<FontEntry>>(&t).ok())
                .filter(|l| !l.is_empty())
                .ok_or_else(|| anyhow::anyhow!("Couldn't reach the font library. Check your internet connection."))
        }
    }
}

/// The weight to download: regular if the family has it, otherwise the closest.
pub fn pick_weight(weights: &[u32]) -> u32 {
    weights.iter().copied().min_by_key(|w| (*w as i64 - 400).abs()).unwrap_or(400)
}

fn looks_like_a_font(bytes: &[u8]) -> bool {
    bytes.len() > 1024
        && (bytes.starts_with(&[0x00, 0x01, 0x00, 0x00]) || bytes.starts_with(b"OTTO") || bytes.starts_with(b"true"))
}

/// Downloads the font and makes it Roblox's text font.
pub fn apply(id: &str, version_dir: Option<&std::path::Path>) -> anyhow::Result<()> {
    if !valid_id(id) {
        anyhow::bail!("That isn't a font from the library.");
    }
    let entry = list()?.into_iter().find(|f| f.id == id).ok_or_else(|| anyhow::anyhow!("That font is no longer in the library."))?;
    let weight = pick_weight(&entry.weights);
    let url = format!("{FILE_BASE}/{id}@latest/{}-{weight}-normal.ttf", entry.def_subset);
    let http = deployment::client()?;
    let bytes = http
        .get(&url)
        .timeout(Duration::from_secs(40))
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.bytes())
        .map_err(|e| {
            crate::log(format!("fonts: download of {id} failed: {e}"));
            anyhow::anyhow!("Couldn't download {}. Check your internet connection.", entry.family)
        })?;
    if bytes.len() > MAX_FONT_BYTES || !looks_like_a_font(&bytes) {
        anyhow::bail!("The library sent something that isn't a font file for {}.", entry.family);
    }
    let dir = paths::base().join("Fonts");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{id}.ttf"));
    std::fs::write(&file, &bytes)?;
    mods::set_font(Some(&file), version_dir)?;
    mods::set_font_label(&entry.family);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn list_keeps_usable_text_fonts_sorted_by_family() {
        let reply = json!([
            { "id": "zilla-slab", "family": "Zilla Slab", "subsets": ["latin"], "weights": [300, 400], "styles": ["italic", "normal"], "category": "serif" },
            { "id": "abel", "family": "Abel", "subsets": ["latin"], "weights": [400], "styles": ["normal"], "category": "sans-serif" },
            { "id": "material-icons", "family": "Material Icons", "subsets": ["latin"], "weights": [400], "styles": ["normal"], "category": "icons" },
            { "id": "only-italic", "family": "Only Italic", "subsets": ["latin"], "weights": [400], "styles": ["italic"], "category": "serif" },
            { "id": "noto-sans-kr", "family": "Noto Sans KR", "subsets": ["korean"], "weights": [400], "styles": ["normal"], "category": "sans-serif" },
            { "id": "Bad Id!", "family": "Bad", "subsets": ["latin"], "weights": [400], "styles": ["normal"], "category": "serif" }
        ]);
        let list = parse_list(&reply);
        assert_eq!(list.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), vec!["abel", "zilla-slab"]);
        assert_eq!(list[1].category, "serif");
    }

    #[test]
    fn regular_weight_is_preferred_then_the_nearest() {
        assert_eq!(pick_weight(&[300, 400, 700]), 400);
        assert_eq!(pick_weight(&[700, 900]), 700);
        assert_eq!(pick_weight(&[100, 300]), 300);
        assert_eq!(pick_weight(&[]), 400);
    }

    #[test]
    fn ids_and_downloads_are_checked() {
        assert!(valid_id("figtree") && valid_id("noto-sans-2"));
        assert!(!valid_id("../evil") && !valid_id("Figtree") && !valid_id(""));
        assert!(looks_like_a_font(&[&[0u8, 1, 0, 0][..], &[0u8; 2000][..]].concat()));
        assert!(!looks_like_a_font(b"<html>not found</html>"));
    }
}
