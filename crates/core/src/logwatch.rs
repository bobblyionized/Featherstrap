//! Reads what Roblox writes to its own log file to know when a game is joined or left.
//! This is the same source Bloxstrap uses for Discord status; nothing is read from the
//! Roblox process itself.

use crate::paths;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Joining { job_id: String, place_id: u64, address: String },
    Joined,
    Left,
    Teleporting,
    /// Roblox refused a flag from ClientAppSettings.json.
    FlagDenied(String),
}

fn after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    line.find(marker).map(|i| &line[i + marker.len()..])
}

pub fn parse_line(line: &str) -> Option<Event> {
    if let Some(rest) = after(line, "[FLog::Output] ! Joining game '") {
        // ! Joining game '<job id>' place <place id> at <address>
        let (job_id, rest) = rest.split_once('\'')?;
        let rest = rest.trim_start().strip_prefix("place ")?;
        let (place, rest) = rest.split_once(' ')?;
        let address = rest.trim_start().strip_prefix("at ")?.trim();
        if job_id.len() != 36 {
            return None;
        }
        return Some(Event::Joining { job_id: job_id.to_string(), place_id: place.parse().ok()?, address: address.to_string() });
    }
    if let Some(rest) = after(line, "Denied local configuration for: ") {
        let name = rest.trim();
        return crate::flags::valid_flag_name(name).then(|| Event::FlagDenied(name.to_string()));
    }
    if line.contains("[FLog::Network] Replicator created:") {
        return Some(Event::Joined);
    }
    if line.contains("[FLog::Network] Time to disconnect replication data:")
        || line.contains("[FLog::SingleSurfaceApp] leaveUGCGameInternal")
    {
        return Some(Event::Left);
    }
    if line.contains("[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl") {
        return Some(Event::Teleporting);
    }
    None
}

/// The newest Player log created at or after `since` (crash handler logs excluded).
pub fn newest_player_log(since: SystemTime) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(paths::roblox_logs()).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.contains("Player") || name.contains("CrashHandler") || !name.ends_with(".log") {
            continue;
        }
        let Ok(created) = e.metadata().and_then(|m| m.created()) else { continue };
        if created >= since && best.as_ref().map(|(t, _)| created > *t).unwrap_or(true) {
            best = Some((created, e.path()));
        }
    }
    best.map(|(_, p)| p)
}

/// Incremental reader: each `poll` returns the events in whatever was appended since.
pub struct Tail {
    path: PathBuf,
    pos: u64,
    carry: String,
}

impl Tail {
    pub fn new(path: PathBuf) -> Tail {
        Tail { path, pos: 0, carry: String::new() }
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let Ok(mut f) = std::fs::File::open(&self.path) else { return events };
        if f.seek(SeekFrom::Start(self.pos)).is_err() {
            return events;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return events;
        }
        self.pos += buf.len() as u64;
        self.carry.push_str(&String::from_utf8_lossy(&buf));
        while let Some(i) = self.carry.find('\n') {
            let line: String = self.carry.drain(..=i).collect();
            if let Some(ev) = parse_line(line.trim_end()) {
                events.push(ev);
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_lines_roblox_writes() {
        let l = "2026-12-03T01:09:20.123Z,8.123,1a2b,6 [FLog::Output] ! Joining game 'a1b2c3d4-e5f6-7890-abcd-ef1234567890' place 1818 at 10.20.30.40";
        assert_eq!(
            parse_line(l),
            Some(Event::Joining {
                job_id: "a1b2c3d4-e5f6-7890-abcd-ef1234567890".into(),
                place_id: 1818,
                address: "10.20.30.40".into()
            })
        );
        assert_eq!(parse_line("x [FLog::Network] Replicator created: 0x1"), Some(Event::Joined));
        assert_eq!(parse_line("x [FLog::SingleSurfaceApp] leaveUGCGameInternal"), Some(Event::Left));
        assert_eq!(parse_line("x [FLog::Network] Time to disconnect replication data: 0.1"), Some(Event::Left));
        assert_eq!(parse_line("x [FLog::Output] hello"), None);
        assert_eq!(
            parse_line("2026-12-03T21:16:50.464Z,0.46,5cec,6,Warning [FLog::FlagFetchingStarterModule] Denied local configuration for: DFIntTaskSchedulerTargetFps"),
            Some(Event::FlagDenied("DFIntTaskSchedulerTargetFps".into()))
        );
        assert_eq!(parse_line("x [FLog::Output] ! Joining game 'short' place 1 at 1.1.1.1"), None);
    }

    #[test]
    fn tail_reads_only_new_complete_lines() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("log.log");
        let mut f = std::fs::File::create(&p).unwrap();
        let mut t = Tail::new(p.clone());
        write!(f, "a [FLog::Network] Replicator created: 1\nb [FLog::SingleSurfaceApp] leaveUGC").unwrap();
        f.flush().unwrap();
        assert_eq!(t.poll(), vec![Event::Joined]);
        writeln!(f, "GameInternal").unwrap();
        f.flush().unwrap();
        assert_eq!(t.poll(), vec![Event::Left]);
        assert!(t.poll().is_empty());
    }
}
