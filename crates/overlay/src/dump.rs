//! Debug-only helpers: the frame/panel dump request, trace output and a tiny PNG writer.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Request {
    path: PathBuf,
    after: Duration,
    armed_at: Option<Instant>,
    frame_done: bool,
    panel_done: bool,
}

static REQUEST: Mutex<Option<Request>> = Mutex::new(None);

pub(crate) fn request(path: PathBuf, after: Duration) {
    if let Ok(mut r) = REQUEST.lock() {
        *r = Some(Request { path, after, armed_at: None, frame_done: false, panel_done: false });
    }
}

fn due(pick: impl Fn(&mut Request) -> Option<PathBuf>) -> Option<PathBuf> {
    let mut guard = REQUEST.lock().ok()?;
    let req = guard.as_mut()?;
    let armed = *req.armed_at.get_or_insert_with(Instant::now);
    if armed.elapsed() < req.after {
        return None;
    }
    pick(req)
}

/// Path for the blurred frame, once, when the dump time has come.
pub(crate) fn frame_due() -> Option<PathBuf> {
    due(|r| {
        if r.frame_done {
            return None;
        }
        r.frame_done = true;
        Some(r.path.clone())
    })
}

/// Path for the stats panel image, once, when the dump time has come.
pub(crate) fn panel_due() -> Option<PathBuf> {
    due(|r| {
        if r.panel_done {
            return None;
        }
        r.panel_done = true;
        let mut name = r.path.clone().into_os_string();
        name.push(".panel.png");
        Some(PathBuf::from(name))
    })
}

/// True when FS_OVERLAY_TRACE is set: diagnostics go to stderr.
pub(crate) fn trace_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FS_OVERLAY_TRACE").is_some())
}

macro_rules! trace {
    ($($arg:tt)*) => {
        if $crate::dump::trace_on() {
            eprintln!("[fs-overlay] {}", format!($($arg)*));
        }
    };
}
pub(crate) use trace;

/// Writes an uncompressed PNG. `channels` is 3 (RGB) or 4 (RGBA, straight alpha).
pub(crate) fn write_png(path: &Path, width: u32, height: u32, channels: usize, pixels: &[u8]) -> std::io::Result<()> {
    let row = width as usize * channels;
    if (channels != 3 && channels != 4) || pixels.len() < row * height as usize {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad image size"));
    }
    // Scanlines, each with a leading filter byte of 0.
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        raw.extend_from_slice(&pixels[y * row..(y + 1) * row]);
    }
    // zlib stream made of stored (uncompressed) deflate blocks.
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut chunks = raw.chunks(65535).peekable();
    if chunks.peek().is_none() {
        z.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let len = chunk.len() as u16;
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for block in raw.chunks(5552) {
        for &byte in block {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let crc = |kind: &[u8], data: &[u8]| {
        let mut c = 0xffff_ffffu32;
        for &byte in kind.iter().chain(data) {
            c = table[((c ^ byte as u32) & 0xff) as usize] ^ (c >> 8);
        }
        !c
    };

    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    file.write_all(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])?;
    let mut chunk = |kind: &[u8; 4], data: &[u8]| -> std::io::Result<()> {
        file.write_all(&(data.len() as u32).to_be_bytes())?;
        file.write_all(kind)?;
        file.write_all(data)?;
        file.write_all(&crc(kind, data).to_be_bytes())
    };
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, if channels == 3 { 2 } else { 6 }, 0, 0, 0]);
    chunk(b"IHDR", &header)?;
    chunk(b"IDAT", &z)?;
    chunk(b"IEND", &[])?;
    file.flush()
}
