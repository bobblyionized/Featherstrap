//! Roblox's own settings file (%LOCALAPPDATA%\Roblox\GlobalBasicSettings_13.xml).
//! We only ever change the frame rate limit, and keep a copy of the file from before our
//! first edit.

use crate::paths;
use std::path::PathBuf;

/// Replaces the text of `<int name="NAME">…</int>`. None if the element is missing.
pub fn set_int(xml: &str, name: &str, value: i64) -> Option<String> {
    let open = format!("<int name=\"{name}\">");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find("</int>")?;
    Some(format!("{}{}{}", &xml[..start], value, &xml[end..]))
}

pub fn get_int(xml: &str, name: &str) -> Option<i64> {
    let open = format!("<int name=\"{name}\">");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find("</int>")?;
    xml[start..end].trim().parse().ok()
}

fn settings_file() -> Option<PathBuf> {
    // The number in the name has gone up over the years; take the newest non-Studio file.
    let mut files: Vec<PathBuf> = std::fs::read_dir(paths::roblox_local())
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            n.starts_with("GlobalBasicSettings_") && n.ends_with(".xml") && !n.contains("Studio")
        })
        .collect();
    files.sort();
    files.pop()
}

/// What "no limit" is written as. Roblox has no such setting; a cap far above anything
/// the PC can reach behaves like one (measured: 343 to 366 FPS where 240 capped it).
pub const NO_LIMIT: u32 = 9999;

/// Sets the frame rate limit (0 = no limit). Returns Ok(true) if the file was changed.
pub fn apply_frame_cap(cap: u32) -> anyhow::Result<bool> {
    let cap = if cap == 0 { NO_LIMIT } else { cap };
    let Some(file) = settings_file() else {
        return Ok(false); // Roblox has not been run yet; it will create the file itself.
    };
    let xml = std::fs::read_to_string(&file)?;
    if get_int(&xml, "FramerateCap") == Some(cap as i64) {
        return Ok(false);
    }
    let Some(updated) = set_int(&xml, "FramerateCap", cap as i64) else {
        return Ok(false);
    };
    let backup = paths::backups().join(file.file_name().unwrap());
    if !backup.exists() {
        std::fs::create_dir_all(paths::backups())?;
        std::fs::copy(&file, &backup)?;
    }
    std::fs::write(&file, updated)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<roblox><Item class=\"UserGameSettings\"><Properties>\r\n<int name=\"FramerateCap\">60</int>\r\n<int name=\"GraphicsQualityLevel\">3</int>\r\n</Properties></Item></roblox>";

    #[test]
    fn reads_and_writes_one_value_only() {
        assert_eq!(get_int(XML, "FramerateCap"), Some(60));
        let out = set_int(XML, "FramerateCap", 144).unwrap();
        assert_eq!(get_int(&out, "FramerateCap"), Some(144));
        assert_eq!(get_int(&out, "GraphicsQualityLevel"), Some(3));
        assert_eq!(out.len(), XML.len() + 1);
    }

    #[test]
    fn missing_element_is_left_alone() {
        assert!(set_int(XML, "Nope", 1).is_none());
        assert!(get_int("<int name=\"FramerateCap\">abc</int>", "FramerateCap").is_none());
    }
}
