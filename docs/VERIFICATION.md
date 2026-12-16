# KompasTeyvat verification, 2026-12-16

Run `./build.ps1 -Test` in PowerShell with Node available. The script runs Windows deployment checks, the offline JavaScript bridge tests when Node is present, then Rust library tests. It uses three test threads for the main workspace and one for Win32 because GDI handle counts are process-wide. This run passed 390 Rust tests (25 app, 44 core, 185 CV, 48 HUD, 16 net, 72 Win32), 40 bridge cases and the build checks.

The Amethyst pass adds `favorites_survive_reload_without_enabling_pins` and `amethyst_pages_render_in_both_languages`. These exercise persisted per-map favorites and page titles at 780 × 520 and 1280 × 720. The UI tests do not sign into HoYoLAB or drive a game. The performance samples below predate Amethyst.

## What got faster

Windows x64, Ryzen 3 5300U, Rust 1.100 GNU with LLVM-MinGW. The benchmark measures warm `AppCore::build_mmap_scene` calls with a 1920 × 1080 viewport, 10,000 synthetic pins on a 24 px grid and a repeated icon URL. In the old fixture the URL was repeated on pins. The current fixture supplies it through the category. The timing includes a check for more than 3,000 visible pins and dropping the returned scene. One warm-up precedes 200 timed calls in each of three runs. Panning changes horizontal translation by one pixel per sample, wrapping every 100 samples.

| Operation | Previous median | New median | Previous p95 | New p95 |
| --- | ---: | ---: | ---: | ---: |
| Identical scene | 1.5555 ms | ~0.0002 ms | 2.1862 ms | ~0.0002 ms |
| Panning | 1.2049 ms | 0.3457 ms | 1.6821 ms | 0.4512 ms |

Each column reports the median of three run statistics. Unchanged scenes reuse the last snapshot and click data. These hits exceed 100× in this fixture and approach the clock's resolution. Panning improved about 3.49×. The timings exclude capture, CV, drawing and presentation. They provide no measurement of game FPS. An earlier run before unused function removal measured 0.3312 ms for panning. The final three panning medians were 0.3518, 0.3450 and 0.3457 ms. There is no committed historical checkout in this workspace. The current fixture can be run with the toolchain environment from [HANDOFF](../HANDOFF.md) in `rust/`.

```powershell
cargo --config 'profile.test.package.kt-app.opt-level=3' test -p kt-app --lib app_core::tests::map_workload -- --nocapture --test-threads=1
```

Three independent release launches per version used `--no-elevate`, the same local settings and no running game. The process was sampled after 12 seconds. CPU time covers seconds 8–12. The deployed executable matched the release SHA-256 hash. All three final launches produced a KompasTeyvat window. These are short startup observations.

| Process metric | Before, three samples | After, three samples | Median change |
| --- | --- | --- | --- |
| Private memory, MiB | 140.34, 142.99, 137.78 | 117.23, 117.34, 117.51 | −16.4% |
| Working set, MiB | 144.73, 152.86, 133.25 | 114.62, 114.89, 114.98 | −20.6% |
| CPU seconds | 0.47, 0.05, 0.05 | 0.03, 0.02, 0.09 | Too short and variable to infer savings |

Rust source including tests went from 89,618 to 88,713 lines across 74 to 73 files under `rust/crates`. The starting total includes the earlier language and recording changes. This is a net reduction of 905 lines (1.01%). Unused Rust APIs were removed after checking callers in this workspace. External crate users may need changes. Old caches with redundant pin fields remain readable. Downgrades may need a catalog refresh.

## Regression properties

Numbers follow [the bug log](DECISIONS_AND_BUGLOG.md). The properties use deterministic generated inputs and state sequences. Each row covers one or more causes of a logged issue. Native visual, scheduling and network effects still need integration checks. This ledger covers the 13 recorded entries. There is no earlier Git history here to audit unlogged fixes.

| ID | Property and test entry point | Scope |
| --- | --- | --- |
| 1 | `pan_lead_is_bounded_and_zoom_or_map_changes_break_momentum` | Signed deltas and scales, 26 px per axis, reset on map or zoom change |
| 2 | `inaccurate_zoom_on_repeating_terrain_cannot_move_a_locked_view`, `shift_estimator_follows_content_that_lags_the_zoom_slider` | Synthetic repeating terrain, rejected weak shifts, 260 ms grace tested separately |
| 3 | `pose_gate_depends_on_valid_tracking_and_not_broadcast` | Tracking states, methods, broadcast flags and finite or invalid coordinates |
| 4 | `cached_scene_matches_rebuild_across_changes`, `account_and_local_filters_track_marks_and_guide_changes`, `route_redraws_only_after_world_or_progress_changes`, `lease_expires_after_the_configured_silence` | Cache identity, click results, mark changes, guide transitions, route completion and expiry. Actual flicker needs a display |
| 5 | `grace_expires_at_first_deadline_and_stays_expired` and the pose gate | Boundary checks at 260, 650 and 3,000 ms, without simulating the game's menus |
| 6 | `farming_rows_stack_vertically_and_tray_stops_painting`, `guides_with_no_tips_fall_back_without_panicking` and the guide transitions in 4 | Headless UI visibility and guide states. No Alt+Tab latency measurement |
| 7 | `tray_quit_is_terminal_even_after_repeated_show_requests`, `menu_items_match_kompasteyvat_contract` | Show and quit sequences, EN/ID, active and ready states. Desktop focus needs a real window |
| 8 | `category_rows_and_farming_columns_fit_supported_widths` and the headless UI in 6 | Widths 160–3,840 with three gaps for grid arithmetic, four actual UI widths |
| 9 | [test_bridge.mjs](../tools/test_bridge.mjs), `stale_output_never_restores_a_closed_session` | Real injected script with fake fetch and XHR, five maps, four mark counts, duplicate initialization, page close and session replacement. No live credentials |
| 10 | `idle_workers_release_every_cache_after_last_owner` and the timeouts in 5 | Cache owners and idle workers. Startup samples above cover the process separately |
| 11 | `parse_hotkey_and_display_name_parity` | Mouse aliases, separators and modifiers. Keyboard left stays distinct from mouse left |
| 12 | [test_build.ps1](../tools/test_build.ps1) | A real exclusive lock preserves the current file at three sizes. Replacement succeeds after unlock. The EXE and DLL are separate deployments |
| 13 | [test_build.ps1](../tools/test_build.ps1) and release launch | LLVM path precedence across five path cases. A successful launch checks only this machine and build |

Additional tests cover Local edits leaving Account marks alone and per-map reset invalidating only its own undo entries. The capture-default assertion checks app state. Confirm the rendered output separately in OBS Display Capture.

## Invariant models and counterexamples

From the repository root, install the optional solver into a local ignored directory and run the independent check.

```powershell
python -m pip install --target rust/target/proof-tools z3-solver==5.5.0.0
python tools/prove_invariants.py
```

[The solver script](../tools/prove_invariants.py) checks that the negation of each property is unsatisfiable given its assumptions. It reads selected constants from Rust and models the control flow manually. The 14 results concern mathematical reals, integers and booleans. Floating point rounding, overflow, scheduling, OS APIs and correspondence with the full Rust implementation are outside this proof.

| Model | Proven statements and assumptions |
| --- | --- |
| Geometry and fade (3) | Per-axis lead has the same direction and magnitude ≤26. The affine inverse round-trips for scale ≥10⁻¹². Both smoothing weights preserve the unit interval when target and initial alpha are in it |
| Time (2) | With a common start, fresh minimap grace fits inside the map lease. After uninterrupted absence reaches the unload threshold, later ages remain past the thresholds |
| Layout and indexing (3) | Integer width ≥160 and gap 0–12 leave at least 142 px per grid column before clamping. A single ±1 route step wraps for positive length. Nonnegative tip indices wrap for nonempty guides |
| Sessions and filters (3) | A mismatched token fails the acceptance predicate. Local visibility ignores account membership. A completed active route stop is excluded |
| Undo (3) | Any retained undo record preserves the cleared map. For another map, applying the same record gives the previous semantics. A stack of at most 200 entries stays bounded after one edit |

Four satisfiable cases expose old assumptions. An empty guide cannot address index zero. A 12-second timer can outlive its original child and close a replacement. Swapping one marked ID for another leaves the count unchanged. An undo entry with a previous value of true can restore a cleared pin.

A further synthetic zoom case produced a weak incorrect match on repeating terrain. With a ratio of 0.92 the candidate was about 0.946 and the peak about 0.019, below the 0.04 acceptance threshold. The regression checks the locked view stays safe when the estimator is wrong. Raw alignment on arbitrary terrain remains uncertain.
