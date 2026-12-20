use crate::app_core::AppCore;
use crate::mmap_view::{LocatorRegistrar, MMapViewEngine};
use crate::tracking_stack::{TrackingStack, build_tracking_stack};
use kt_core::assets::{EnsureDataOptions, ensure_data_ready};
use kt_core::config::HoyolabSyncConfig;
use kt_core::frame::RectI32;
use kt_cv::map_state::MapState;
use kt_cv::minimap_tracker::{MinimapMode, MinimapPose, TrackerState};
use kt_cv::view_tracker::ViewTransform;
use kt_hud::radar_map::DirectMinimapSpec;
use kt_net::hoyolab_sync::HoyolabSyncClient;
use kt_win32::capture::{ScreenCapturer, WindowFinder};
use kt_win32::runtime::trim_process_memory;
use kt_win32::win_ocr::WindowsOcrService;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

pub const GAME_WINDOW_TITLES: &[&str] = &["Genshin Impact", "原神"];
const FRAME_BUDGET: Duration = Duration::from_millis(16);
const GAME_EXIT_UNLOAD_GRACE: Duration = Duration::from_secs(3);
const MINIMAP_HIDE_GRACE: Duration = Duration::from_millis(650);

fn expired(start: Instant, now: Instant, grace: Duration) -> bool {
    now.saturating_duration_since(start) >= grace
}

fn is_live_minimap_pose(pose: &MinimapPose) -> bool {
    if pose.state != TrackerState::Tracking {
        return false;
    }
    if !pose.world_x.is_some_and(f64::is_finite) || !pose.world_y.is_some_and(f64::is_finite) {
        return false;
    }
    !matches!(
        pose.match_method.as_str(),
        "paimon_pause"
            | "loading_pause"
            | "gate_hold"
            | "gate_rejected"
            | "relocating_hold"
            | "anchor_hold_timeout"
            | "none"
    )
}

pub fn spawn_tracking_thread(core: Arc<AppCore>) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("kt-cv-track".into())
        .spawn(move || run_tracking(core))
        .expect("spawn cv tracking thread")
}

fn set_dataset_status(core: &AppCore, ready: bool, msg: impl Into<String>) {
    let mut t = core.telemetry.lock().unwrap_or_else(|e| e.into_inner());
    t.dataset_ready = ready;
    t.dataset_status = msg.into();
}

fn clear_live_session_state(core: &AppCore) {
    core.mmap_overlay.hide();
    core.hide_minimap();
    *core.last_mmap_hits.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *core.active_guide.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let mut t = core.telemetry.lock().unwrap_or_else(|e| e.into_inner());
    t.game_found = false;
    t.map_open = false;
    t.world_x = None;
    t.world_y = None;
    t.is_underground = false;
    t.floor_id = None;
    t.floor_name.clear();
    t.minimap_mode.clear();
    t.visible_mmap_pins = 0;
}

fn sleep_remaining(frame_start: Instant, budget: Duration) {
    let elapsed = frame_start.elapsed();
    if let Some(rem) = budget.checked_sub(elapsed)
        && rem >= Duration::from_millis(1)
    {
        thread::sleep(rem);
    }
}

fn apply_pan_lead(prev: Option<ViewTransform>, cur: ViewTransform) -> (ViewTransform, f64) {
    let Some(p) = prev else {
        return (cur, 0.0);
    };
    if p.map_id != cur.map_id || (cur.scale - p.scale).abs() > p.scale.abs() * 0.015 {
        return (cur, 0.0);
    }
    let s = cur.scale.abs().max(1e-6);
    let dx_px = (p.tx - cur.tx) / s;
    let dy_px = (p.ty - cur.ty) / s;
    let speed_px = dx_px.hypot(dy_px);
    if !speed_px.is_finite() || speed_px < 1.5 {
        return (cur, speed_px.min(0.0));
    }
    let max_lead_px = 26.0;
    let lead_scale = 0.68_f64;
    let lead_dx = (dx_px * lead_scale).clamp(-max_lead_px, max_lead_px);
    let lead_dy = (dy_px * lead_scale).clamp(-max_lead_px, max_lead_px);
    let led = ViewTransform {
        map_id: cur.map_id,
        scale: cur.scale,
        tx: cur.tx - lead_dx * s,
        ty: cur.ty - lead_dy * s,
    };
    (led, speed_px)
}

struct ActiveCvSession {
    game_hwnd: isize,
    capturer: ScreenCapturer,
    stack: TrackingStack,
    mmap_view: MMapViewEngine,
    last_map_anchor_at: Instant,
    was_map_open: bool,
    prev_transform: Option<ViewTransform>,
    last_good_transform: Option<(ViewTransform, Instant)>,
    last_zoom_at: Option<Instant>,
    last_minimap_live_at: Option<Instant>,
    drag_opacity: f32,
}

fn init_cv_session(core: &AppCore, game_hwnd: isize) -> Option<ActiveCvSession> {
    set_dataset_status(core, false, "Loading CV engine for Genshin Impact...");
    let ocr = WindowsOcrService::new()
        .ok()
        .map(|s| Arc::new(s) as Arc<dyn kt_core::traits::OcrProvider>);
    let Ok(stack) = build_tracking_stack(&core.paths, ocr) else {
        set_dataset_status(core, false, "Failed to initialize CV engine.");
        return None;
    };
    core.set_maps_db(Arc::clone(&stack.maps_db));
    let mmap_view = MMapViewEngine::new(Arc::new(LocatorRegistrar::new(Arc::clone(&stack.locator))));
    set_dataset_status(core, true, "CV tracking active");
    Some(ActiveCvSession {
        game_hwnd,
        capturer: ScreenCapturer::new(4),
        stack,
        mmap_view,
        last_map_anchor_at: Instant::now() - Duration::from_secs(10),
        was_map_open: false,
        prev_transform: None,
        last_good_transform: None,
        last_zoom_at: None,
        last_minimap_live_at: None,
        drag_opacity: 1.0,
    })
}

fn run_tracking(core: Arc<AppCore>) {
    set_dataset_status(
        &core,
        false,
        "Preparing HoYoLAB CV map dataset (first run ~10-20s)...",
    );
    let sync_runner = HoyolabSyncClient::new();
    let sync_cfg = HoyolabSyncConfig::default();
    let mut ensure_opts = EnsureDataOptions::with_defaults(&sync_cfg);
    ensure_opts.cache_dir = Some(&core.paths.cache_dir);
    if let Err(err) = ensure_data_ready(&ensure_opts, Some(&sync_runner)) {
        set_dataset_status(&core, false, format!("CV dataset failed: {err}"));
        return;
    }

    set_dataset_status(
        &core,
        true,
        "Ready — waiting for Genshin Impact (Borderless Windowed)",
    );

    let mut session: Option<ActiveCvSession> = None;
    let mut game_missing_since: Option<Instant> = None;

    while !core.quit_requested.load(Ordering::Acquire) {
        let frame_start = Instant::now();
        let Some((hwnd, cl, ct, cw, ch)) =
            WindowFinder::get_game_window(GAME_WINDOW_TITLES, false)
        else {
            clear_live_session_state(&core);
            if session.is_some() {
                let missing_start = *game_missing_since.get_or_insert_with(Instant::now);
                if expired(missing_start, Instant::now(), GAME_EXIT_UNLOAD_GRACE) {
                    session = None;
                    core.release_tracking_cache();
                    game_missing_since = None;
                    set_dataset_status(
                        &core,
                        true,
                        "Ready — waiting for Genshin Impact (Borderless Windowed)",
                    );
                    trim_process_memory();
                }
            }
            thread::sleep(Duration::from_millis(500));
            continue;
        };

        game_missing_since = None;

        if session.as_ref().is_some_and(|s| s.game_hwnd != hwnd) {
            clear_live_session_state(&core);
            session = None;
        }

        let game_rect = RectI32 {
            x: cl,
            y: ct,
            width: cw,
            height: ch,
        };
        let own_hwnds = core.mmap_overlay.hwnds();
        if !WindowFinder::is_foreground_game_or_own(GAME_WINDOW_TITLES, &own_hwnds) {
            if let Some(sess) = session.as_mut() {
                sess.last_minimap_live_at = None;
            }
            core.mmap_overlay.hide();
            *core
                .last_mmap_hits
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            core.hide_minimap();
            {
                let mut t = core.telemetry.lock().unwrap_or_else(|e| e.into_inner());
                t.game_found = true;
                t.map_open = false;
            }
            thread::sleep(Duration::from_millis(250));
            continue;
        }

        if session.is_none() {
            session = init_cv_session(&core, hwnd);
            if session.is_none() {
                thread::sleep(Duration::from_secs(2));
                continue;
            }
        }
        let Some(sess) = session.as_mut() else {
            continue;
        };

        let Some(frame) = sess.capturer.capture_region(cl, ct, cw, ch) else {
            if sess
                .last_minimap_live_at
                .is_none_or(|t| expired(t, Instant::now(), MINIMAP_HIDE_GRACE))
            {
                sess.last_minimap_live_at = None;
                core.hide_minimap();
            }
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let step = sess.stack.state_machine.step_frame(Some(frame.as_view()));
        let map_open = step.state != MapState::Closed;

        {
            let mut t = core.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            t.game_found = true;
            t.map_open = map_open;
        }

        let prefs = core.runtime_prefs();

        if map_open {
            sess.last_minimap_live_at = None;
            core.hide_minimap();
            let frame_arc = Arc::new(frame);
            let cursor_client = WindowFinder::cursor_screen_pos()
                .map(|(x, y)| (f64::from(x - cl), f64::from(y - ct)))
                .filter(|&(x, y)| x >= 0.0 && y >= 0.0 && x < f64::from(cw) && y < f64::from(ch));
            let fallback_map = prefs.selected_map_id;
            let vf = sess.mmap_view.step(
                Arc::clone(&frame_arc),
                step.check.slider_res.as_ref(),
                cursor_client,
                fallback_map,
            );

            let mut speed_px = 0.0;
            let mut zooming = false;
            if !vf.drawer_open
                && let Some(raw_transform) = vf.transform
            {
                if let Some(prev) = sess.prev_transform
                    && prev.map_id == raw_transform.map_id
                    && (raw_transform.scale - prev.scale).abs() > prev.scale.abs() * 0.004
                {
                    sess.last_zoom_at = Some(Instant::now());
                    zooming = true;
                } else if vf.anchored {
                    sess.last_zoom_at = None;
                }
                let zoom_settling = sess
                    .last_zoom_at
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(220));
                zooming |= zoom_settling;

                let (led_transform, spd) = apply_pan_lead(sess.prev_transform, raw_transform);
                sess.prev_transform = Some(raw_transform);
                sess.last_good_transform = Some((raw_transform, Instant::now()));
                speed_px = spd;

                let target_alpha = if prefs.fast_drag_fade && (speed_px > 14.0 || zoom_settling) {
                    0.42_f32
                } else {
                    1.0_f32
                };
                sess.drag_opacity += (target_alpha - sess.drag_opacity) * 0.36;
                if (sess.drag_opacity - 1.0).abs() < 0.02 {
                    sess.drag_opacity = 1.0;
                }

                if let Some(scene) =
                    core.build_mmap_scene(game_rect, led_transform, sess.drag_opacity)
                {
                    core.mmap_overlay.update(scene);
                } else {
                    core.mmap_overlay.hide();
                }
            } else if !vf.drawer_open
                && let Some((held, ts)) = sess.last_good_transform
                && !expired(ts, Instant::now(), Duration::from_millis(260))
            {
                zooming = true;
                sess.drag_opacity += (0.36_f32 - sess.drag_opacity) * 0.45;
                if let Some(scene) = core.build_mmap_scene(game_rect, held, sess.drag_opacity) {
                    core.mmap_overlay.update(scene);
                } else {
                    core.mmap_overlay.hide();
                }
            } else {
                sess.prev_transform = None;
                sess.last_good_transform = None;
                sess.last_zoom_at = None;
                sess.drag_opacity = 1.0;
                *core
                    .last_mmap_hits
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                if let Some(guide_sc) = core.build_guide_only_scene(game_rect, fallback_map) {
                    core.mmap_overlay.update(guide_sc);
                } else {
                    core.mmap_overlay.hide();
                }
            }

            let stationary = speed_px < 1.5 && !zooming;
            if (!sess.was_map_open
                || (stationary && sess.last_map_anchor_at.elapsed() >= Duration::from_millis(1800)))
                && let Some(loc) = sess.stack.locator.locate_player_frame(
                    frame_arc.as_view(),
                    false,
                    step.check.slider_res.as_ref(),
                )
                && loc.detected
                && loc.has_world_coords
                && let (Some(wx), Some(wy)) = (loc.world_x, loc.world_y)
            {
                sess.last_map_anchor_at = Instant::now();
                let mid = loc.map_id.unwrap_or(fallback_map);
                let _ = sess.stack.minimap_tracker.set_map_m_anchor(
                    mid,
                    wx,
                    wy,
                    loc.is_underground,
                    loc.floor_id,
                    &loc.floor_name,
                    None,
                );
                let mut t = core.telemetry.lock().unwrap_or_else(|e| e.into_inner());
                t.map_id = mid;
                t.world_x = Some(wx);
                t.world_y = Some(wy);
                t.is_underground = loc.is_underground;
                t.floor_id = loc.floor_id;
                t.floor_name = loc.floor_name;
            }
            sess.was_map_open = true;
            sleep_remaining(frame_start, FRAME_BUDGET);
        } else {
            if sess.was_map_open {
                sess.mmap_view.reset();
                sess.prev_transform = None;
                sess.last_good_transform = None;
                sess.last_zoom_at = None;
                sess.drag_opacity = 1.0;
                *core.last_mmap_hits.lock().unwrap_or_else(|e| e.into_inner()) = None;
                sess.was_map_open = false;
            }

            if let Ok(pose) = sess.stack.minimap_tracker.step_from_hud(
                Some(frame.as_view()),
                cw as u32,
                ch as u32,
                None,
                false,
                None,
            ) && is_live_minimap_pose(&pose)
                && let (Some(wx), Some(wy)) = (pose.world_x, pose.world_y)
            {
                sess.last_minimap_live_at = Some(Instant::now());
                let mid = pose.map_id.unwrap_or(prefs.selected_map_id);
                core.auto_advance_farming_route(mid, wx, wy, pose.is_underground);
                {
                    let mut t = core.telemetry.lock().unwrap_or_else(|e| e.into_inner());
                    t.map_id = mid;
                    t.world_x = Some(wx);
                    t.world_y = Some(wy);
                    t.is_underground = pose.is_underground;
                    t.floor_id = pose.floor_id;
                    t.floor_name = pose.floor_name.clone();
                    t.minimap_mode = pose.minimap_mode.as_str().to_owned();
                }
                let span_world = if pose.span_world.is_finite() && pose.span_world > 40.0 {
                    pose.span_world
                } else {
                    363.6
                };
                let map_rotation_deg = if pose.minimap_mode == MinimapMode::FollowView
                    && pose.map_rotation_deg.is_finite()
                {
                    pose.map_rotation_deg
                } else {
                    0.0
                };
                let spec = DirectMinimapSpec {
                    span_world,
                    map_rotation_deg,
                    gamepad_hud: sess.stack.minimap_tracker.active_gamepad_hud(),
                    cal_dx_px: pose.cal_dx_px,
                    cal_dy_px: pose.cal_dy_px,
                    icon_scale: prefs.minimap_icon_scale,
                    hide_off_floor: prefs.hide_off_floor,
                    oculus: None,
                };
                core.push_minimap_frame(
                    game_rect,
                    mid,
                    wx,
                    wy,
                    pose.is_underground,
                    pose.floor_id,
                    pose.floor_name,
                    spec,
                );
            }

            if sess
                .last_minimap_live_at
                .is_some_and(|t| !expired(t, Instant::now(), MINIMAP_HIDE_GRACE))
            {
                let active_map = core
                    .telemetry
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .map_id;
                if let Some(guide_sc) = core.build_guide_only_scene(game_rect, active_map) {
                    core.mmap_overlay.update(guide_sc);
                } else {
                    core.mmap_overlay.hide();
                }
            } else {
                sess.last_minimap_live_at = None;
                core.hide_minimap();
                core.mmap_overlay.hide();
            }

            sleep_remaining(frame_start, FRAME_BUDGET);
        }
    }

    core.shutdown_overlays();
}

#[cfg(test)]
mod tests {
    use super::*;
    use kt_cv::minimap_tracker::{MinimapMode, MinimapPose, TrackerState, ZoomRegime};

    fn pose_with(state: TrackerState, method: &str, broadcast: bool) -> MinimapPose {
        MinimapPose {
            state,
            map_id: Some(2),
            world_x: Some(120.0),
            world_y: Some(-45.0),
            lat: Some(-45.0),
            lng: Some(120.0),
            camera_heading: None,
            body_heading: None,
            view_heading: None,
            minimap_mode: MinimapMode::LockDirection,
            zoom_regime: ZoomRegime::OpenWorld,
            is_underground: false,
            floor_id: None,
            confidence: 0.9,
            timestamp: 1.0,
            hdr_clipped: false,
            floor_name: String::new(),
            stationary: method == "stationary_skip",
            match_method: method.to_owned(),
            map_rotation_deg: 0.0,
            reason: None,
            should_broadcast_web: broadcast,
            span_world: 363.6,
            paimon_score: 0.95,
            sift_inliers: 0,
            zoom_tier: 0,
            cal_dx_px: 0,
            cal_dy_px: 0,
        }
    }

    #[test]
    fn pose_gate_depends_on_valid_tracking_and_not_broadcast() {
        for state in [
            TrackerState::Lost,
            TrackerState::Acquiring,
            TrackerState::Tracking,
            TrackerState::Relocating,
        ] {
            for method in [
                "stationary_skip",
                "heading_fast",
                "hd_sobel",
                "underground_hold",
                "paimon_pause",
                "loading_pause",
                "gate_hold",
                "gate_rejected",
                "relocating_hold",
                "anchor_hold_timeout",
                "none",
            ] {
                for broadcast in [true, false] {
                    for x in [None, Some(0.0), Some(f64::NAN), Some(f64::INFINITY)] {
                        for y in [None, Some(-5.0), Some(f64::NEG_INFINITY)] {
                            let mut p = pose_with(state, method, broadcast);
                            p.world_x = x;
                            p.world_y = y;
                            let valid = state == TrackerState::Tracking
                                && x == Some(0.0)
                                && y == Some(-5.0)
                                && matches!(
                                    method,
                                    "stationary_skip"
                                        | "heading_fast"
                                        | "hd_sobel"
                                        | "underground_hold"
                                );
                            assert_eq!(
                                is_live_minimap_pose(&p),
                                valid,
                                "{state:?} {method} {x:?} {y:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pan_lead_is_bounded_and_zoom_or_map_changes_break_momentum() {
        for scale in [0.125, 0.45, 1.0, 2.5, 8.0] {
            let prev = ViewTransform {
                map_id: 2,
                tx: 0.0,
                ty: 0.0,
                scale,
            };
            for delta in -128..=128 {
                let cur = ViewTransform {
                    tx: delta as f64 * scale,
                    ty: -2.0 * delta as f64 * scale,
                    ..prev
                };
                let (led, _) = apply_pan_lead(Some(prev), cur);
                for (pan, offset) in [(cur.tx, led.tx - cur.tx), (cur.ty, led.ty - cur.ty)] {
                    assert!(pan * offset >= 0.0 && offset.abs() <= 26.0 * scale + 1e-9);
                }
                for jump in [
                    ViewTransform { map_id: 7, ..cur },
                    ViewTransform {
                        scale: scale * 1.02,
                        ..cur
                    },
                ] {
                    assert_eq!(apply_pan_lead(Some(prev), jump), (jump, 0.0));
                }
                let (x, y) = cur.world_to_screen(cur.tx + 29.0 * scale, cur.ty + 71.0 * scale);
                assert!((x - 29.0).abs() < 1e-9 && (y - 71.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn grace_expires_at_first_deadline_and_stays_expired() {
        let now = Instant::now();
        for (grace, ms) in [
            (GAME_EXIT_UNLOAD_GRACE, 3000),
            (MINIMAP_HIDE_GRACE, 650),
            (Duration::from_millis(260), 260),
        ] {
            for elapsed in 0..=4000 {
                assert_eq!(
                    expired(now, now + Duration::from_millis(elapsed), grace),
                    elapsed >= ms
                );
            }
        }
    }
}
