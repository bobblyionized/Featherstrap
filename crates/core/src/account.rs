//! The signed-in parts of Home: who you are, your friends, your favorites and Roblox's
//! own "recently played" list.
//!
//! The session cookie comes from Roblox's sign-in page in the app's own web view. Here it
//! is only ever attached to requests for https://*.roblox.com, kept in memory by the
//! caller, and never written to disk or to the log by this code.

use crate::home::{clean_title, parse_icons, Game};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const COOKIE_NAME: &str = ".ROBLOSECURITY";

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub user_id: u64,
    pub name: String,
    pub display_name: String,
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Friend {
    pub user_id: u64,
    pub name: String,
    pub display_name: String,
    pub avatar: Option<String>,
    /// "offline" | "online" | "in-game" | "in-studio"
    pub status: String,
    pub location: Option<String>,
    pub place_id: Option<u64>,
    pub server_id: Option<String>,
}

/// The cookie value must be plain token characters before it goes into a header.
pub fn valid_cookie(value: &str) -> bool {
    value.len() > 40 && value.len() < 4096 && value.chars().all(|c| c.is_ascii_graphic() && c != ';' && c != ',' && c != '"')
}

fn allowed(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .map(|host| host.ends_with(".roblox.com"))
        .unwrap_or(false)
}

fn num(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

fn get(http: &reqwest::blocking::Client, cookie: &str, url: &str, query: &[(&str, String)]) -> anyhow::Result<Value> {
    anyhow::ensure!(allowed(url), "refusing to send the session to {url}");
    let resp = http
        .get(url)
        .query(query)
        .header("Cookie", format!("{COOKIE_NAME}={cookie}"))
        .timeout(Duration::from_secs(12))
        .send()?;
    anyhow::ensure!(resp.status().is_success(), "{url} answered {}", resp.status());
    Ok(resp.json()?)
}

/// POST with Roblox's anti-forgery handshake: the first try is refused with a token in a
/// header, and the retry carries it.
fn post(http: &reqwest::blocking::Client, cookie: &str, url: &str, body: &Value) -> anyhow::Result<Value> {
    anyhow::ensure!(allowed(url), "refusing to send the session to {url}");
    let send = |token: Option<&str>| {
        let mut req = http
            .post(url)
            .header("Cookie", format!("{COOKIE_NAME}={cookie}"))
            .json(body)
            .timeout(Duration::from_secs(12));
        if let Some(t) = token {
            req = req.header("x-csrf-token", t);
        }
        req.send()
    };
    let mut resp = send(None)?;
    if resp.status().as_u16() == 403 {
        if let Some(token) = resp.headers().get("x-csrf-token").and_then(|v| v.to_str().ok()).map(str::to_string) {
            resp = send(Some(&token))?;
        }
    }
    anyhow::ensure!(resp.status().is_success(), "{url} answered {}", resp.status());
    Ok(resp.json()?)
}

fn headshots(http: &reqwest::blocking::Client, user_ids: &[u64]) -> BTreeMap<u64, String> {
    let mut out = BTreeMap::new();
    for chunk in user_ids.chunks(50) {
        let ids = chunk.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        let reply = http
            .get("https://thumbnails.roblox.com/v1/users/avatar-headshot")
            .query(&[("userIds", ids.as_str()), ("size", "150x150"), ("format", "Png"), ("isCircular", "false")])
            .timeout(Duration::from_secs(12))
            .send()
            .and_then(|r| r.json::<Value>());
        if let Ok(v) = reply {
            out.extend(parse_icons(&v));
        }
    }
    out
}

/// Who the cookie belongs to. An error here means "not signed in (any more)".
pub fn whoami(http: &reqwest::blocking::Client, cookie: &str) -> anyhow::Result<Account> {
    anyhow::ensure!(valid_cookie(cookie), "no session");
    let v = get(http, cookie, "https://users.roblox.com/v1/users/authenticated", &[])?;
    let user_id = num(&v, "id").ok_or_else(|| anyhow::anyhow!("no user id"))?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let avatar = headshots(http, &[user_id]).remove(&user_id);
    Ok(Account { user_id, name: text("name"), display_name: text("displayName"), avatar })
}

// ---------- friends ----------

/// Ids from either shape Roblox has used for the friends list.
pub fn parse_friend_ids(reply: &Value) -> Vec<u64> {
    reply
        .get("data")
        .or_else(|| reply.get("PageItems"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| num(f, "id"))
        .collect()
}

pub fn parse_names(reply: &Value) -> BTreeMap<u64, (String, String)> {
    reply
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|u| {
            let text = |k: &str| u.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            Some((num(u, "id")?, (text("name"), text("displayName"))))
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presence {
    pub status: &'static str,
    pub location: Option<String>,
    pub place_id: Option<u64>,
    pub server_id: Option<String>,
}

fn server_id_ok(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

pub fn parse_presence(reply: &Value) -> BTreeMap<u64, Presence> {
    reply
        .get("userPresences")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let status = match num(p, "userPresenceType")? {
                1 => "online",
                2 => "in-game",
                3 => "in-studio",
                _ => "offline",
            };
            let location = p
                .get("lastLocation")
                .and_then(Value::as_str)
                .map(clean_title)
                .filter(|l| !l.is_empty() && l != "Untitled game" && l != "Website");
            let in_game = status == "in-game";
            Some((
                num(p, "userId")?,
                Presence {
                    status,
                    location: location.filter(|_| status != "offline"),
                    place_id: num(p, "rootPlaceId").or_else(|| num(p, "placeId")).filter(|_| in_game),
                    server_id: p.get("gameId").and_then(Value::as_str).filter(|g| in_game && server_id_ok(g)).map(str::to_string),
                },
            ))
        })
        .collect()
}

fn rank(status: &str) -> u8 {
    match status {
        "in-game" => 0,
        "in-studio" => 1,
        "online" => 2,
        _ => 3,
    }
}

pub fn friends(http: &reqwest::blocking::Client, cookie: &str, user_id: u64) -> Vec<Friend> {
    let base = format!("https://friends.roblox.com/v1/users/{user_id}/friends");
    let mut ids = get(http, cookie, &base, &[]).map(|v| parse_friend_ids(&v)).unwrap_or_default();
    if ids.is_empty() {
        ids = get(http, cookie, &format!("{base}/find"), &[("limit", "50".to_string())]).map(|v| parse_friend_ids(&v)).unwrap_or_default();
    }
    ids.truncate(200);
    if ids.is_empty() {
        return vec![];
    }
    let mut names = BTreeMap::new();
    let mut presence = BTreeMap::new();
    for chunk in ids.chunks(100) {
        if let Ok(v) = post(http, cookie, "https://users.roblox.com/v1/users", &json!({ "userIds": chunk, "excludeBannedUsers": true })) {
            names.extend(parse_names(&v));
        }
        match post(http, cookie, "https://presence.roblox.com/v1/presence/users", &json!({ "userIds": chunk })) {
            Ok(v) => presence.extend(parse_presence(&v)),
            Err(e) => crate::log(format!("account: presence failed: {e}")),
        }
    }
    let mut out: Vec<Friend> = ids
        .iter()
        .filter_map(|id| {
            let (name, display_name) = names.get(id)?.clone();
            let p = presence.get(id).cloned().unwrap_or_default();
            Some(Friend {
                user_id: *id,
                display_name: if display_name.is_empty() { name.clone() } else { display_name },
                name,
                avatar: None,
                status: if p.status.is_empty() { "offline".to_string() } else { p.status.to_string() },
                location: p.location,
                place_id: p.place_id,
                server_id: p.server_id,
            })
        })
        .collect();
    out.sort_by(|a, b| rank(&a.status).cmp(&rank(&b.status)).then(a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())));
    // Pictures only for the ones that will be seen first.
    out.truncate(60);
    let pics = headshots(http, &out.iter().map(|f| f.user_id).collect::<Vec<_>>());
    for f in &mut out {
        f.avatar = pics.get(&f.user_id).cloned();
    }
    out
}

// ---------- favorites and recently played ----------

pub fn parse_favorites(reply: &Value) -> Vec<Game> {
    reply
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some(Game {
                universe_id: num(g, "id")?,
                place_id: num(g.get("rootPlace")?, "id")?,
                name: clean_title(g.get("name").and_then(Value::as_str).unwrap_or_default()),
                ..Default::default()
            })
        })
        .collect()
}

pub fn favorites(http: &reqwest::blocking::Client, cookie: &str, user_id: u64) -> Vec<Game> {
    let url = format!("https://games.roblox.com/v2/users/{user_id}/favorite/games");
    match get(http, cookie, &url, &[("limit", "50".to_string()), ("sortOrder", "Desc".to_string())]) {
        Ok(v) => parse_favorites(&v),
        Err(e) => {
            crate::log(format!("account: favorites failed: {e}"));
            vec![]
        }
    }
}

/// Roblox's home recommendations for the account. One of its rows is "Continue": the
/// games the account played most recently, on any device.
pub fn parse_continue(reply: &Value) -> Vec<Game> {
    let meta = reply.get("contentMetadata").and_then(|m| m.get("Game"));
    let sorts = reply.get("sorts").and_then(Value::as_array);
    let row = sorts.into_iter().flatten().find(|s| {
        let topic = s.get("topic").and_then(Value::as_str).unwrap_or_default().to_lowercase();
        num(s, "topicId") == Some(100_000_003) || topic.contains("continue") || topic.contains("recently")
    });
    let Some(row) = row else { return vec![] };
    row.get("recommendationList")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r.get("contentType").and_then(Value::as_str).map(|t| t == "Game").unwrap_or(true))
        .filter_map(|r| {
            let universe_id = num(r, "contentId")?;
            let info = meta.and_then(|m| m.get(universe_id.to_string()))?;
            let up = num(info, "totalUpVotes");
            let down = num(info, "totalDownVotes");
            Some(Game {
                universe_id,
                place_id: num(info, "rootPlaceId")?,
                name: clean_title(info.get("name").and_then(Value::as_str).unwrap_or_default()),
                playing: num(info, "playerCount"),
                like_percent: up.zip(down).filter(|(u, d)| u + d > 0).map(|(u, d)| ((u as f64 / (u + d) as f64) * 100.0).round() as u32),
                ..Default::default()
            })
        })
        .take(18)
        .collect()
}

/// None when Roblox's reply could not be used, so the caller can fall back to the games
/// launched through Featherstrap.
pub fn recently_played(http: &reqwest::blocking::Client, cookie: &str) -> Option<Vec<Game>> {
    let body = json!({ "pageType": "Home", "sessionId": "00000000-0000-0000-0000-000000000000" });
    match post(http, cookie, "https://apis.roblox.com/discovery-api/omni-recommendation", &body) {
        Ok(v) => Some(parse_continue(&v)).filter(|g| !g.is_empty()),
        Err(e) => {
            crate::log(format!("account: recently played failed: {e}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_only_goes_to_roblox_over_https() {
        assert!(allowed("https://users.roblox.com/v1/users/authenticated"));
        assert!(allowed("https://apis.roblox.com/x"));
        assert!(!allowed("http://users.roblox.com/v1"));
        assert!(!allowed("https://roblox.com.evil.example/v1"));
        assert!(!allowed("https://evilroblox.com/v1"));
        assert!(!allowed("https://cdn.jsdelivr.net/x"));
        assert!(valid_cookie(&"A".repeat(200)));
        assert!(!valid_cookie("short") && !valid_cookie(&format!("{};x=1", "A".repeat(60))) && !valid_cookie(&format!("{}\r\nX: y", "A".repeat(60))));
    }

    #[test]
    fn reads_friend_ids_names_and_presence() {
        assert_eq!(parse_friend_ids(&json!({ "data": [{ "id": 5, "name": "" }, { "id": 9 }] })), vec![5, 9]);
        assert_eq!(parse_friend_ids(&json!({ "PageItems": [{ "id": 7, "hasVerifiedBadge": false }] })), vec![7]);
        let names = parse_names(&json!({ "data": [{ "id": 5, "name": "bob", "displayName": "Bob" }] }));
        assert_eq!(names[&5], ("bob".to_string(), "Bob".to_string()));

        let p = parse_presence(&json!({ "userPresences": [
            { "userPresenceType": 2, "lastLocation": "\u{1F525} BedWars", "placeId": 111, "rootPlaceId": 6872265039u64, "gameId": "0a1b2c3d-0000-4000-8000-00000000abcd", "userId": 5 },
            { "userPresenceType": 2, "lastLocation": "Secret", "placeId": null, "rootPlaceId": null, "gameId": null, "userId": 6 },
            { "userPresenceType": 1, "lastLocation": "Website", "placeId": null, "gameId": null, "userId": 7 },
            { "userPresenceType": 0, "lastLocation": "Website", "placeId": 3, "gameId": "x", "userId": 8 }
        ]}));
        assert_eq!(p[&5], Presence { status: "in-game", location: Some("BedWars".into()), place_id: Some(6872265039), server_id: Some("0a1b2c3d-0000-4000-8000-00000000abcd".into()) });
        assert_eq!((p[&6].status, p[&6].place_id, p[&6].server_id.clone()), ("in-game", None, None));
        assert_eq!((p[&7].status, p[&7].location.clone()), ("online", None));
        assert_eq!((p[&8].status, p[&8].place_id, p[&8].server_id.clone()), ("offline", None, None));
    }

    #[test]
    fn reads_favorites_and_the_continue_row() {
        let fav = parse_favorites(&json!({ "data": [
            { "id": 10766456501u64, "name": "The Hunt \u{2B50}", "rootPlace": { "id": 74205509034203u64, "type": "Place" } },
            { "id": 2, "name": "No place" }
        ]}));
        assert_eq!(fav.len(), 1);
        assert_eq!((fav[0].universe_id, fav[0].place_id, fav[0].name.as_str()), (10766456501, 74205509034203, "The Hunt"));

        let reply = json!({
            "sorts": [
                { "topic": "Recommended For You", "topicId": 100000000, "recommendationList": [{ "contentType": "Game", "contentId": 1 }] },
                { "topic": "Continue", "topicId": 100000003, "recommendationList": [
                    { "contentType": "Game", "contentId": 2619619496u64 },
                    { "contentType": "Game", "contentId": 404 }
                ]}
            ],
            "contentMetadata": { "Game": {
                "2619619496": { "name": "BedWars", "rootPlaceId": 6872265039u64, "playerCount": 19000, "totalUpVotes": 82, "totalDownVotes": 18 },
                "1": { "name": "Other", "rootPlaceId": 2 }
            }}
        });
        let cont = parse_continue(&reply);
        assert_eq!(cont.len(), 1);
        assert_eq!((cont[0].place_id, cont[0].playing, cont[0].like_percent), (6872265039, Some(19000), Some(82)));
        assert!(parse_continue(&json!({ "sorts": [] })).is_empty());
    }
}
