//! Built-in cursor presets. Each is a pair of 64x64 PNGs drawn by tools/make_cursors.py
//! and compiled into the exe; choosing one writes them into the mods folder, where they
//! replace Roblox's two arrow cursor files at the next launch.

use crate::{installer, paths};
use base64::Engine;
use serde::Serialize;

const ARROW: &str = "content\\textures\\Cursors\\KeyboardMouse\\ArrowCursor.png";
const ARROW_FAR: &str = "content\\textures\\Cursors\\KeyboardMouse\\ArrowFarCursor.png";

struct Preset {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    arrow: &'static [u8],
    far: &'static [u8],
}

macro_rules! preset {
    ($id:literal, $name:literal, $description:literal) => {
        Preset {
            id: $id,
            name: $name,
            description: $description,
            arrow: include_bytes!(concat!("../../../data/cursors/", $id, "/ArrowCursor.png")),
            far: include_bytes!(concat!("../../../data/cursors/", $id, "/ArrowFarCursor.png")),
        }
    };
}

const PRESETS: &[Preset] = &[
    preset!("dot", "Dot", "A small dot. Hides the least of the game."),
    preset!("ring", "Ring", "A ring with a centre point, easy to find in a busy scene."),
    preset!("crosshair", "Crosshair", "Four short lines around the exact spot you click."),
    preset!("arrow", "Arrow", "A plain white pointer."),
    preset!("arrow-large", "Large arrow", "The same pointer, bigger, for high-resolution screens."),
    preset!("arrow-dark", "Dark arrow", "A dark pointer with a white edge, for bright games."),
];

#[derive(Serialize)]
pub struct CursorPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// data: URL of the picture.
    pub preview: String,
}

pub fn list() -> Vec<CursorPreset> {
    PRESETS
        .iter()
        .map(|p| CursorPreset {
            id: p.id,
            name: p.name,
            description: p.description,
            preview: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(p.arrow)),
        })
        .collect()
}

/// Which cursor is set: a preset id, "custom" for a file the user chose, or None.
pub fn current() -> Option<String> {
    let bytes = std::fs::read(paths::mods().join(ARROW)).ok()?;
    let sum = installer::md5_bytes(&bytes);
    Some(
        PRESETS
            .iter()
            .find(|p| installer::md5_bytes(p.arrow) == sum)
            .map(|p| p.id.to_string())
            .unwrap_or_else(|| "custom".to_string()),
    )
}

/// Sets a preset, or with None puts Roblox's own cursor back.
pub fn apply(id: Option<&str>) -> anyhow::Result<()> {
    let mods = paths::mods();
    match id {
        None => {
            for rel in [ARROW, ARROW_FAR] {
                crate::mods::remove(rel)?;
            }
        }
        Some(id) => {
            let preset = PRESETS.iter().find(|p| p.id == id).ok_or_else(|| anyhow::anyhow!("There is no cursor called {id}."))?;
            for (rel, bytes) in [(ARROW, preset.arrow), (ARROW_FAR, preset.far)] {
                let dest = mods.join(rel);
                std::fs::create_dir_all(dest.parent().unwrap())?;
                std::fs::write(dest, bytes)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_is_a_real_64px_png_with_a_preview() {
        let list = list();
        assert_eq!(list.len(), 6);
        for p in PRESETS {
            for bytes in [p.arrow, p.far] {
                assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{} is a PNG", p.id);
                // IHDR: width and height are the two big-endian u32s after the chunk header.
                assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 64);
                assert_eq!(u32::from_be_bytes(bytes[20..24].try_into().unwrap()), 64);
            }
            assert_ne!(p.arrow, p.far);
        }
        assert!(list.iter().all(|p| p.preview.starts_with("data:image/png;base64,iVBOR")));
        let mut ids: Vec<&str> = list.iter().map(|p| p.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 6);
    }
}
