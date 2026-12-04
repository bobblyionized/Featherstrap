//! rbxPkgManifest.txt: a "v0" line, then four lines per package (name, md5, packed size, size).

use anyhow::{anyhow, bail};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub md5: String,
    pub packed_size: u64,
    pub size: u64,
}

pub fn parse(text: &str) -> anyhow::Result<Vec<Package>> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    match lines.next() {
        Some("v0") => {}
        other => bail!("unknown manifest version: {:?}", other),
    }
    let rest: Vec<&str> = lines.collect();
    if rest.len() % 4 != 0 {
        bail!("manifest has {} lines after the header, not a multiple of 4", rest.len());
    }
    rest.chunks(4)
        .map(|c| {
            let md5 = c[1].to_lowercase();
            if md5.len() != 32 || !md5.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(anyhow!("bad md5 for {}", c[0]));
            }
            if c[0].contains(['/', '\\']) || c[0].contains("..") {
                return Err(anyhow!("bad package name {}", c[0]));
            }
            Ok(Package {
                name: c[0].to_string(),
                md5,
                packed_size: c[2].parse().map_err(|_| anyhow!("bad packed size for {}", c[0]))?,
                size: c[3].parse().map_err(|_| anyhow!("bad size for {}", c[0]))?,
            })
        })
        .collect()
}

/// Where each package is unpacked, relative to the version folder. Mirrors the map the
/// official bootstrapper and Bloxstrap use.
pub const PACKAGE_DIRS: &[(&str, &str)] = &[
    ("RobloxApp.zip", ""),
    ("Libraries.zip", ""),
    ("redist.zip", ""),
    ("WebView2.zip", ""),
    ("shaders.zip", "shaders"),
    ("ssl.zip", "ssl"),
    ("WebView2RuntimeInstaller.zip", "WebView2RuntimeInstaller"),
    ("content-avatar.zip", "content\\avatar"),
    ("content-configs.zip", "content\\configs"),
    ("content-fonts.zip", "content\\fonts"),
    ("content-sky.zip", "content\\sky"),
    ("content-sounds.zip", "content\\sounds"),
    ("content-textures2.zip", "content\\textures"),
    ("content-models.zip", "content\\models"),
    ("content-textures3.zip", "PlatformContent\\pc\\textures"),
    ("content-terrain.zip", "PlatformContent\\pc\\terrain"),
    ("content-platform-fonts.zip", "PlatformContent\\pc\\fonts"),
    ("content-platform-dictionaries.zip", "PlatformContent\\pc\\shared_compression_dictionaries"),
    ("extracontent-luapackages.zip", "ExtraContent\\LuaPackages"),
    ("extracontent-translations.zip", "ExtraContent\\translations"),
    ("extracontent-models.zip", "ExtraContent\\models"),
    ("extracontent-textures.zip", "ExtraContent\\textures"),
    ("extracontent-places.zip", "ExtraContent\\places"),
];

pub fn package_dir(name: &str) -> Option<&'static str> {
    PACKAGE_DIRS.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
}

/// The package a file in the version folder came from: the one with the longest matching
/// folder prefix. Returns (package name, path inside the package).
pub fn owning_package(rel_path: &str) -> Option<(&'static str, String)> {
    let norm = rel_path.replace('/', "\\");
    let lower = norm.to_lowercase();
    PACKAGE_DIRS
        .iter()
        .filter(|(_, dir)| !dir.is_empty())
        .filter(|(_, dir)| lower.starts_with(&format!("{}\\", dir.to_lowercase())))
        .max_by_key(|(_, dir)| dir.len())
        .map(|(name, dir)| (*name, norm[dir.len() + 1..].to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "v0\r\nRobloxApp.zip\r\n0f8c5b4e6c8d4a1b9e2f3a4b5c6d7e8f\r\n51234567\r\n123456789\r\ncontent-fonts.zip\r\nAABBCCDDEEFF00112233445566778899\r\n100\r\n200\r\n";

    #[test]
    fn parses_entries() {
        let p = parse(SAMPLE).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].name, "RobloxApp.zip");
        assert_eq!(p[0].packed_size, 51234567);
        assert_eq!(p[1].md5, "aabbccddeeff00112233445566778899");
        assert_eq!(p[1].size, 200);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse("v1\nx\n").is_err());
        assert!(parse("v0\nRobloxApp.zip\nnothex\n1\n2\n").is_err());
        assert!(parse("v0\nRobloxApp.zip\n0f8c5b4e6c8d4a1b9e2f3a4b5c6d7e8f\n1\n").is_err());
        assert!(parse("v0\n..\\evil.zip\n0f8c5b4e6c8d4a1b9e2f3a4b5c6d7e8f\n1\n2\n").is_err());
    }

    #[test]
    fn package_folders() {
        assert_eq!(package_dir("RobloxApp.zip"), Some(""));
        assert_eq!(package_dir("content-textures3.zip"), Some("PlatformContent\\pc\\textures"));
        assert_eq!(package_dir("RobloxPlayerInstaller.exe"), None);
    }

    #[test]
    fn finds_owning_package() {
        assert_eq!(
            owning_package("content\\sounds\\ouch.ogg"),
            Some(("content-sounds.zip", "ouch.ogg".to_string()))
        );
        assert_eq!(
            owning_package("content/fonts/families/Arial.json"),
            Some(("content-fonts.zip", "families\\Arial.json".to_string()))
        );
        assert_eq!(
            owning_package("PlatformContent\\pc\\textures\\sky\\a.png"),
            Some(("content-textures3.zip", "sky\\a.png".to_string()))
        );
        assert_eq!(owning_package("RobloxPlayerBeta.exe"), None);
    }
}
