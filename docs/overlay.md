# fs-overlay: stats readout and motion blur over the Roblox window

Crate: `crates/overlay` (`fs-overlay`, library name `fs_overlay`). Development laptop:
i5-1145G7, Iris Xe, Windows 11 build 26300, display 1920x1200 at 60 Hz.

Status as of 2026-12-04 (third round): the overlay now draws texture-pack looks. Besides
motion blur it applies a **screen-effect profile** (colour grading + bloom + haze + grain)
over the game, reads the live selection from `pack_state.json`, and shows a **collapsible,
clickable in-game panel** (performance readout, frame-time graph, a motion-blur toggle and
the pack list). Picking a pack or toggling blur in the panel applies the look live and
writes the choice back to `pack_state.json`. Verified against the `moving-bar` test window
(grading / bloom / blur dumps, a live file switch, and synthetic panel clicks); not yet
against live Roblox this round. The second-round status (frame-rate-independent blur, `60+`
ceiling, corner-pool counting, no handle on the game) still holds.

## Contract

```rust
pub enum Corner { TopLeft, TopRight, BottomLeft, BottomRight }

// serde Deserialize (+ Serialize), camelCase, every field #[serde(default)]. All centred:
// all-zero (with bloom_threshold 0.7) is the identity and does no effect passes at all.
pub struct EffectProfile {
    pub exposure: f32, pub contrast: f32, pub saturation: f32, pub temperature: f32,
    pub tint: [f32; 3], pub vignette: f32, pub sharpen: f32,
    pub bloom: f32, pub bloom_threshold: f32, pub softness: f32, pub grain: f32,
}
pub struct PackInfo { pub id: String, pub name: String, pub cost: String, pub effect: EffectProfile }
pub struct PackState { pub pack: String, pub motion_blur: bool, pub blur_strength: f32, pub effect: EffectProfile }

pub struct Options {
    pub stats: bool,                      // show the in-game panel
    pub corner: Corner,
    pub motion_blur: bool,                // initial state; live-adjustable afterwards
    pub blur_strength: f32,               // 0.0..0.95, share of the previous OUTPUT kept per 1/60 s
    pub log_path: Option<PathBuf>,        // CSV: unix_ms,fps,frame_ms,low1_fps,cpu_pct,gpu_pct,ram_mb
    pub effect: EffectProfile,            // initial effect (identity default)
    pub pack_state_path: Option<PathBuf>, // watch this file for live pack/blur/effect changes
    pub packs: Vec<PackInfo>,             // the panel's pack list (id, name, cost, effect)
    pub show_graph: bool,                 // draw the frame-time sparkline
}
impl Default for Options { /* stats=false, identity effect, no pack state, empty packs, show_graph=true */ }
pub fn run(pid: u32, options: Options, stop: Arc<AtomicBool>) -> anyhow::Result<()>;
```

`run` is unchanged in signature and behaviour; `Options` gained four fields (all with
sensible defaults via `Default`), so the one call site must be updated (see below). The
meaning of `blur_strength` is unchanged. `EffectProfile`, `PackInfo` and `PackState` are
public, field-for-field the same camelCase JSON as `fs_core::packs`, so `pack_state.json`
is read straight into `PackState`. One hidden test hook exists:
`fs_overlay::debug::request_dump(path, after)` (now dumps the composed frame to `path` and
the panel to `path.panel.png`).

### The call site (`app/src-tauri/src/watcher.rs`)

`fs_core` and `fs_overlay` keep separate copies of these types, so bridge them with a serde
round-trip (`fs_overlay::PackInfo` ignores the extra `fs_core::Pack` fields):

```rust
let effect = serde_json::from_str(&serde_json::to_string(&fs_core::packs::effect_for(&config.pack)).unwrap_or_default()).unwrap_or_default();
let packs: Vec<fs_overlay::PackInfo> = serde_json::from_str(&serde_json::to_string(&fs_core::packs::all()).unwrap_or_default()).unwrap_or_default();
fs_overlay::Options {
    stats: config.overlay.enabled,
    corner,
    motion_blur: config.motion_blur.enabled,
    blur_strength: config.motion_blur.strength,
    log_path: std::env::var_os("FEATHERSTRAP_STATS_LOG").map(PathBuf::from),
    effect,
    pack_state_path: Some(fs_core::paths::base().join("pack_state.json")),
    packs,
    show_graph: true,
}
```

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
| run loop | `src/session.rs` | wait for window, follow it, drive the live look, park the blur, rebuild after device loss |
| blend law | `src/trail.rs` | how much of the previous output a frame keeps; unit-tested |
| capture | `src/capture.rs` | Windows.Graphics.Capture on the HWND, free-threaded frame pool |
| compositor | `src/blur.rs` | D3D11 blur pass + scene ping-pong + DirectComposition swap chain + overlay window |
| screen effect | `src/effect.rs` | grading pass + bloom (bright + separable blur) + haze |
| look types | `src/profile.rs` | `EffectProfile`, `PackInfo`, `PackState`; identity / lerp; unit-tested |
| live state | `src/packstate.rs` | poll + parse + write `pack_state.json` |
| in-game panel | `src/hud.rs` | collapsible clickable layered GDI window, graph, hotkeys |
| numbers | `src/stats.rs` | frame clock, frame-time graph ring buffer, PDH sampler thread, CSV |
| window queries | `src/win.rs` | geometry, foreground, DPI, refresh rate, mouse-lock guess |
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

### Screen effects (`effect.rs`)

The compositor now has two modes. With an **identity** effect it is exactly the old path:
blur straight into the swap-chain back buffer, zero-copy history, present (and with blur off
and the effect identity, no window at all). With an **active** effect the composed frame
(blur, or a plain resolve of the captured client area when blur is off) is rendered into a
full-resolution **scene** texture, then graded into the back buffer. Compose order per frame
is therefore: captured frame -> motion blur -> effect chain -> present. The scene is a
two-texture ping-pong so the blur can still read its previous output as history; the same
blur shader produces it, with `keep = 0` standing in as the resolve when blur is off.

The effect chain:

- **One grading pass** does, in roughly gamma space: a cheap 4-tap unsharp (`sharpen`) and
  its opposite, a soft full-frame haze (`softness`), the bloom add-back, exposure (`exp2`),
  a white-balance `temperature` (amber↔blue) plus `tint`, contrast about mid-grey,
  saturation about luma, a corner `vignette`, and an animated hash `grain`.
- **Bloom** runs only when `bloom > 0`: a bright pass (threshold) and a two-pass separable
  Gaussian at **quarter resolution** (cheap for Iris Xe), added back in the grading pass.
- **Identity does nothing**: `EffectProfile::is_identity()` is checked every frame and the
  effect path is never entered for it, so a "Classic" look costs what it did before.

Switching between a pack and the next is a short **crossfade** (200 ms): the effect applied
each frame is `from.lerp(&to, t)`, so a pack change ramps instead of popping. A fade that
lands on an identity profile returns to the fast path.

### Live state (`packstate.rs`)

When `pack_state_path` is set the run loop polls that file ~4×/second (one `metadata` call;
re-read only when the modified-time or length changed). A new `PackState` sets the live
motion-blur on/off and strength and crossfades to its effect — this is how picking a pack in
game changes the look without a relaunch. The in-game panel writes the same file (atomically,
temp + rename) when the player changes something, so it stays the shared record of the choice.

### In-game panel (`hud.rs`)

One collapsible, clickable layered window in the chosen corner, replacing the always-on
readout. Collapsed it is just an arrow tab at the screen edge; a click on the tab slides the
panel open (animated), a second click shuts it. It shows:

- the performance readout (FPS, Frame, 1% low, CPU, GPU, RAM; `60+` at the ceiling);
- a **frame-time sparkline** of the last ~120 frames with a faint line at the refresh
  interval, so stutters show as spikes (redrawn ~10/s; a ring buffer, unit-tested);
- a **motion-blur toggle** and the **pack list**, each pack a row with a cost dot
  (free = green, light = blue, medium = amber, heavy = red) and the current one highlighted.
  Clicking a pack applies its effect live and writes the choice to `pack_state.json`;
  toggling blur writes `motionBlur`.

Style matches the old readout: dark navy translucent (`#0d1422`), text `#e7edf7`, labels
`#9aa7bf`, accent `#6ea8ff`, Segoe UI, scaled by DPI. The arrow and cost dots are drawn by
hand (no emoji / symbol glyphs). Drawing is a small software compositor (shapes + GDI text
coverage) into a premultiplied bitmap shown with `UpdateLayeredWindow`.

**Interaction model.** The window is `WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST |
WS_EX_TOOLWINDOW` and never activates (`WM_MOUSEACTIVATE` → `MA_NOACTIVATE`, shown with
`SW_SHOWNOACTIVATE`). Click-through is per-pixel via `WM_NCHITTEST`: it returns `HTCLIENT`
only over the arrow tab (always) and over the panel body **while open**, and `HTTRANSPARENT`
everywhere else — so collapsed, everything but the tab clicks through to the game; open, the
panel takes clicks and the rest still clicks through. (This is the "drop `WS_EX_TRANSPARENT`
for that region/while open" behaviour, done with hit-testing instead of toggling the style.)

**Over a mouse-locked game.** When the game holds the cursor (first-person), a click may not
reach the panel. The overlay detects this best-effort (`GetCursorInfo`: the system cursor is
hidden) and, while the panel is open, shows a one-line hint that the hotkeys also work.

### Hotkeys

Global (via `RegisterHotKey` on the panel window, `MOD_NOREPEAT`), so they work even while
the game has keyboard focus or has locked the mouse:

| keys | action |
|---|---|
| **Ctrl+Alt+F** | show / hide the whole panel |
| **Ctrl+Alt+Left** | previous pack |
| **Ctrl+Alt+Right** | next pack |
| **Ctrl+Alt+B** | toggle motion blur |

Registration is best-effort (a failure is traced, not fatal). Note: on Intel graphics
Ctrl+Alt+Arrow is the default screen-rotate shortcut and may already be taken; the mouse and
the arrow tab are the primary interaction, the hotkeys a fallback. Hardcoded for now
(`Options` can carry them later).

### Readout

The readout is now the top of the in-game panel above. FPS, Frame, 1% low, CPU, GPU, RAM.
Panel `#0d1422` at 90 % alpha, labels `#9aa7bf`, values `#e7edf7`, FPS value `#6ea8ff`,
Segoe UI scaled by DPI. The number rows refresh at most 4 times a second; the graph ~10/s.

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

## Screen-effect cost (measured 2026-12-04, release build)

Overlay-process GPU 3D share against the `moving-bar` target, `measure.ps1` over 5–6 s.
**Caveat:** the GPU was contended during these runs (whole-system GPU 3D ~48–55 % and CPU
~90–100 % from other work on the machine), so absolute figures are rough and one bloom
sample mis-attributed to 0 %; treat these as orders of magnitude and relative ordering, not
precise costs.

| look | overlay-process GPU 3D | passes |
|---|---|---|
| no overlay (baseline) | 0.0 % | — |
| motion blur only (identity effect, fast path) | ~2.8 % | 1 (blur → back buffer) |
| grading only (crisp-like: sharpen + contrast + saturation) | ~4.2 % (1600×1000), ~5.3 % (1920×1200) | 2 full (resolve + grade) |
| full bloom (max-like: bloom + grade) | ~4.2 % (within noise of grading) | 2 full + 3 quarter-res (bright + 2 blur) |

So an effect roughly adds one more full-screen pass over the blur-only path; bloom's extra
passes are quarter-resolution and sit within the measurement noise of grading here. DWM's
composition share rose ~0.5–3 points with the overlay on. The user accepted that heavy packs
cost frames; on an idle GPU the figures would be cleaner and should be re-measured when the
machine is quiet. All effect work is one submission per captured frame, at the raised GPU
scheduling class, same as the blur.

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

## Verified (2026-12-04, third round)

Release build, `moving-bar` target, `FS_OVERLAY_TEST_ANY_FOREGROUND=1`, dumps inspected as
PNGs. The look was driven through `pack_state.json` (also exercising the read path).

- `cargo build -p fs-overlay` and `--release` clean, `cargo clippy -p fs-overlay
  --all-targets` clean, `cargo test -p fs-overlay --lib`: 17 tests pass (the 7 blur tests
  plus new ones for `EffectProfile` identity / lerp / crossfade, `pack_state.json` parsing
  with missing fields defaulting to identity, and the frame-time graph ring buffer).
- **Grading dump** (`--pack-state` with sharpen + contrast + saturation + warmth, no blur):
  the grey background darkens and warms, the coloured corner squares saturate — grading
  changes colours as expected.
- **Bloom dump** (bloom 0.85): a clear soft halo around the white bar, background lifted —
  bloom shows a halo around bright areas.
- **Identity + blur dump** (classic, blur 0.7): the motion-blur trail is present and the
  grey background is unchanged (the fast path is taken; the effect chain is skipped). Grading,
  bloom and blur dumps are visibly distinct.
- **Runtime file switch:** starting identity, rewriting `pack_state.json` to a bloom profile
  mid-run, the dump taken afterwards shows the bloom halo — the file switch changed the output
  live (via crossfade).
- **Motion blur from `pack_state`:** blur on/off and strength read from the file and from the
  panel toggle (the toggle wrote `motionBlur: true`).
- **In-game panel** (dumped open): performance rows (`60+`, frame ms, 1% low), the frame-time
  sparkline with the refresh reference line and a red spike marker, the custom toggle (shown
  on), and the pack chips with the right cost-dot colours and the current pack highlighted.
- **Interaction** (synthetic window messages, temp `pack_state.json`): collapsed, `WM_NCHITTEST`
  returns `HTCLIENT` only on the tab and `HTTRANSPARENT` over the panel area (click-through);
  after a tab click the panel area returns `HTCLIENT`; a click on a pack chip changed the
  written pack `classic → crisp`; a click on the toggle wrote `motionBlur true`; the
  `Ctrl+Alt+Right` hotkey (posted as `WM_HOTKEY`) cycled `crisp → vivid`.
- `run` returns `Ok` ~0.1 s after the target closes, in every mode tried (grading, bloom,
  blur, live-switch, interactive).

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

- **Third round, screen effects:** nothing was tested against live Roblox (only `moving-bar`).
  The real-mouse-driven panel (actual cursor clicks and the real `RegisterHotKey` firing)
  was not exercised — clicks and hotkeys were injected as posted window messages to avoid
  stealing focus / rotating the screen while the user may be active. The screen-effect GPU
  cost was measured on a contended GPU, so the absolute numbers are rough. The DPI-scaled
  panel layout was only seen at this machine's DPI. The crossfade overshoot and the
  mouse-lock hint were not captured in a dump. Whether the panel's own click-handling and
  global hotkeys clash with Roblox's input (or Intel's Ctrl+Alt+Arrow) on a real game is
  unknown.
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
  [--check <s>[,<s>...]] [--effect <json>] [--pack-state <path>] [--packs <json-file>]
  [--no-graph]`. `--pack-state` and `--packs` drive the live look and the panel's pack list
  (a `--packs` file is a JSON array of `{ id, name, cost, effect }`); `--effect` takes an
  `EffectProfile` as JSON. `--check` prints the overlay windows' styles, the foreground, and
  the handle count on the target. (Pass JSON through a file / `--pack-state`, not the command
  line, when the shell strips quotes.)
- Panel/effect testing: drive `pack_state.json` from the outside (the overlay watches it),
  or post window messages to the panel window (class `FeatherstrapHudPanel`): `WM_NCHITTEST`
  to check click-through, `WM_LBUTTONDOWN` at the tab / a chip / the toggle, `WM_HOTKEY`
  (ids 1=show-hide, 2=prev, 3=next, 4=blur). The scratch helper used this round lives outside
  the crate.
- `tests-manual/moving_bar.rs` (example `moving-bar`): D3D11 flip-model window with a
  sweeping bar and corner markers. New this round: `--bar`, `--pps` (speed by the clock),
  `--fps-after`, `--hitch`, `--tearing` (present like an uncapped game), `--pos`,
  `--no-activate`.
- `tests-manual/probe.py`: screenshots of the test window and a real click through the
  overlay. `tests-manual/measure.ps1`: GPU and CPU averages.

## Dependencies

`anyhow = "1"`, `windows = "0.61"`, and new this round `serde = { version = "1", features =
["derive"] }` + `serde_json = "1"` (for `EffectProfile` / `PackInfo` / `PackState` and
`pack_state.json`). The `windows` features already covered the panel's input and hotkey
calls (`Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_WindowsAndMessaging`); no feature was
added. Linked directly:
`D3DKMTGetProcessSchedulingPriorityClass` / `D3DKMTSetProcessSchedulingPriorityClass`
(gdi32), and in the demo `QueryProcessCycleTime`.
