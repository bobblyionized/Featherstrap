# fs-overlay: stats readout and motion blur over the Roblox window

Crate: `crates/overlay` (`fs-overlay`, library name `fs_overlay`). Development laptop:
i5-1145G7, Iris Xe, Windows 11 build 26300, display 1920x1200 at 60 Hz.

Status as of 2026-12-03 (second round): the blur is now frame-rate independent and backs
off at low frame rates, the FPS readout says `60+` at the display's ceiling, frames are
counted through a few-pixel capture when nobody needs the picture, and no handle to the
game process is held. Verified against the `moving-bar` test window; against live Roblox
only one short stats-only run could be made (see "Verified" and "Not verified").

## Contract

```rust
pub enum Corner { TopLeft, TopRight, BottomLeft, BottomRight }
pub struct Options {
    pub stats: bool,
    pub corner: Corner,
    pub motion_blur: bool,
    pub blur_strength: f32,        // 0.0..0.95, share of the previous OUTPUT kept per 1/60 s
    pub log_path: Option<PathBuf>, // CSV: unix_ms,fps,frame_ms,low1_fps,cpu_pct,gpu_pct,ram_mb
}
pub fn run(pid: u32, options: Options, stop: Arc<AtomicBool>) -> anyhow::Result<()>;
```

The public API is unchanged since the first version: same types, same fields, same
function. Call sites need no change. What changed is the meaning of `blur_strength` (per
1/60 s instead of per frame; identical at 60 fps) and that the blur weakens by itself at low
frame rates. One hidden test hook exists: `fs_overlay::debug::request_dump(path, after)`.

`run` blocks the calling thread and:

- waits up to 90 s for `pid` to own a visible, unowned, non-tool top-level window (the
  largest one). Returns `Ok` early if the process exits or `stop` is set; returns `Err` if
  the 90 s pass with the process alive and windowless;
- follows that window until it is destroyed, the process exits, or `stop` is set, then
  cleans up and returns `Ok`. If the window goes away but the process lives on, it looks for
  a replacement window for 2 s before returning `Ok`;
- returns `Err` only when the overlay cannot be set up or kept up (5 failed sessions in a
  row, e.g. no D3D11 device). It does not panic: no `unwrap`/`expect`/indexing on fallible
  paths, poisoned locks are recovered.

What it does to the target process: **nothing, and it holds no handle to it.** No
injection, no hooks, no memory access. It uses window capture from outside, read-only
window queries, and OS performance counters.

- "Is the process still there" comes from the window (`IsWindow`,
  `GetWindowThreadProcessId`) and, while waiting for a window, from the system's list of
  process ids (`K32EnumProcesses`).
- The RAM figure is the PDH counter `\Process V2(*:<pid>)\Working Set - Private`, which
  works without elevation and takes no handle (it read live Roblox: 1141 MB).
- Only on a Windows without the "Process V2" counter set does the sampler open the process
  with `PROCESS_QUERY_LIMITED_INFORMATION`, read the working set and close the handle again
  inside the same function, once a second (`stats.rs`, `ram_mb`). That is the only
  `OpenProcess` in the crate.
- Checked on the running overlay: scanning every handle value of the overlay process with
  `GetProcessId` found 0 handles on the target at 2 s, 3 s, 4 s, 5.6 s and 7.6 s (demo
  `--check`), with blur and stats on.

Side effects on the **calling** process and thread, all undone when `run` returns:

- the calling thread is made per-monitor DPI aware and gets the Windows Runtime
  initialized (multithreaded; tolerated if the thread already is single-threaded);
- the calling thread runs at `THREAD_PRIORITY_ABOVE_NORMAL` while frames are handled;
- with blur on, the process's GPU scheduling class is raised to realtime
  (`D3DKMTSetProcessSchedulingPriorityClass`, granted without elevation). See "GPU class";
- `run` pumps the calling thread's window messages while it runs.

Blur is treated as off when `blur_strength < 0.005`; in that case, and whenever
`motion_blur` is false, no D3D overlay window is created.

## How it works

| Part | File | Notes |
|---|---|---|
| run loop | `src/session.rs` | wait for window, follow it, park the blur, rebuild after device loss |
| blend law | `src/trail.rs` | how much of the previous output a frame keeps; unit-tested |
| capture | `src/capture.rs` | Windows.Graphics.Capture on the HWND, free-threaded frame pool |
| blur | `src/blur.rs` | D3D11 pass + DirectComposition swap chain + overlay window |
| readout | `src/panel.rs` | layered GDI window, per-pixel alpha |
| numbers | `src/stats.rs` | frame clock, PDH sampler thread, CSV |
| window queries | `src/win.rs` | geometry, foreground, DPI, refresh rate |
| test hooks | `src/dump.rs` | dump request, trace, PNG writer |

### Capture

`IGraphicsCaptureItemInterop::CreateForWindow`, `CreateFreeThreaded` pool, BGRA8,
`IsCursorCaptureEnabled = false`, `IsBorderRequired = false`, `MinUpdateInterval = 1 ms`
(each ignored if unsupported). Only the target window is captured, so the overlay cannot
feed back into itself. The `FrameArrived` handler only stores a timestamp and sets an
event; frames are taken on the `run` thread. The capture is restarted when the window's
frame layout changes (maximize, restore, borderless switch), because a running capture
keeps the border offsets it started with.

Two pool sizes:

- **Drawing** (blur on and not parked): the whole window, 3 buffers.
- **Counting only** (no blur, or blur parked): the window's top-left corner reaching 16
  pixels into the client area (16x41 for a maximized window), 16 buffers. A pool smaller
  than the window is only told about frames that change something inside it; a game
  present counts as changing the whole client area, so the corner must include client
  pixels and then every present is reported. (This is why the 16x16 pool tried on day one
  read 0 fps: on a framed window those 16 rows are title bar.) The system then copies a few
  hundred pixels per frame instead of the whole window. Above 90 fps the frames are
  collected in batches every ~12 to 28 ms instead of one wake-up each. Insurance: if the
  small pool delivers nothing for 3 s on a visible window, the whole window is captured.

### Blur

`out = lerp(current, previous_out, keep)` in one pixel-shader pass per captured frame,
drawn straight into the back buffer and presented. No history texture and no copy: the swap
chain is flip-sequential with 3 buffers and its last buffer is always the frame presented
last, which the shader reads directly. (`FS_OVERLAY_HISTORY_COPY=1` forces a two-texture
fallback.)

How much is kept (`trail.rs`):

- **Per time, not per frame.** `keep = strength ^ (dt / 16.667 ms)`, where `dt` is the time
  between the picture drawn last and this one, from the capture's own frame timestamps
  (clamped to 0.5..250 ms). At 60 fps this is the old behaviour; at 30 fps a frame keeps
  `strength^2`, at 144 fps `strength^0.42`, and a trail lasts the same time in all cases.
- **Backs off at low frame rates.** Below 45 fps `keep` is multiplied by a factor that falls
  smoothly (smoothstep) to 0 at 20 fps: 0.90 at 40, 0.35 at 30, 0.10 at 25. At those rates
  frame blending stops reading as blur and becomes a double image. The frame rate is the
  mean of the last 15 frame intervals without the longest one (so one hitch does not count),
  and the factor follows it with a 0.35 s time constant, so it does not pump when the rate
  hovers around a threshold.
- **A hitch keeps nothing.** If the game frame came more than 40 ms after the one before,
  `keep` is cut further, to exactly 0 from 80 ms. The natural law alone is not enough at
  high strengths (0.9 would still keep 53 % across 100 ms). The gap is measured between
  game frames, not draws, because during a stall the old frame is redrawn.
- **Parked below 20 fps.** With the factor at 0 the overlay would only cost frames. After
  2 s below 21 fps the blur window is hidden and the capture drops to counting; after 1 s
  above 26 fps it comes back.

Cleaner picture, same single pass:

- The blend is done on squared values (gamma 2.0 as a stand-in for sRGB).
- **Tail cut.** After the blend the result moves a further fixed amount towards the
  current frame: 2 of the 255 steps per 1/60 s (whole steps only, so above 120 fps it is a
  step on some frames). This replaces the old "at least one step" rule. A trail now ends
  instead of thinning out into a long faint smudge (at strength 0.7 a white-on-dark trail is
  gone after 200 ms; the first version needed about 330 ms, the last 150 ms of that within
  8 steps of the background), and low-contrast detail stays crisp. The shader has the same number of
  operations as before.
- Considered and not done: dithering the history (adds grain to every moving edge; the tail
  cut removes the banding it would hide), and a non-linear strength curve (the setting keeps
  its documented meaning).

Unchanged from the first version: rendering happens only when a captured frame arrives;
when the game stops presenting (100 ms without a frame) the last frame is re-blended at
about 60 Hz until the trails are gone, then rendering stops; `Present(0)`; window styles
`WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST |
WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, shown with `SW_SHOWNOACTIVATE` only while the target
is the foreground window, visible and not minimized; DWM rounded corners over a framed,
non-maximized target; device loss rebuilds the session.

### Readout

A separate small layered window in the chosen corner: FPS, Frame, 1% low, CPU, GPU, RAM.
Panel `#0d1422` at 85 % alpha, labels `#9aa7bf`, values `#e7edf7`, FPS value `#6ea8ff`,
"Segoe UI Variable Text" 13 px scaled by DPI. Repainted at most 4 times a second.

**What the FPS number means.**

- Under the blur overlay the game is composed once per display refresh, so the capture
  cannot count more than the refresh rate. A reading within 1.5 fps of the monitor's refresh
  rate is therefore shown with a plus sign: `60+` ("60 or more"). The refresh rate is read
  per monitor (`EnumDisplaySettingsW`) every 2 s.
- Without the overlay on top (stats only, or blur parked), a game that presents faster than
  the display, as Roblox does with its cap raised, is counted present by present: live
  Roblox read 235 to 238 fps on this 60 Hz display, and a 240 fps test window reads 236 to
  241. Those numbers are shown as they are, without a plus.
- The CSV is unchanged: plain numbers, same columns.
- RAM is now the private working set (Task Manager's "Memory"), which is smaller than the
  full working set shown before (the test window: 21 MB instead of 45 MB).

**Numbers.** FPS: frames the capture reports in the trailing second. 1% low: average rate
of the slowest 1 % of frame intervals in the trailing 10 s. CPU: PDH
`\Processor Information(_Total)\% Processor Utility` with fallbacks. GPU: sum of
`\GPU Engine(pid_<pid>_*engtype_3D)\Utilization Percentage`. Counters are read once a second
on a below-normal-priority thread (a read took 1.8 to 4.1 ms, including the process list),
which also appends the CSV line.

## GPU class

With blur on, the overlay's one pass has to get onto a GPU the game is saturating. Measured
on the GPU-bound test window (1920x1200 borderless, about 59 fps alone), blur 0.7:

| GPU scheduling class | game's own fps | blurred frames reaching the screen | delay after the game's frame |
|---|---|---|---|
| no overlay | 58.8 / 59.4 | - | - |
| normal | 56.4 / 56.4 (-4.6 %) | 35 to 36 a second | about 40 ms |
| high | 56.6 (-4.2 %) | 35 to 37 a second | about 41 ms |
| realtime (used) | 54.2 / 54.0 (-8.3 %) | 55 a second, all of them | 2.4 to 3.4 ms |
| realtime, drawing every other frame | 55.6 (-5.9 %) | 28 a second | 2.4 to 3.6 ms |

Realtime stays: the game renders about 2 fps less than with the normal class, but the
player sees 54 frames a second instead of 35, and 40 ms sooner. With normal or high the
game's extra frames never reach the screen. Drawing every other frame gives back 1.5 fps of
render rate and halves what is shown; not used. Skipping the pass for a frame identical to
the last one: the capture already delivers nothing when the game does not present, a game
that presents is reported as fully changed whether or not the pixels differ, and comparing
pixels would cost a read-back or a second pass, more than the pass itself. Not done.
`FS_OVERLAY_GPU_CLASS=normal|high|realtime` overrides the class for testing.

## Cost (measured 2026-12-03, release build)

Blur pass, 1920x1200 borderless test window at 60 fps, GPU otherwise idle, two rounds each:

| | overlay process GPU | whole system GPU | overlay process CPU (cycle count) |
|---|---|---|---|
| old shader | 3.3 % / 3.3 % | 7.2 % / 7.3 % | 53.4 / 54.8 ms/s |
| new shader (tail cut, time-based keep) | 3.3 % / 3.2 % | 7.4 % / 7.1 % | 53.8 / 54.5 ms/s |

No measurable difference. Added latency is unchanged: the blurred frame reaches the screen
at the same vertical blank the compositor had scheduled for the captured frame (0.0 ms,
61 of 61 frames a second), a late one slips one refresh.

Stats only, same window:

| | whole system GPU | of which DWM | overlay process CPU |
|---|---|---|---|
| 60 fps, no overlay | 1.6 % | 0.4 % | - |
| 60 fps, first version (whole-window pool) | 3.6 % | 2.2 % | 22.2 ms/s |
| 60 fps, now (corner pool) | 3.0 % | 1.6 % | 21.5 ms/s |
| 240 fps uncapped, first version | 12.7 % | | 61.9 ms/s, read 186 to 211 fps |
| 240 fps uncapped, now | 9.9 % | | 58.3 ms/s, read 208 to 217 fps, later runs 236 to 241 |

The live Roblox run with the first version's whole-window pool (237 fps) used 1641 ms of CPU
in 6 s; it could not be repeated with the corner pool because Roblox was closed.

From the first round (2026-12-02), not re-measured: working set of the overlay process
56 MB with blur + stats and 47 MB with stats only; session set-up about 100 ms (113 to 132 ms
seen this round); buffers with blur are 3 capture frames + 3 swap chain buffers of width x
height x 4 bytes (55 MB at 1920x1200); with the GPU idle the blur adds about 5.4 GPU points
in total at 1920x1200 and 60 fps (overlay 3.3, the rest in DWM); nothing was measured at
2256x1504.

## Verified (2026-12-03)

Release build, `moving-bar` target; "background" means the test window was shown without
taking the keyboard, mostly off-screen, with `FS_OVERLAY_TEST_ANY_FOREGROUND=1`.

- `cargo build -p fs-overlay` (debug and release) without warnings, `cargo clippy -p
  fs-overlay --all-targets` clean, `cargo test -p fs-overlay --lib`: 7 tests pass (blend law
  at 30/60/120/144/240 fps, fade, no pumping, hitch, pause, trails end).
- **Trail time is the same at different frame rates** (strength 0.7, bar moving 1440 px/s,
  dumped output, low-fps fade switched off for this comparison). Encoded value of the trail
  behind a white bar on a 32 background:

  | time behind the bar | 60 fps | 30 fps | 120 fps target (captured at 60) |
  |---|---|---|---|
  | 33 ms | 176 | 176 | 146 (half a frame later in phase) |
  | 67 ms | 121 | 121 | 101 |
  | 100 ms | 84 | 84 | 70 |
  | 133 ms | 59 | 59 | 50 |
  | down to 64 | 121 ms | 101 ms | 117 ms |
  | gone (<= 33) | 204 ms | 200 ms | 200 ms |

  Per-frame keep reported by the trace: 0.700 at 60 fps, 0.490 to 0.497 at 30 fps. A real
  120 or 144 Hz capture could not be tested on this 60 Hz panel; that case is covered by the
  unit test only.
- **Fade at low frame rates** (same setup, fade on): factor and average keep were 1.00 /
  0.63 at 45 fps, 0.91 / 0.52 at 40, 0.37 / 0.19 at 30, 0.15 / 0.07 at 25, 0.04 / 0.02 at
  22; the trail fell to 64 after 89 ms, 99 ms, 34 ms, 0 ms, 0 ms.
- **Parking:** at 15 fps the blur window was hidden after about 2 s (`visible=false`, the
  readout stayed), and came back about 1 s after the target returned to 60 fps.
- **Hitch** at strength 0.9: a 150 ms stall gave keep 0.000 for the frame after it, an 83 ms
  one 0.000, a 50 ms one 0.615; the frames after were back at 0.9.
- **Target stops presenting** at strength 0.95: fade draws continue, then the loop is idle
  (0.2 ms of work a second).
- **Readout:** `60+` with blur on a 60 fps and on a 240 fps target; `236` (no plus) for the
  uncovered 240 fps target; CSV numeric in all runs.
- **Regression, in the foreground:** click-through (a real click reached the target, which
  stayed the foreground window), both windows hidden on foreground loss and back afterwards,
  all window styles as before, on-screen delay 0.0 ms, dump correct, no handles on the
  target.
- `run` returns `Ok` 0.1 to 0.2 s after the target closes, in all four modes; at once for a
  pid that does not exist.
- Live Roblox (maximized, foreground, cap raised), stats only, 6 s, first with the
  whole-window pool: 235 to 238 fps, RAM 1141 MB from the counter, 0 handles on it, readout
  visible. A second instance read 60.0 with the corner pool, but it had been restarted in
  between with unknown settings, so that pair is not a comparison.

## Findings

1. **The capture can see more than the refresh rate**, but only when the game presents
   with tearing (uncapped) and is not under the blur overlay. No admin rights, ETW or access
   to the game are involved. With blur on there is no such source: the reading is `60+`.
2. **Stats-only reads a few fps low at exactly the refresh rate** (a vsynced 60 fps window
   in the foreground reads 54 to 60, 1% low 20 to 30). Tried: corner or whole-window pool,
   2, 4 or 16 buffers, with and without `MinUpdateInterval`; no difference. The same window
   reads exactly 60.0 when it is composed (in the background, or under the blur). The cause
   is in how the system samples a directly presented window, not in this crate. Left as is.
3. Two swap chain buffers are not enough (blocking `Present`); closing a capture session can
   hang when the captured window has just been destroyed (helper thread, 2 s limit). Both
   from the first round, still handled.

## Not verified / known limits

- Blur against live Roblox this round (it was closed before those runs), and the corner
  pool's count against Roblox at a known frame rate.
- Capture above 60 Hz with blur (needs a faster display), HDR, more than one monitor or
  GPU, Windows 10, 2256x1504, device loss recovery, the 90 s time-out.
- Whether Roblox's anti-tamper minds anything here. No handle is held, nothing is opened on
  the process when the "Process V2" counter set exists.
- 1% low for an uncapped game reads about 60 (a few 16.7 ms intervals each second among the
  4 ms ones); whether those are the game's or the capture's is unknown.
- The overlay is topmost: another always-on-top window overlapping the game without being
  the foreground window is covered by the blur. Exclusive fullscreen is not supported. The
  mouse pointer is not blurred.

## Debug switches

- `FS_OVERLAY_TRACE=1`: diagnostics on stderr once a second (frame pacing, game frame rate,
  low-fps factor, average keep, long frames, `Present` duration, on-screen delay, loop busy
  time, where the memory figure came from).
- `FS_OVERLAY_NO_FPS_FADE=1`: keep the full strength at any frame rate and never park.
- `FS_OVERLAY_GPU_CLASS=normal|high|realtime`: GPU scheduling class while blurring.
- `FS_OVERLAY_WHOLE_WINDOW_POOL=1`: count frames with a whole-window pool.
- `FS_OVERLAY_HISTORY_COPY=1`: use the two-texture history fallback.
- `FS_OVERLAY_TEST_ANY_FOREGROUND=1`: show the overlay even when the target is not the
  foreground window (for tests that must not take the keyboard).

## Manual tests

```
cargo build -p fs-overlay --release --example moving-bar
cargo test -p fs-overlay --lib
target\release\examples\moving-bar.exe --foreground --seconds 9 --bar 240 --pps 1440
target\release\fs-overlay-demo.exe --title "fs-overlay moving bar" --blur 0.7 --stats --dump out.png --log out.csv --seconds 6 --check 3
```

- `src/bin/fs-overlay-demo.rs`: `--pid <pid> | --title <substring> [--blur <strength>]
  [--stats] [--corner tl|tr|bl|br] [--log <csv>] [--seconds <n>] [--dump <png>]
  [--check <s>[,<s>...]]`. `--check` prints the overlay windows' styles, who is in the
  foreground, and how many handles the process holds on the target.
- `tests-manual/moving_bar.rs` (example `moving-bar`): D3D11 flip-model window with a
  sweeping bar and corner markers. New this round: `--bar`, `--pps` (speed by the clock),
  `--fps-after`, `--hitch`, `--tearing` (present like an uncapped game), `--pos`,
  `--no-activate`.
- `tests-manual/probe.py`: screenshots of the test window and a real click through the
  overlay. `tests-manual/measure.ps1`: GPU and CPU averages.

## Dependencies

Unchanged: `anyhow = "1"` and `windows = "0.61"` with the features listed in
`crates/overlay/Cargo.toml` (no feature was added this round). Linked directly:
`D3DKMTGetProcessSchedulingPriorityClass` / `D3DKMTSetProcessSchedulingPriorityClass`
(gdi32), and in the demo `QueryProcessCycleTime`.
