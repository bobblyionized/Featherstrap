//! Test tool: holds N MB and keeps touching all of it for S seconds, standing in for a
//! memory-hungry app.   hog <mb> <seconds>
fn main() {
    let mut args = std::env::args().skip(1);
    let mb: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(1024);
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut buf = vec![0u8; mb * 1024 * 1024];
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut i = 0u8;
    while std::time::Instant::now() < end {
        for off in (0..buf.len()).step_by(4096) {
            buf[off] = i;
        }
        i = i.wrapping_add(1);
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    std::hint::black_box(&buf);
}
