# KompasTeyvat — Architecture

## 1. Process & thread model

```
KompasTeyvat.exe (administrator token required, denied elevation shows instructions and exits)
│
├─ main thread ........ eframe/egui UI (kt-app/ui.rs). Repaints only when visible (60 ms when decoding textures, else 550 ms). Hidden-to-tray = no repaint loop.
├─ kt-cv-track ........ tracking loop (kt-app/tracking.rs), ~16 ms frame budget
├─ KT_MMapOverlay ..... layered window host: Map(M) pins / routes / guide card   (kt-hud/mmap_overlay.rs)
├─ radar host ......... layered window host: Minimap pins                        (kt-hud/radar_map.rs)
├─ toast host ......... HudToastOverlay                                          (kt-hud/toast.rs)
├─ hotkey manager ..... UnifiedHotkeyManager (kt-win32/hotkey.rs)
├─ tray ............... SystemTrayApp (kt-win32/tray.rs)
├─ kt-wv-supervisor ... owns the WebView2 child and its silent deadline (kt-app/webview_bridge.rs)
│   └─ kt-wv-stdout ... forwards child lines tagged with the session token
├─ kt-pin-guide ....... one-shot thread per guide fetch
└─ asset/icon workers . PublicIconCache + HD tile fetch workers (kt-net)

Child process:  KompasTeyvat.exe --hoyolab-login <map_id> [--silent]   (tao + wry WebView2, own main thread)
```

`AppCore` (kt-app/app_core.rs) is the shared hub (`Arc<AppCore>`); every thread holds a clone. All shared fields are `Mutex`/atomics.

## 2. Tracking loop (`tracking.rs::run_tracking`)

```
loop every ~16 ms:
  find Genshin window (titles "Genshin Impact" / "原神", class UnityWndClass, not a browser)
    missing → clear overlays; after 3 s drop the CV session + trim_process_memory()
  foreground is not game/own overlay → hide overlays, sleep 250 ms
  lazily build ActiveCvSession (TrackingStack) on first foreground frame
  capture client rect (kt-win32 capture) → state_machine.step_frame → MapState
  if map open (M):
      hide minimap
      mmap_view.step(...) → ViewFrame {transform, drawer_open, anchored}
      transform present → build_mmap_scene(...) → mmap_overlay.update
         zoom detection: |Δscale| > 0.4% → soften opacity 0.42 for 220 ms, skip blocking locate
      transform missing → hold last_good_transform for 260 ms at opacity 0.36
      periodic locate_player_frame → telemetry + minimap anchor
  else (world view):
      minimap_tracker.step_from_hud(frame…) → MinimapPose
      is_live_minimap_pose(pose): state==Tracking, has world x/y, match_method not one of
          paimon_pause | loading_pause | gate_hold | gate_rejected | relocating_hold | anchor_hold_timeout | none
      live → push_minimap_frame (DirectMinimapSpec) ; not live → keep showing for MINIMAP_HIDE_GRACE (650 ms) then hide
      guide card only shown while minimap is live
```

Important invariants:
- Minimap overlay is shown **only** when the game is foreground, in world view and tracker is live (prevents stale minimap on login/loading screens — historical bug).
- Both overlays use `WS_EX_LAYERED | TRANSPARENT | TOPMOST | NOACTIVATE | TOOLWINDOW`. The app always allows display capture for the Map, Guide Card and direct minimap. Screen-based tracking may see the pins.

## 3. Overlay rendering

- `MMapOverlayController::update(scene)`: shares an `Arc` with the tracking thread and checks pointer identity before deep comparison. It posts `WM_APP_MMAP_UPDATE` **only if the scene changed** (`PartialEq`) or the lease resurrected. A lease timer (`LEASE_MS=1500`, check 250 ms) hides the window if no `update` arrives.
- `GuideHandler::render`: lays out (`layout_scene`), draws with tiny-skia + cosmic-text into a reused pixmap, `UpdateLayeredWindow`. Pin icons: `MMapIconBank` (by url / by label / ui sprites), missed lookups are retried only when `icon_generation` changes.
- Radar (`radar_map.rs`): `RadarMapController::update(RadarScene)` stores scene + `last_scene_at`; the window thread runs `step_and_render`. For the direct-minimap path it smooths position with a critically damped spring (`POS_SPRING_OMEGA`), smooths rotation, and computes a **content signature hash** (rect, map, floor, pin Arc ptr/len, route Arc ptr/len, target id, quantized position/rotation, spec, alpha, icon generation). If nothing changed and not animating, it skips drawing (and only calls `present_alpha` if alpha changed).
- Pin scale: Map `(1.18 - 0.34*zoom_t) * ui_s * mmap_icon_scale`; Minimap `(w/218).clamp(0.65,1.8) * 0.78 * minimap_icon_scale`.
- Farming route: lavender segments, numbered badges (`MMapPinMarker.route_index`), next stop highlighted/scaled 1.12 (Map) / 1.16 (Minimap), done stops hidden.

## 4. Pin pipeline

1. `request_load_public_map(map_id, lang)` → `kt-net::public_pins::fetch_public_map_bundle_lang` → `MapPinBundle` (categories, pins, waypoints). Cached on disk + in `public_bundles`.
2. `active_pins_for_map(map_id)` (cached in `active_pins_cache` with a weak reference to the bundle for identity checks) filters by enabled categories, removes locally marked pins, removes account-marked pins (Account mode), applies farming-route done/pending rules → `Arc<Vec<RadarPin>>`.
3. `build_mmap_scene` projects pins with `ViewTransform::world_to_screen`, culls to screen + margins, declutters when >450 visible, builds route paths, teleport marker, hit-test snapshot (`last_mmap_hits`) used by `Shift+Click` hotkeys.
   An identical transform, viewport, floor, opacity, guide, runtime preferences and filtered pin snapshot reuse the last scene. Clicks resolve pin titles against the retained bundle by index. The minimap reuses route points and the target until the map or route generation changes.
   The catalog keeps icon URLs and category names on categories. Rendered pins share the icon string. Old JSON caches can still supply the extra per-pin fields. Older executables may need to refresh newly written caches.
   The active CV session owns the screen capturer. Session exit releases tracking snapshots. Idle icon workers hold weak references and initialize their HTTP clients on demand.
4. `push_minimap_frame` builds `RadarScene` including route legs (anchor → stops) and the target hint.

Cache invalidation contract: key = `(map_id, lang, mode, ProgressStore.rev, AppCore.mark_gen, Weak::ptr_eq on the bundle)`. Therefore:
- mutate `OverlayPrefs` ⇒ call `ProgressStore::save()` (bumps `rev`);
- change marks / routes / account marks ⇒ call `AppCore::bump_mark_gen()`.

## 5. HoYoLAB account bridge

```
UI/AppCore ──WebViewCommand──▶ kt-wv-supervisor ──stdin lines──▶ child (--hoyolab-login)
   OpenHoyolabLogin(map)   spawn visible child (or reuse: OPEN:url + PROBE)
   SilentSync(map)         PROBE the live child, else spawn child with --silent (window never shown), 12 s per-child deadline
   ProbeSync / Close / SyncMark{map,pin,marked}

child stdin:  OPEN:<url> | PROBE | MARK:<map>:<0|1>:<pin> | CLOSE
child stdout: KT_IPC:<json> | KT_ERR:<msg> | KT_READY:<msg>
KT_IPC json:  {type:"HOYOLAB_MARKS", map_id, logged_in, account_name, account_avatar, marked_ids[]}
```

- Child uses a persistent profile `cache\webview2_profile` so cookies survive; the main process stores the result in `progress.json` and hydrates `hoyolab_account_marks` + telemetry on startup, so the app is "logged in" immediately without any window.
- `HOYOLAB_SYNC_JS` (injection) neutralizes `window.close`, hooks `fetch` + `XMLHttpRequest`, scans auth cookies / DOM / localStorage, actively probes endpoints, and pushes debounced (220 ms) snapshots.
- Closing the child window exits the child (`ControlFlow::Exit`). Silent child is closed automatically after the first IPC payload.
- Sign Out = `AppCore::sign_out_hoyolab`: close child, clear marks/session in memory + `progress.json`, delete `webview2_profile`.
- WebView2 **must** run in its own process/main thread: running `tao`+`wry` on a background thread next to eframe/winit froze the window (historical bug). Do not move it back in-process.

## 6. Farming

`kt-net/farming.rs` fetches `gi.yatta.moe` avatar list + per-character ascension materials (kinds: Local Specialty / Mob Drop / World Boss). `AppCore::activate_character_farming` maps materials → HoYoLAB categories (`match_farming_categories`), enables them, then `FarmingRoute::build(char, map, pins, waypoints, player_pos)` clusters stops by nearest teleport waypoint, orders them shortest-path, and exposes `try_auto_advance(wx, wy, is_ug, 14.0 m)`, `step_cluster`, `reset_progress`, `undo_last`, `mark_pin_done`.

## 7. UI structure (`kt-app/ui.rs`)

The Amethyst layout uses a 68 px navigation rail with six pages. The top bar shows tracking status and separate Map and Minimap switches. Hover over status for coordinates, floor and the last action. The header is drawn by egui. Georgia is loaded from Windows when available with a bundled font fallback.

- **Exploration** combines a map picker, category groups, search, presets and All, Active, Incomplete and Favorites views. Click a tile to toggle visibility. Click the star or right-click a tile to favorite it independently. `OverlayPrefs.favorite_categories` stores category IDs by map and defaults to empty for older saves.
- **Farming** keeps the character list and scrollable material and route details in separate columns.
- **Progress** counts collected pins in the current catalog. It merges local and synced marks in Account mode without double counting. Cached counts depend on the map, language, mark generation and bundle identity.
- **Overlay** houses icon sizes, opacity, visibility options, startup controls and keyboard shortcuts.
- **Settings** holds language, map selection, local backup and reset controls.
- **Profile** contains Local and Account modes and the HoYoLAB sync, sign-in and sign-out controls.

The original design prototype can be rebuilt with `python tools/build_preview.py` after loading the English Teyvat and character catalogs. Open `dist/Amethyst.html` for simulated data. The Rust app does not load this page.

`tr(lang, en, id)` is the i18n helper; `CatalogLang` (`En`/`Id`) drives both UI language and HoYoLAB catalog language.
Texture budget: `MAX_UI_TEXTURES=64`, `MAX_DECODES_PER_FRAME=2`, cleared on tab change/hide-to-tray.

## 8. Memory/CPU policy

- CV stack is created only when Genshin is foreground and dropped 3 s after the game exits (`trim_process_memory()` after). Standby ≈ 130 MB.
- `PRODUCTION_TILE_CACHE_CAPACITY = 24`.
- Hidden-to-tray: no repaint loop, icon cache cleared.
