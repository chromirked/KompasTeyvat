# Decisions & Bug Log

Chronological-ish record of the product decisions and every bug fixed, so nobody re-introduces them.

## Product decisions

| Decision | Reason |
| :-- | :-- |
| Standalone app, **no browser extension** | Owner's explicit requirement |
| HoYoLAB is the **only** pin source (Local or Account) | Removed AppSample/Kongying/etc. to stay lean |
| Pure Rust, `egui` UI, layered Win32 overlays | Small exe (~18 MB), no runtime other than WebView2 for login |
| Fresh repo `KompasTeyvat`, crates renamed `gh-*` → `kt-*`, ~3k+ legacy lines deleted | Owner wanted an independent product with Indonesian-friendly name |
| Icon: Paimon × compass medallion generated from Yatta asset | Owner asked for Paimon logo, no AI image-gen |
| Zero comments in `.rs` | Owner's anti-slop rule |
| Default language English with `EN \| ID` toggle | Latest owner request |
| Default pin size "Medium" | Previous size was "too small" |
| Login session persisted in `progress.json` + WebView2 profile; silent background sync | Owner: "kalau udah login ya simpen, gausa buka hoyolab lagi" |
| WebView2 runs in a separate subprocess | In-process `tao`+`wry` froze the UI |
| `.gitignore` ignores `/dist/`, `target/`, `*.exe`, `*.dll`, runtime caches | Releases are not committed |

## Bugs fixed (symptom → root cause → fix)

The [verification ledger](VERIFICATION.md) maps these numbers to regression properties and explains which checks need a live game.

1. **Pins visually drag/"jelly" while panning Map (M)** → overlay lagged capture → fixed surface, velocity lead (`apply_pan_lead`), soft fade on fast drag (`fast_drag_fade`), 60 Hz pacing.
2. **Map zoom in/out: pins wobble then disappear** → `ZOOM_SEARCH_K` had only 4 coarse zoom steps so eased scroll frames dropped below `min_peak`; `ViewTracker` dropped state and `tracking.rs` hid the overlay instantly; strong re-anchors were rejected when drift > `agree_px_1440`.
   Fix: 7 smooth zoom fractions, `ZOOM_DEBT_MAX_FRAMES=24`, zoom-blur forgiveness (`peak >= 0.70*min_peak`), immediate re-anchor on strong waypoint evidence (`evidence_points>=4`, disagreement ≤ 280 px), `last_good_transform` 260 ms grace, softened opacity during zoom, skip blocking locate while zooming.
3. **Minimap flicker (not logged in)** → `pose.should_broadcast_web` is `false` for `stationary_skip`, `heading_fast`, underground holds etc., so the overlay was hidden/re-shown constantly → replaced by `is_live_minimap_pose` (state-based) + hide grace; tracker moved to `step_from_hud` on the already-captured frame (also gives Paimon-icon gating for loading/menus).
4. **Minimap/Guide flicker only in Account mode** → (a) hidden-but-alive WebView2 process fought for GPU/DWM, (b) per-frame full clone of `OverlayPrefs` incl. 303+ account marks and re-filtering of the full catalog, (c) redraw/`UpdateLayeredWindow` every frame even when static, (d) short leases (450/400 ms).
   The child exits on close. The tracking loop uses `active_pins_cache` and `OverlayRuntimePrefs` (`Copy`), skips unchanged redraws and allows 1500 ms leases with 650 ms hide grace. **The owner confirmed the flicker was gone in-game on 2026-12-16.**
5. **Stale minimap visible on login/loading screen, in menus** → overlay gated on tracker liveness + game foreground; full session reset when game exits / HWND changes.
6. **Alt+Tab lag of the app UI, guide stuck "loading"** → cached mark counts keyed by `mark_gen`, visible-only texture loading (64 textures, 2 decodes/frame), no repaint loop while hidden; guide image downloaded/downscaled (≤420×240 PNG) on `kt-pin-guide` thread with `Referer`, rendered from bytes in overlay.
7. **Tray "Open" didn't show window / Quit flaky** → `eframe` stops calling `update()` when hidden; fixed by Win32 `restore_and_focus_hwnd` + `request_repaint` in `request_show_window` / `request_quit`.
8. **Characters list laid out sideways / grid overflowed off-screen** → `horizontal_wrapped` inside vertical `ScrollArea`; replaced with explicit 2-column layout (left vertical list, right sticky details) and computed column chunks for category grid.
9. **HoYoLAB login window froze / auto-closed / didn't detect login**
   - freeze: `tao`+`wry` on a thread conflicting with `winit` → subprocess;
   - auto-close: `wry`'s `WindowCloseRequested` calls `DestroyWindow` when page calls `window.close()` → JS `window.close = function(){}`;
   - not detecting login: HoYoLAB map uses `XMLHttpRequest` (axios) not `fetch` → hook both, plus cookies/DOM/localStorage scan and active probe.
10. **RAM 150–200 MB+ idle** → CV stack lazily loaded/unloaded; tile cache capacity 24; see the standby measurements in [verification](VERIFICATION.md).
11. **`Shift+Left Click` hotkey mapped to arrow key** → `"left"` meant `VK_LEFT`; added `mouse_left`/`lbutton` (`WM_LBUTTONDOWN`) to `kt-win32` hotkey tables.
12. **Process-lock on deploy** → elevated instance cannot be overwritten/killed from a non-elevated shell; ask owner to exit from tray (see HANDOFF §4). Deployment stages the executable in the destination directory and replaces it in one filesystem operation.
13. **Startup crash `0xc0000005`** → GNU `ld 2.44` `.idata` with `-C link-self-contained=yes`; use LLVM-MinGW `lld` and plain `LIBRARY_PATH` only.

## Additional counterexamples found during verification

- An empty guide could index tip zero. The renderer now falls back when no tips exist.
- Undo could restore a pin after a map reset. Reset discards that map's undo entries.
- Local edits could mutate cached Account marks. Sync writes now require Account mode.
- A non-finite tracking coordinate could pass the pose gate. Both coordinates must be finite.
- Idle icon workers could retain a dropped cache. They now hold weak references while waiting.
- A previous silent timer could close the next login child. The supervisor owns each deadline and checks session tokens on child output.
- Replacing a mark with another could preserve the count and suppress the update. Bridge deduplication now compares payloads.

## Flicker investigation notes (if Account-mode flicker returns)

Measure before changing:
1. Reproduce with the WebView2 child **not running** (`Get-Process msedgewebview2` should be 0). If gone, the cause was the child; if not, continue.
2. Add temporary counters (do not commit comments/logs) for: calls to `MMapOverlayController::update`, how many times `g.desired != scene` is true, `UpdateLayeredWindow` calls per second per window, and `hide()` calls per second. A healthy static scene should be ~0 renders/s.
3. Candidate culprits still unproven:
   - `build_guide_only_scene` / `build_mmap_scene` produce scenes with floats that change slightly each frame (e.g. opacity smoothing `drag_opacity`) → `PartialEq` never equal → constant re-render. Quantize floats before comparing.
   - `core.mmap_overlay.hide()` called from the world-view branch when `minimap_live` is false while a guide is open.
   - (FIXED in last build) `push_minimap_frame` creates a new `Arc` for an empty `route_legs` each frame, so a pointer-based content signature changed every frame and forced redraws. The signature now hashes pointer `0` when the route is empty.
   - DWM interaction: layered window + `WS_EX_TOPMOST` re-assert (`SetWindowPos HWND_TOPMOST`) only happens on first show (`show_topmost`), keep it that way.

## Out-of-scope / explicitly rejected

- Browser extension, AppSample/Kongying providers, separate floating radar window, AI-generated icons, any memory reading / injection / input automation.
