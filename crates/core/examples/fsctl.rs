//! Developer tool for exercising fs-core from a terminal.
//!   fsctl check | prepare | pc | modes | usage | power | flags

use fs_core::config::Config;

fn main() -> anyhow::Result<()> {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let config = Config::load();
    match cmd.as_str() {
        "check" => println!("{}", serde_json::to_string_pretty(&fs_core::bootstrap::check_update(&config))?),
        "prepare" => {
            let p = fs_core::bootstrap::prepare(&config, None, &|p| {
                println!("{:<12} {:>5}  {}", p.stage, p.fraction.map(|f| format!("{:.0}%", f * 100.0)).unwrap_or_default(), p.message)
            })?;
            println!("ready: {} at {}", p.version, p.version_dir.display());
        }
        "pc" => println!("{}", serde_json::to_string_pretty(&fs_core::pcinfo::read())?),
        "modes" => println!("{}", serde_json::to_string(&fs_core::session::display_modes())?),
        "usage" => {
            for a in fs_core::process::usage().iter().take(15) {
                println!("{:>6} MB  x{:<3} {}", a.memory_mb, a.count, a.name);
            }
        }
        "power" => println!("{:?}", fs_core::session::current_power_overlay()),
        "flags" => {
            let (f, ignored) = fs_core::flags::effective(&config, &fs_core::flags::allowlist());
            println!("{}\nignored: {:?}", serde_json::to_string_pretty(&f)?, ignored);
        }
        // Starts the installed client (optionally with a roblox:// URI) and prints its pid.
        "launch" => {
            let v = fs_core::installer::installed_version().ok_or_else(|| anyhow::anyhow!("not installed"))?;
            let hold = config.multi_instance.then(fs_core::multi::hold);
            let pid = fs_core::launch::spawn(&fs_core::installer::version_dir(&v), std::env::args().nth(2).as_deref(), true)?;
            println!("{pid}");
            if hold.is_some() {
                // Keep the names held for as long as this tool runs.
                std::thread::sleep(std::time::Duration::from_secs(600));
            }
        }
        // Applies the session tuning for N seconds, then restores it.
        "session" => {
            let secs: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let v = fs_core::installer::installed_version().ok_or_else(|| anyhow::anyhow!("not installed"))?;
            let exe = fs_core::installer::version_dir(&v).join(fs_core::installer::PLAYER_EXE);
            let s = fs_core::session::Session::begin(&config, &exe);
            println!("applied {} change(s); power now {:?}", s.change_count(), fs_core::session::current_power_overlay());
            println!("{}", std::fs::read_to_string(fs_core::paths::restore_file()).unwrap_or_default());
            std::thread::sleep(std::time::Duration::from_secs(secs));
            s.end();
            println!("restored; power now {:?}; journal exists: {}", fs_core::session::current_power_overlay(), fs_core::paths::restore_file().exists());
        }
        "recover" => fs_core::session::recover_if_orphaned(),
        // Home page data, straight from Roblox's public services.
        "home" => {
            let started = std::time::Instant::now();
            let feed = fs_core::home::feed(std::env::args().nth(2).as_deref() == Some("refresh"), None);
            println!("feed in {:.1}s, error: {:?}", started.elapsed().as_secs_f32(), feed.error);
            println!("recent {} pinned {}", feed.recent.len(), feed.pinned.len());
            for g in feed.recent.iter().chain(feed.pinned.iter()) {
                println!("   {} | playing {:?} | icon {}", g.name.escape_default(), g.playing, g.icon.is_some());
            }
            for s in &feed.sorts {
                let with_icon = s.games.iter().filter(|g| g.icon.is_some()).count();
                println!("{} ({} games, {} with icons)", s.title, s.games.len(), with_icon);
                for g in s.games.iter().take(3) {
                    println!("   {} | {:?} playing | {:?}% | place {}", g.name.escape_default(), g.playing, g.like_percent, g.place_id);
                }
            }
        }
        "search" => {
            for g in fs_core::home::search(&std::env::args().nth(2).unwrap_or_default())?.iter().take(6) {
                println!("{} | {:?} playing | {:?}% | universe {} | icon {}", g.name.escape_default(), g.playing, g.like_percent, g.universe_id, g.icon.is_some());
            }
        }
        "game" => {
            let id: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            let d = fs_core::home::game(id)?;
            println!("{}", serde_json::to_string_pretty(&d)?.escape_default().to_string().replace("\\n", "\n").chars().take(1100).collect::<String>());
        }
        "fonts" => {
            let list = fs_core::fonts::list()?;
            println!("{} fonts; first {:?}", list.len(), list.iter().take(3).map(|f| &f.family).collect::<Vec<_>>());
            if let Some(id) = std::env::args().nth(2) {
                let v = fs_core::installer::installed_version().map(|v| fs_core::installer::version_dir(&v));
                fs_core::fonts::apply(&id, v.as_deref())?;
                println!("applied; mods now: {}", serde_json::to_string(&fs_core::mods::list())?);
            }
        }
        "cursor" => {
            fs_core::cursors::apply(std::env::args().nth(2).as_deref().filter(|s| *s != "none"))?;
            println!("cursor now: {:?}", fs_core::cursors::current());
        }
        "played" => {
            fs_core::home::record_play(std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(0));
            println!("recorded");
        }
        _ => eprintln!("usage: fsctl check|prepare|pc|modes|usage|power|flags|launch|session|recover"),
    }
    Ok(())
}
