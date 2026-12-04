//! Data for Featherstrap's own Home page: live Roblox games, search, recently played and
//! pinned games. Everything comes from Roblox's public web services; nothing here signs
//! in or sends anything about the user.

use crate::{deployment, paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SORTS_URL: &str = "https://apis.roblox.com/explore-api/v1/get-sorts";
const SEARCH_URL: &str = "https://apis.roblox.com/search-api/omni-search";
const GAMES_URL: &str = "https://games.roblox.com/v1/games";
const VOTES_URL: &str = "https://games.roblox.com/v1/games/votes";
const ICONS_URL: &str = "https://thumbnails.roblox.com/v1/games/icons";
const WIDE_URL: &str = "https://thumbnails.roblox.com/v1/games/multiget/thumbnails";
const PLACE_URL: &str = "https://apis.roblox.com/universes/v1/places";
/// Roblox asks for a session id on these calls; it only groups requests, so a fixed
/// anonymous one is used.
const SESSION: &str = "00000000-0000-0000-0000-000000000000";

const GAMES_PER_SORT: usize = 18;
const MAX_SORTS: usize = 6;
const MAX_RECENT: usize = 12;
const CACHE_FOR: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Game {
    pub universe_id: u64,
    pub place_id: u64,
    pub name: String,
    pub playing: Option<u64>,
    pub like_percent: Option<u32>,
    pub icon: Option<String>,
    pub pinned: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameDetail {
    #[serde(flatten)]
    pub game: Game,
    pub description: String,
    pub creator: String,
    pub visits: Option<u64>,
    pub favorites: Option<u64>,
    pub max_players: Option<u64>,
    pub genre: Option<String>,
    pub wide: Option<String>,
    pub updated: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sort {
    pub id: String,
    pub title: String,
    pub games: Vec<Game>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeFeed {
    pub recent: Vec<Game>,
    pub pinned: Vec<Game>,
    pub sorts: Vec<Sort>,
    pub error: Option<String>,
    /// The signed-in Roblox account, if there is one.
    pub account: Option<crate::account::Account>,
    pub friends: Vec<crate::account::Friend>,
    pub favorites: Vec<Game>,
    /// "account" when `recent` is Roblox's own recently played list, else "local".
    pub recent_source: &'static str,
}

impl Default for HomeFeed {
    fn default() -> Self {
        HomeFeed {
            recent: vec![],
            pinned: vec![],
            sorts: vec![],
            error: None,
            account: None,
            friends: vec![],
            favorites: vec![],
            recent_source: "local",
        }
    }
}

// ---------- what is kept on disk ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Played {
    place_id: u64,
    universe_id: u64,
    name: String,
    icon: Option<String>,
    last_played: u64,
    plays: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    pinned: Vec<Game>,
    recent: Vec<Played>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Cache {
    fetched: u64,
    sorts: Vec<Sort>,
}

fn saved_file() -> std::path::PathBuf {
    paths::base().join("home.json")
}
fn cache_file() -> std::path::PathBuf {
    paths::base().join("home_cache.json")
}

fn load<T: Default + for<'a> Deserialize<'a>>(path: &std::path::Path) -> T {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn store<T: Serialize>(path: &std::path::Path, value: &T) {
    let _ = std::fs::create_dir_all(paths::base());
    if let Ok(bytes) = serde_json::to_vec_pretty(value) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Called by the watcher when Roblox's log shows a game being joined.
pub fn record_play(place_id: u64) {
    if place_id == 0 {
        return;
    }
    let mut saved: Saved = load(&saved_file());
    match saved.recent.iter_mut().find(|p| p.place_id == place_id) {
        Some(p) => {
            p.last_played = now();
            p.plays += 1;
        }
        None => saved.recent.push(Played { place_id, last_played: now(), plays: 1, ..Default::default() }),
    }
    saved.recent.sort_by(|a, b| b.last_played.cmp(&a.last_played));
    saved.recent.truncate(MAX_RECENT * 2);
    store(&saved_file(), &saved);
}

// ---------- text ----------

/// Game titles are full of emoji and decorative symbols. The Home page shows the words.
pub fn clean_title(raw: &str) -> String {
    let kept = strip_pictographs(raw, false);
    // Emptied brackets such as "[]" or "()" are what an emoji-only tag leaves behind.
    let mut out = kept.replace("[]", " ").replace("()", " ").replace("[ ]", " ").replace("( )", " ");
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    let out = out.replace("[ ", "[").replace(" ]", "]").replace("( ", "(").replace(" )", ")");
    let out = out.trim().trim_matches(|c: char| c == '|' || c == '-' || c == ':').trim().to_string();
    if out.is_empty() {
        "Untitled game".to_string()
    } else {
        out
    }
}

/// The same for a description: the words and the line breaks stay, the decoration goes.
pub fn clean_description(raw: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in strip_pictographs(raw, true).lines() {
        let mut line = line.trim().to_string();
        while line.contains("  ") {
            line = line.replace("  ", " ");
        }
        // No more than one blank line in a row, and none at the start.
        if line.is_empty() && out.last().map(|p| p.is_empty()).unwrap_or(true) {
            continue;
        }
        out.push(line);
    }
    out.join("\n").trim().to_string()
}

fn strip_pictographs(raw: &str, keep_newlines: bool) -> String {
    raw.chars()
        .filter(|&c| {
            let u = c as u32;
            let pictograph = (0x1F000..=0x1FAFF).contains(&u)   // emoji blocks
                || (0x2600..=0x27BF).contains(&u)                // misc symbols, dingbats
                || (0x2B00..=0x2BFF).contains(&u)                // arrows and stars
                || (0x2190..=0x21FF).contains(&u)                // arrows
                || (0x2300..=0x23FF).contains(&u)                // technical symbols
                || (0x25A0..=0x25FF).contains(&u)                // geometric shapes
                || (0xFE00..=0xFE0F).contains(&u)                // variation selectors
                || (0xE0020..=0xE007F).contains(&u)              // tag characters
                || u == 0x200D || u == 0x20E3 || u == 0x3030 || u == 0x303D || u == 0x00A9 || u == 0x00AE || u == 0x2122;
            !pictograph && (!c.is_control() || (keep_newlines && c == '\n'))
        })
        .collect()
}

fn like_percent(up: Option<u64>, down: Option<u64>) -> Option<u32> {
    let (up, down) = (up?, down.unwrap_or(0));
    let total = up + down;
    (total > 0).then(|| ((up as f64 / total as f64) * 100.0).round() as u32)
}

// ---------- reading Roblox's replies ----------

fn num(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

/// A game entry as it appears in both the discovery and the search replies.
fn game_from_listing(v: &Value) -> Option<Game> {
    let universe_id = num(v, "universeId")?;
    let place_id = num(v, "rootPlaceId")?;
    if universe_id == 0 || place_id == 0 || v.get("isSponsored").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    Some(Game {
        universe_id,
        place_id,
        name: clean_title(v.get("name").and_then(Value::as_str).unwrap_or_default()),
        playing: num(v, "playerCount"),
        like_percent: like_percent(num(v, "totalUpVotes"), num(v, "totalDownVotes")),
        icon: None,
        pinned: false,
    })
}

pub fn parse_sorts(reply: &Value) -> Vec<Sort> {
    let Some(sorts) = reply.get("sorts").and_then(Value::as_array) else { return vec![] };
    sorts
        .iter()
        .filter(|s| s.get("contentType").and_then(Value::as_str) == Some("Games"))
        .filter_map(|s| {
            let games: Vec<Game> = s
                .get("games")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(game_from_listing)
                .take(GAMES_PER_SORT)
                .collect();
            let title = s.get("sortDisplayName").and_then(Value::as_str).unwrap_or_default().trim().to_string();
            (!games.is_empty() && !title.is_empty()).then(|| Sort {
                id: s.get("sortId").and_then(Value::as_str).unwrap_or(&title).to_string(),
                title,
                games,
            })
        })
        .take(MAX_SORTS)
        .collect()
}

pub fn parse_search(reply: &Value) -> Vec<Game> {
    let Some(groups) = reply.get("searchResults").and_then(Value::as_array) else { return vec![] };
    let mut out: Vec<Game> = Vec::new();
    for g in groups.iter().filter(|g| g.get("contentGroupType").and_then(Value::as_str) == Some("Game")) {
        for c in g.get("contents").and_then(Value::as_array).into_iter().flatten() {
            if let Some(game) = game_from_listing(c) {
                if !out.iter().any(|o| o.universe_id == game.universe_id) {
                    out.push(game);
                }
            }
        }
    }
    out.truncate(30);
    out
}

/// targetId → image URL, for thumbnails Roblox has finished making.
pub fn parse_icons(reply: &Value) -> BTreeMap<u64, String> {
    reply
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| d.get("state").and_then(Value::as_str) == Some("Completed"))
        .filter_map(|d| {
            let url = d.get("imageUrl").and_then(Value::as_str)?;
            // Only Roblox's own image host is ever handed to the page.
            url.starts_with("https://") .then_some(())?;
            url.split('/').nth(2).filter(|host| host.ends_with(".rbxcdn.com"))?;
            Some((num(d, "targetId")?, url.to_string()))
        })
        .collect()
}

// ---------- network ----------

fn get(http: &reqwest::blocking::Client, url: &str, query: &[(&str, String)]) -> anyhow::Result<Value> {
    let resp = http.get(url).query(query).timeout(Duration::from_secs(12)).send()?;
    if !resp.status().is_success() {
        anyhow::bail!("{url} answered {}", resp.status());
    }
    Ok(resp.json()?)
}

fn ids(list: &[u64]) -> String {
    list.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

fn fetch_icons(http: &reqwest::blocking::Client, universe_ids: &[u64]) -> BTreeMap<u64, String> {
    let mut out = BTreeMap::new();
    for chunk in universe_ids.chunks(50) {
        let query = [
            ("universeIds", ids(chunk)),
            ("size", "256x256".to_string()),
            ("format", "Png".to_string()),
            ("isCircular", "false".to_string()),
        ];
        match get(http, ICONS_URL, &query) {
            Ok(v) => out.extend(parse_icons(&v)),
            Err(e) => crate::log(format!("home: icons failed: {e}")),
        }
    }
    out
}

fn with_icons(http: &reqwest::blocking::Client, games: &mut [Game]) {
    let mut wanted: Vec<u64> = games.iter().filter(|g| g.icon.is_none()).map(|g| g.universe_id).collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return;
    }
    let icons = fetch_icons(http, &wanted);
    for g in games.iter_mut() {
        if g.icon.is_none() {
            g.icon = icons.get(&g.universe_id).cloned();
        }
    }
}

fn fetch_sorts(http: &reqwest::blocking::Client) -> anyhow::Result<Vec<Sort>> {
    let query = [("sessionId", SESSION.to_string()), ("device", "computer".to_string()), ("country", "all".to_string())];
    let mut sorts = parse_sorts(&get(http, SORTS_URL, &query)?);
    if sorts.is_empty() {
        anyhow::bail!("Roblox sent no game lists");
    }
    let mut all: Vec<Game> = sorts.iter().flat_map(|s| s.games.clone()).collect();
    with_icons(http, &mut all);
    let icons: BTreeMap<u64, Option<String>> = all.into_iter().map(|g| (g.universe_id, g.icon)).collect();
    for s in &mut sorts {
        for g in &mut s.games {
            g.icon = icons.get(&g.universe_id).cloned().flatten();
        }
    }
    Ok(sorts)
}

/// Live name and player count for a set of games (one request).
fn fetch_details(http: &reqwest::blocking::Client, universe_ids: &[u64]) -> BTreeMap<u64, Value> {
    if universe_ids.is_empty() {
        return BTreeMap::new();
    }
    match get(http, GAMES_URL, &[("universeIds", ids(universe_ids))]) {
        Ok(v) => v
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| Some((num(d, "id")?, d.clone())))
            .collect(),
        Err(e) => {
            crate::log(format!("home: game details failed: {e}"));
            BTreeMap::new()
        }
    }
}

fn mark_pinned(games: &mut [Game], pinned: &[Game]) {
    for g in games {
        g.pinned = pinned.iter().any(|p| p.universe_id == g.universe_id);
    }
}

/// Fills in what is not known yet about recently played places (their game and its name).
fn resolve_recent(http: &reqwest::blocking::Client, saved: &mut Saved) {
    let mut changed = false;
    for p in saved.recent.iter_mut().filter(|p| p.universe_id == 0).take(MAX_RECENT) {
        if let Ok(v) = get(http, &format!("{PLACE_URL}/{}/universe", p.place_id), &[]) {
            if let Some(id) = num(&v, "universeId") {
                p.universe_id = id;
                changed = true;
            }
        }
    }
    let unnamed: Vec<u64> = saved.recent.iter().filter(|p| p.universe_id != 0 && p.name.is_empty()).map(|p| p.universe_id).collect();
    if !unnamed.is_empty() {
        let details = fetch_details(http, &unnamed);
        for p in saved.recent.iter_mut() {
            if let Some(d) = details.get(&p.universe_id) {
                p.name = clean_title(d.get("name").and_then(Value::as_str).unwrap_or_default());
                changed = true;
            }
        }
    }
    if changed {
        store(&saved_file(), saved);
    }
}

fn recent_games(saved: &Saved) -> Vec<Game> {
    let mut out: Vec<Game> = Vec::new();
    for p in &saved.recent {
        // One card per game, even if several of its places were visited.
        if p.universe_id == 0 || p.name.is_empty() || out.iter().any(|g| g.universe_id == p.universe_id) {
            continue;
        }
        out.push(Game {
            universe_id: p.universe_id,
            place_id: p.place_id,
            name: p.name.clone(),
            icon: p.icon.clone(),
            ..Default::default()
        });
        if out.len() == MAX_RECENT {
            break;
        }
    }
    out
}

/// Adds live player counts and icons to the user's own lists.
fn freshen(http: &reqwest::blocking::Client, games: &mut [Game]) {
    let wanted: Vec<u64> = games.iter().map(|g| g.universe_id).collect();
    let details = fetch_details(http, &wanted);
    for g in games.iter_mut() {
        if let Some(d) = details.get(&g.universe_id) {
            g.playing = num(d, "playing");
            if let Some(root) = num(d, "rootPlaceId") {
                g.place_id = root;
            }
        }
    }
    with_icons(http, games);
}

/// `cookie` is the Roblox session, when the user has signed in. A cookie Roblox no
/// longer accepts simply yields a signed-out feed.
pub fn feed(refresh: bool, cookie: Option<&str>) -> HomeFeed {
    let mut saved: Saved = load(&saved_file());
    let mut out = HomeFeed::default();
    let http = match deployment::client() {
        Ok(h) => h,
        Err(e) => {
            out.error = Some(format!("Couldn't start a connection ({e})."));
            out.pinned = saved.pinned.clone();
            out.recent = recent_games(&saved);
            return out;
        }
    };

    let cache: Cache = load(&cache_file());
    let fresh = !refresh && !cache.sorts.is_empty() && now().saturating_sub(cache.fetched) < CACHE_FOR.as_secs();
    if fresh {
        out.sorts = cache.sorts;
    } else {
        match fetch_sorts(&http) {
            Ok(sorts) => {
                store(&cache_file(), &Cache { fetched: now(), sorts: sorts.clone() });
                out.sorts = sorts;
            }
            Err(e) => {
                crate::log(format!("home: feed failed: {e:#}"));
                out.error = Some("Couldn't reach Roblox for the game lists. Check your internet connection.".to_string());
                // An old list is better than an empty page.
                out.sorts = cache.sorts;
            }
        }
    }

    if out.error.is_none() {
        resolve_recent(&http, &mut saved);
    }
    out.recent = recent_games(&saved);
    out.pinned = saved.pinned.clone();
    if out.error.is_none() {
        freshen(&http, &mut out.recent);
        freshen(&http, &mut out.pinned);
        // Remember icons so the lists still have pictures when offline.
        let mut changed = false;
        for g in &out.recent {
            if let Some(p) = saved.recent.iter_mut().find(|p| p.universe_id == g.universe_id) {
                if p.icon != g.icon && g.icon.is_some() {
                    p.icon = g.icon.clone();
                    changed = true;
                }
            }
        }
        for g in &out.pinned {
            if let Some(p) = saved.pinned.iter_mut().find(|p| p.universe_id == g.universe_id) {
                if p.icon != g.icon && g.icon.is_some() {
                    p.icon = g.icon.clone();
                    changed = true;
                }
            }
        }
        if changed {
            store(&saved_file(), &saved);
        }
    }

    if let (None, Some(cookie)) = (&out.error, cookie) {
        match crate::account::whoami(&http, cookie) {
            Ok(account) => {
                out.friends = crate::account::friends(&http, cookie, account.user_id);
                out.favorites = crate::account::favorites(&http, cookie, account.user_id);
                freshen(&http, &mut out.favorites);
                if let Some(mut played) = crate::account::recently_played(&http, cookie) {
                    with_icons(&http, &mut played);
                    out.recent = played;
                    out.recent_source = "account";
                }
                out.account = Some(account);
            }
            Err(e) => crate::log(format!("home: not signed in ({e})")),
        }
    }

    let pinned = saved.pinned.clone();
    mark_pinned(&mut out.recent, &pinned);
    mark_pinned(&mut out.pinned, &pinned);
    mark_pinned(&mut out.favorites, &pinned);
    for s in &mut out.sorts {
        mark_pinned(&mut s.games, &pinned);
    }
    out
}

pub fn search(query: &str) -> anyhow::Result<Vec<Game>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(vec![]);
    }
    let http = deployment::client()?;
    let q = [
        ("searchQuery", query.chars().take(100).collect::<String>()),
        ("sessionId", SESSION.to_string()),
        ("pageType", "all".to_string()),
    ];
    let reply = get(&http, SEARCH_URL, &q).map_err(|e| {
        crate::log(format!("home: search failed: {e:#}"));
        anyhow::anyhow!("Couldn't reach Roblox to search. Check your internet connection.")
    })?;
    let mut games = parse_search(&reply);
    with_icons(&http, &mut games);
    let saved: Saved = load(&saved_file());
    mark_pinned(&mut games, &saved.pinned);
    Ok(games)
}

pub fn game(universe_id: u64) -> anyhow::Result<GameDetail> {
    let http = deployment::client()?;
    let details = fetch_details(&http, &[universe_id]);
    let d = details.get(&universe_id).ok_or_else(|| anyhow::anyhow!("Couldn't load that game from Roblox."))?;
    let text = |k: &str| d.get(k).and_then(Value::as_str).map(str::to_string);
    let votes = get(&http, VOTES_URL, &[("universeIds", universe_id.to_string())]).ok();
    let vote = |k: &str| votes.as_ref().and_then(|v| v.get("data")?.as_array()?.first()?.get(k)?.as_u64());
    let wide = get(
        &http,
        WIDE_URL,
        &[
            ("universeIds", universe_id.to_string()),
            ("countPerUniverse", "1".to_string()),
            ("size", "768x432".to_string()),
            ("format", "Png".to_string()),
        ],
    )
    .ok()
    .and_then(|v| {
        let thumbs = v.get("data")?.as_array()?.first()?.get("thumbnails")?.clone();
        parse_icons(&serde_json::json!({ "data": thumbs })).into_values().next()
    });
    let saved: Saved = load(&saved_file());
    let mut game = Game {
        universe_id,
        place_id: num(d, "rootPlaceId").unwrap_or(0),
        name: clean_title(&text("name").unwrap_or_default()),
        playing: num(d, "playing"),
        like_percent: like_percent(vote("upVotes"), vote("downVotes")),
        icon: None,
        pinned: saved.pinned.iter().any(|p| p.universe_id == universe_id),
    };
    with_icons(&http, std::slice::from_mut(&mut game));
    let genre = text("genre").filter(|g| !g.is_empty() && g != "All");
    Ok(GameDetail {
        game,
        description: clean_description(&text("description").unwrap_or_default()),
        creator: d.get("creator").and_then(|c| c.get("name")).and_then(Value::as_str).unwrap_or_default().to_string(),
        visits: num(d, "visits"),
        favorites: num(d, "favoritedCount"),
        max_players: num(d, "maxPlayers"),
        genre,
        wide,
        updated: text("updated"),
    })
}

pub fn pin(mut game: Game, pinned: bool) -> Vec<Game> {
    let mut saved: Saved = load(&saved_file());
    saved.pinned.retain(|p| p.universe_id != game.universe_id);
    if pinned && game.universe_id != 0 && game.place_id != 0 {
        game.name = clean_title(&game.name);
        game.playing = None;
        game.like_percent = None;
        game.pinned = true;
        // Only Roblox's image host is kept as an icon.
        game.icon = game.icon.filter(|u| u.starts_with("https://") && u.split('/').nth(2).is_some_and(|h| h.ends_with(".rbxcdn.com")));
        saved.pinned.insert(0, game);
        saved.pinned.truncate(48);
    }
    store(&saved_file(), &saved);
    let mut out = saved.pinned.clone();
    mark_pinned(&mut out, &saved.pinned);
    out
}

pub fn forget(universe_id: u64) -> Vec<Game> {
    let mut saved: Saved = load(&saved_file());
    saved.recent.retain(|p| p.universe_id != universe_id);
    store(&saved_file(), &saved);
    let mut out = recent_games(&saved);
    mark_pinned(&mut out, &saved.pinned);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles_lose_their_emoji_but_keep_their_words() {
        assert_eq!(clean_title("[\u{1F983}Cornucopia] BedWars"), "[Cornucopia] BedWars");
        assert_eq!(clean_title("\u{1F525}\u{1F525} Blox Fruits \u{2694}\u{FE0F}"), "Blox Fruits");
        assert_eq!(clean_title("[\u{2B50}] Pet Sim 99!"), "Pet Sim 99!");
        assert_eq!(clean_title("Caf\u{e9} Tycoon \u{2615}"), "Caf\u{e9} Tycoon");
        assert_eq!(clean_title("\u{1F3AE}\u{1F3AE}"), "Untitled game");
        assert_eq!(clean_title("[DAY 3 \u{1F384}] Adopt Me!"), "[DAY 3] Adopt Me!");
        assert_eq!(
            clean_description("\u{1F525}\u{1F525} Updates every FRIDAY \u{1F525}\r\n\r\n\r\n\u{1F3AE} Dive in!\n  [Shift]: Sprint "),
            "Updates every FRIDAY\n\nDive in!\n[Shift]: Sprint"
        );
        assert_eq!(clean_title("\u{4e2d}\u{6587}\u{6e38}\u{620f}"), "\u{4e2d}\u{6587}\u{6e38}\u{620f}");
    }

    #[test]
    fn like_share_is_rounded_and_absent_without_votes() {
        assert_eq!(like_percent(Some(15561), Some(4235)), Some(79));
        assert_eq!(like_percent(Some(0), Some(0)), None);
        assert_eq!(like_percent(None, Some(3)), None);
    }

    #[test]
    fn reads_the_discovery_reply() {
        let reply = json!({ "sorts": [
            { "contentType": "Filters", "sortDisplayName": "", "sortId": "filters_v5" },
            { "contentType": "Games", "sortDisplayName": "Top Trending", "sortId": "top-trending", "games": [
                { "universeId": 10777355901u64, "rootPlaceId": 101616003958148u64, "name": "One Block \u{1F47B} Horrors", "playerCount": 49148, "totalUpVotes": 15561, "totalDownVotes": 4235, "isSponsored": false },
                { "universeId": 5, "rootPlaceId": 6, "name": "An ad", "isSponsored": true },
                { "universeId": 0, "rootPlaceId": 6, "name": "Broken" }
            ]},
            { "contentType": "Games", "sortDisplayName": "Empty", "sortId": "e", "games": [] }
        ]});
        let sorts = parse_sorts(&reply);
        assert_eq!(sorts.len(), 1);
        assert_eq!(sorts[0].title, "Top Trending");
        assert_eq!(sorts[0].games.len(), 1);
        let g = &sorts[0].games[0];
        assert_eq!((g.universe_id, g.place_id, g.playing, g.like_percent), (10777355901, 101616003958148, Some(49148), Some(79)));
        assert_eq!(g.name, "One Block Horrors");
    }

    #[test]
    fn reads_search_and_icons_and_refuses_foreign_image_hosts() {
        let reply = json!({ "searchResults": [
            { "contentGroupType": "Game", "contents": [ { "universeId": 2619619496u64, "rootPlaceId": 6872265039u64, "name": "BedWars", "playerCount": 12 } ] },
            { "contentGroupType": "Game", "contents": [ { "universeId": 2619619496u64, "rootPlaceId": 6872265039u64, "name": "BedWars again" } ] },
            { "contentGroupType": "User", "contents": [ { "universeId": 1, "rootPlaceId": 2, "name": "not a game" } ] }
        ]});
        let found = parse_search(&reply);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].place_id, 6872265039);

        let icons = parse_icons(&json!({ "data": [
            { "targetId": 1, "state": "Completed", "imageUrl": "https://tr.rbxcdn.com/abc/256/256/Image/Png/noFilter" },
            { "targetId": 2, "state": "Pending", "imageUrl": "https://tr.rbxcdn.com/x" },
            { "targetId": 3, "state": "Completed", "imageUrl": "https://evil.example/x.png" },
            { "targetId": 4, "state": "Completed", "imageUrl": "http://tr.rbxcdn.com/insecure" }
        ]}));
        assert_eq!(icons.len(), 1);
        assert!(icons[&1].starts_with("https://tr.rbxcdn.com/"));
    }

    #[test]
    fn detail_serialises_flat_and_camel_case() {
        let d = GameDetail { game: Game { universe_id: 7, place_id: 8, name: "X".into(), ..Default::default() }, max_players: Some(16), ..Default::default() };
        let s = serde_json::to_string(&d).unwrap();
        assert!(s.contains("\"universeId\":7") && s.contains("\"placeId\":8") && s.contains("\"maxPlayers\":16") && s.contains("\"likePercent\":null"));
    }
}
