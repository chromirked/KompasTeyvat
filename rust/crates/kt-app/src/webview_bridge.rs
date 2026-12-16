use crate::app_core::{AppCore, WebViewCommand};
use crate::progress::HoyolabMode;
use kt_core::paths::AppPaths;
use kt_win32::runtime::restore_and_focus_hwnd;
use serde_json::Value;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::WindowExtWindows;
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

const IPC_PREFIX: &str = "KT_IPC:";
const ERR_PREFIX: &str = "KT_ERR:";
const READY_PREFIX: &str = "KT_READY:";

const HOYOLAB_SYNC_JS: &str = r#"
(function () {
  if (window.__ktHoyolabBridge) return;
  window.__ktHoyolabBridge = true;

  try {
    window.close = function () {};
  } catch (_) {}

  const state = {
    mapId: 2,
    markedIds: new Set(),
    loggedIn: false,
    accountName: '',
    accountAvatar: '',
    pushTimer: null,
    lastPushSig: '',
  };

  function resolveMapId() {
    const m = location.hash.match(/map\/(\d+)/) || location.search.match(/map_id=(\d+)/);
    return m ? parseInt(m[1], 10) : state.mapId;
  }

  function hasAuthCookie() {
    try {
      const c = document.cookie || '';
      return /(?:^|;\s*)(?:ltoken_v2|ltuid_v2|cookie_token_v2|account_id_v2|ltoken|ltuid|cookie_token|account_id)=/.test(c);
    } catch (_) {
      return false;
    }
  }

  function hasLoggedInDom() {
    try {
      const txt = (document.body && document.body.innerText) || '';
      if (txt.includes('Log Out') || txt.includes('Switch Accounts') || txt.includes('Keluar')) {
        return true;
      }
      const imgs = document.querySelectorAll('img');
      for (const img of imgs) {
        const src = String(img.src || '');
        if (src.includes('/avatar/') && !src.includes('default')) {
          return true;
        }
      }
    } catch (_) {}
    return false;
  }

  function scanLocalStorageMarks() {
    try {
      const mapId = String(resolveMapId());
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i) || '';
        const kl = k.toLowerCase();
        if (!kl.includes('mark') && !kl.includes('point') && !kl.includes('ys_obc') && !kl.includes('hidden')) {
          continue;
        }
        const raw = localStorage.getItem(k);
        if (!raw || raw.length < 2) continue;
        try {
          const parsed = JSON.parse(raw);
          collectMarkIds(parsed, mapId);
        } catch (_) {}
      }
    } catch (_) {}
  }

  function collectMarkIds(node, mapId) {
    if (!node) return;
    if (Array.isArray(node)) {
      for (const item of node) {
        if (typeof item === 'number' && Number.isFinite(item) && item > 0) {
          state.markedIds.add(String(item));
        } else if (typeof item === 'string' && /^\d+$/.test(item.trim())) {
          state.markedIds.add(item.trim());
        } else if (item && typeof item === 'object') {
          const pid = item.point_id ?? item.pointId ?? item.spot_id ?? item.id;
          const markedFlag =
            item.is_marked === true ||
            item.marked === true ||
            item.is_hidden === true ||
            item.status === 1 ||
            item.mark_status === 1 ||
            (item.point_id !== undefined && item.status === undefined && item.is_marked === undefined);
          if (pid !== undefined && markedFlag) {
            const s = String(pid).trim();
            if (/^\d+$/.test(s)) state.markedIds.add(s);
          }
        }
      }
      return;
    }
    if (typeof node === 'object') {
      if (node[mapId] && Array.isArray(node[mapId])) {
        collectMarkIds(node[mapId], mapId);
      }
      for (const field of ['marked_point_ids', 'point_ids', 'map_point_ids', 'mark_list', 'list']) {
        if (Array.isArray(node[field])) {
          collectMarkIds(node[field], mapId);
        }
      }
    }
  }

  function schedulePush(force) {
    if (state.pushTimer && !force) return;
    if (state.pushTimer) clearTimeout(state.pushTimer);
    state.pushTimer = setTimeout(() => {
      state.pushTimer = null;
      const mapId = resolveMapId();
      if (window.ipc && typeof window.ipc.postMessage === 'function') {
        try {
          const payload = JSON.stringify({
            type: 'HOYOLAB_MARKS',
            map_id: mapId,
            logged_in: state.loggedIn,
            account_name: state.accountName,
            account_avatar: state.accountAvatar,
            marked_ids: Array.from(state.markedIds),
          });
          if (!force && payload === state.lastPushSig) return;
          window.ipc.postMessage(payload);
          state.lastPushSig = payload;
        } catch (_) {}
      }
    }, 220);
  }

  function ingestJson(url, data, reqBody) {
    if (!data || typeof data !== 'object') return;
    const ul = String(url || '').toLowerCase();
    const d = data.data;
    if (data.retcode === 0 && d && typeof d === 'object') {
      const ui = d.user_info || d.account_info || d;
      const nick = ui && (ui.nickname || ui.account_name || ui.name);
      const av = ui && (ui.avatar_url || ui.avatar || ui.head_img);
      if (
        ul.includes('getuseraccountinfo') ||
        ul.includes('getuserfullinfo') ||
        ul.includes('user/info') ||
        ul.includes('account/auth') ||
        ul.includes('web_login') ||
        ul.includes('point/status') ||
        ul.includes('point_status') ||
        ul.includes('mark_list') ||
        ul.includes('user_mark') ||
        ul.includes('user/map')
      ) {
        state.loggedIn = true;
        if (typeof nick === 'string' && nick.trim()) {
          state.accountName = nick.trim();
        }
        if (typeof av === 'string' && av.trim().startsWith('http')) {
          state.accountAvatar = av.trim();
        }
      }

      if (
        ul.includes('mark') ||
        ul.includes('status') ||
        ul.includes('user/map') ||
        ul.includes('map_user/ys_obc')
      ) {
        if (ul.includes('/unmark') || ul.includes('cancel')) {
          try {
            const parsed = typeof reqBody === 'string' ? JSON.parse(reqBody) : reqBody;
            const pid = parsed && (parsed.point_id || parsed.id);
            if (pid) state.markedIds.delete(String(pid));
          } catch (_) {}
          state.loggedIn = true;
          schedulePush(true);
          return;
        }
        if (ul.includes('/mark') && !ul.includes('mark_list') && !ul.includes('list')) {
          try {
            const parsed = typeof reqBody === 'string' ? JSON.parse(reqBody) : reqBody;
            const pid = parsed && (parsed.point_id || parsed.id);
            if (pid) state.markedIds.add(String(pid));
          } catch (_) {}
          state.loggedIn = true;
          schedulePush(true);
          return;
        }
        const before = state.markedIds.size;
        if (
          ul.includes('mark') ||
          ul.includes('status') ||
          ul.includes('user/map') ||
          d.marked_point_ids ||
          d.point_ids ||
          d.map_point_ids
        ) {
          collectMarkIds(d, String(resolveMapId()));
        } else if (Array.isArray(d.point_list)) {
          for (const p of d.point_list) {
            if (p && (p.is_marked === true || p.status === 1)) {
              const pid = String(p.id || p.point_id || '').trim();
              if (pid) state.markedIds.add(pid);
            }
          }
        }
        if (state.markedIds.size !== before || state.loggedIn) {
          schedulePush(false);
        }
      }
    }
  }

  const origFetch = window.fetch;
  if (typeof origFetch === 'function') {
    window.fetch = async function (...args) {
      const resp = await origFetch.apply(this, args);
      try {
        const url = typeof args[0] === 'string' ? args[0] : (args[0] && args[0].url) || '';
        const reqBody = args[1] && args[1].body;
        if (url.includes('hoyolab.com') || url.includes('hoyoverse.com') || url.includes('mihoyo.com')) {
          resp.clone().json().then((j) => ingestJson(url, j, reqBody)).catch(() => {});
        }
      } catch (_) {}
      return resp;
    };
  }

  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (method, url) {
    this.__ktUrl = String(url || '');
    return origOpen.apply(this, arguments);
  };
  XMLHttpRequest.prototype.send = function (body) {
    this.__ktBody = body;
    this.addEventListener('load', function () {
      try {
        const url = this.__ktUrl || '';
        if (
          (url.includes('hoyolab.com') || url.includes('hoyoverse.com') || url.includes('mihoyo.com')) &&
          this.status >= 200 &&
          this.status < 300
        ) {
          const txt = typeof this.responseText === 'string' ? this.responseText : '';
          if (txt.startsWith('{')) {
            ingestJson(url, JSON.parse(txt), this.__ktBody);
          }
        }
      } catch (_) {}
    });
    return origSend.apply(this, arguments);
  };

  async function probeAccountAndMarks() {
    if (hasAuthCookie() || hasLoggedInDom()) {
      state.loggedIn = true;
    }
    scanLocalStorageMarks();
    const mapId = resolveMapId();
    const endpoints = [
      'https://bbs-api-os.hoyolab.com/community/user/wapi/getUserFullInfo',
      `https://sg-public-api.hoyolab.com/common/map_user/ys_obc/v1/map/point/status?map_id=${mapId}&app_sn=ys_obc`,
      `https://sg-public-api.hoyolab.com/event/ys_obc/map/point/mark_list?map_id=${mapId}&app_sn=ys_obc`,
    ];
    for (const ep of endpoints) {
      try {
        const r = await origFetch.call(window, ep, { credentials: 'include' });
        if (r && r.ok) {
          const j = await r.json();
          ingestJson(ep, j, null);
        }
      } catch (_) {}
    }
    schedulePush(true);
  }

  setInterval(() => {
    const wasLogged = state.loggedIn;
    if (hasAuthCookie() || hasLoggedInDom()) {
      state.loggedIn = true;
    }
    const before = state.markedIds.size;
    scanLocalStorageMarks();
    if (state.loggedIn !== wasLogged || state.markedIds.size !== before) {
      schedulePush(true);
      if (state.loggedIn && !wasLogged) {
        probeAccountAndMarks();
      }
    }
  }, 1500);

  window.addEventListener('hashchange', () => {
    setTimeout(probeAccountAndMarks, 800);
  });
  setTimeout(probeAccountAndMarks, 1800);

  window.__ktProbeNow = probeAccountAndMarks;

  window.__ktSyncMark = function (mapId, pinId, marked) {
    const id = String(pinId);
    if (marked) state.markedIds.add(id);
    else state.markedIds.delete(id);
    schedulePush(true);
    try {
      const ep = marked
        ? 'https://sg-public-api.hoyolab.com/event/ys_obc/map/point/mark'
        : 'https://sg-public-api.hoyolab.com/event/ys_obc/map/point/unmark';
      origFetch.call(window, ep, {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ map_id: Number(mapId), point_id: Number(id) || id, app_sn: 'ys_obc' }),
      }).catch(() => {});
    } catch (_) {}
  };
})();
"#;

#[derive(Debug)]
enum SubprocessEvent {
    Navigate(String),
    ProbeNow,
    SyncMark {
        map_id: i32,
        pin_id: String,
        marked: bool,
    },
    Focus,
    Close,
}

struct ChildHandle {
    child: Child,
    stdin: ChildStdin,
    token: Arc<()>,
    deadline: Option<std::time::Instant>,
}

pub fn start_webview_bridge(core: Arc<AppCore>) -> mpsc::Sender<WebViewCommand> {
    let (cmd_tx, cmd_rx) = mpsc::channel::<WebViewCommand>();
    let _ = thread::Builder::new()
        .name("kt-wv-supervisor".into())
        .spawn(move || run_supervisor(core, cmd_rx));
    cmd_tx
}

fn send_child_line(handle: &mut Option<ChildHandle>, line: &str) -> bool {
    let Some(h) = handle.as_mut() else {
        return false;
    };
    if h.child.try_wait().ok().flatten().is_some() {
        *handle = None;
        return false;
    }
    if writeln!(h.stdin, "{line}").is_err() || h.stdin.flush().is_err() {
        close_child(handle);
        return false;
    }
    true
}

fn close_child(handle: &mut Option<ChildHandle>) {
    if let Some(mut h) = handle.take() {
        let _ = writeln!(h.stdin, "CLOSE");
        let _ = h.stdin.flush();
        let _ = h.child.kill();
        let _ = h.child.wait();
    }
}

fn spawn_login_child(core: &Arc<AppCore>, map_id: i32, silent: bool) -> Option<ChildHandle> {
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.arg("--hoyolab-login").arg(map_id.to_string());
    if silent {
        cmd.arg("--silent");
    }
    cmd.creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            core.set_hoyolab_syncing(false);
            core.set_last_action(format!("Failed to open HoYoLAB sync: {err}"));
            return None;
        }
    };
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let token = Arc::new(());
    let reader_token = Arc::clone(&token);
    let reader_core = Arc::clone(core);
    if thread::Builder::new()
        .name("kt-wv-stdout".into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                reader_core.send_webview_cmd(WebViewCommand::ChildOutput(
                    Arc::clone(&reader_token),
                    Some(line),
                ));
            }
            reader_core.send_webview_cmd(WebViewCommand::ChildOutput(reader_token, None));
        })
        .is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        core.set_hoyolab_syncing(false);
        return None;
    }
    Some(ChildHandle {
        child,
        stdin,
        token,
        deadline: silent.then(|| std::time::Instant::now() + std::time::Duration::from_secs(12)),
    })
}

fn run_supervisor(core: Arc<AppCore>, cmd_rx: mpsc::Receiver<WebViewCommand>) {
    let mut active: Option<ChildHandle> = None;
    loop {
        let cmd = if let Some(end) = active.as_ref().and_then(|h| h.deadline) {
            let remaining = end.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                close_child(&mut active);
                core.set_hoyolab_syncing(false);
                continue;
            }
            match cmd_rx.recv_timeout(remaining) {
                Ok(cmd) => cmd,
                Err(mpsc::RecvTimeoutError::Timeout) => WebViewCommand::Close,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else if let Ok(cmd) = cmd_rx.recv() {
            cmd
        } else {
            break;
        };
        match cmd {
            WebViewCommand::ChildOutput(token, line) => {
                let Some(child) = active.as_ref().filter(|h| Arc::ptr_eq(&h.token, &token)) else {
                    continue;
                };
                if let Some(line) = line {
                    if let Some(payload) = line.strip_prefix(IPC_PREFIX) {
                        if !handle_ipc_message(&core, payload) || child.deadline.is_none() {
                            continue;
                        }
                    } else {
                        if let Some(err) = line.strip_prefix(ERR_PREFIX) {
                            core.set_hoyolab_syncing(false);
                            core.set_last_action(format!("HoYoLAB error: {err}"));
                        } else if let Some(msg) = line.strip_prefix(READY_PREFIX) {
                            core.set_last_action(msg.to_owned());
                        }
                        continue;
                    }
                }
                close_child(&mut active);
                core.set_hoyolab_syncing(false);
            }
            WebViewCommand::OpenHoyolabLogin(map_id) => {
                if active.as_ref().is_some_and(|h| h.deadline.is_some()) {
                    close_child(&mut active);
                    core.set_hoyolab_syncing(false);
                }
                let url = HoyolabMode::hoyolab_url(map_id);
                if send_child_line(&mut active, &format!("OPEN:{url}")) {
                    let _ = send_child_line(&mut active, "PROBE");
                    continue;
                }
                core.set_last_action("Opening HoYoLAB Sign-In window...".to_owned());
                active = spawn_login_child(&core, map_id, false);
            }
            WebViewCommand::SilentSync(map_id) => {
                if send_child_line(&mut active, "PROBE") {
                    core.set_last_action("Syncing HoYoLAB pins...".to_owned());
                    continue;
                }
                core.set_hoyolab_syncing(true);
                core.set_last_action("Syncing HoYoLAB in background...".to_owned());
                active = spawn_login_child(&core, map_id, true);
            }
            WebViewCommand::ProbeSync => {
                let _ = send_child_line(&mut active, "PROBE");
            }
            WebViewCommand::Close => {
                close_child(&mut active);
                core.set_hoyolab_syncing(false);
            }
            WebViewCommand::SyncMark {
                map_id,
                pin_id,
                marked,
            } => {
                let flag = if marked { 1 } else { 0 };
                let _ = send_child_line(&mut active, &format!("MARK:{map_id}:{flag}:{pin_id}"));
            }
        }
    }
    close_child(&mut active);
}

pub fn run_hoyolab_login_subprocess(map_id: i32, silent: bool) {
    let paths = AppPaths::resolve();
    let profile_dir = paths.cache_dir.join("webview2_profile");
    let _ = std::fs::create_dir_all(&profile_dir);

    let event_loop = EventLoopBuilder::<SubprocessEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let _ = thread::Builder::new()
        .name("kt-wv-stdin".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed == "CLOSE" {
                    let _ = proxy.send_event(SubprocessEvent::Close);
                    break;
                }
                if trimmed == "PROBE" {
                    let _ = proxy.send_event(SubprocessEvent::ProbeNow);
                } else if let Some(url) = trimmed.strip_prefix("OPEN:") {
                    let _ = proxy.send_event(SubprocessEvent::Navigate(url.to_owned()));
                    let _ = proxy.send_event(SubprocessEvent::Focus);
                } else if let Some(rest) = trimmed.strip_prefix("MARK:") {
                    let mut parts = rest.splitn(3, ':');
                    if let (Some(mid_s), Some(flag_s), Some(pin_id)) =
                        (parts.next(), parts.next(), parts.next())
                        && let Ok(mid) = mid_s.parse::<i32>()
                    {
                        let _ = proxy.send_event(SubprocessEvent::SyncMark {
                            map_id: mid,
                            pin_id: pin_id.to_owned(),
                            marked: flag_s == "1",
                        });
                    }
                }
            }
            let _ = proxy.send_event(SubprocessEvent::Close);
        });

    let url = HoyolabMode::hoyolab_url(map_id);
    let win = match WindowBuilder::new()
        .with_title("KompasTeyvat — HoYoLAB Account Sign-In")
        .with_inner_size(LogicalSize::new(1120.0, 740.0))
        .with_visible(false)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(err) => {
            println!("{ERR_PREFIX}Failed to create window ({err})");
            let _ = std::io::stdout().flush();
            return;
        }
    };

    let mut web_ctx = WebContext::new(Some(profile_dir));
    let out_lock = Arc::new(Mutex::new(()));
    let out_ipc = Arc::clone(&out_lock);
    let webview = match WebViewBuilder::with_web_context(&mut web_ctx)
        .with_url(&url)
        .with_initialization_script(HOYOLAB_SYNC_JS)
        .with_new_window_req_handler(|_uri| true)
        .with_ipc_handler(move |req| {
            let _g = out_ipc.lock().unwrap_or_else(|e| e.into_inner());
            println!("{IPC_PREFIX}{}", req.body());
            let _ = std::io::stdout().flush();
        })
        .build(&win)
    {
        Ok(wv) => wv,
        Err(err) => {
            println!(
                "{ERR_PREFIX}WebView2 failed to initialize (ensure Edge WebView2 Runtime is installed): {err}"
            );
            let _ = std::io::stdout().flush();
            return;
        }
    };

    if !silent {
        win.set_visible(true);
        let _ = restore_and_focus_hwnd(win.hwnd());
        let _g = out_lock.lock().unwrap_or_else(|e| e.into_inner());
        println!("{READY_PREFIX}HoYoLAB Sign-In window opened");
        let _ = std::io::stdout().flush();
    }

    event_loop.run(move |event, _target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(ev) => match ev {
                SubprocessEvent::Navigate(next_url) => {
                    let _ = webview.load_url(&next_url);
                }
                SubprocessEvent::ProbeNow => {
                    let _ = webview.evaluate_script("window.__ktProbeNow && window.__ktProbeNow();");
                }
                SubprocessEvent::Focus => {
                    win.set_visible(true);
                    let _ = restore_and_focus_hwnd(win.hwnd());
                }
                SubprocessEvent::SyncMark {
                    map_id,
                    pin_id,
                    marked,
                } => {
                    let safe_id = pin_id.replace('\\', "\\\\").replace('\'', "\\'");
                    let js = format!(
                        "window.__ktSyncMark && window.__ktSyncMark({map_id}, '{safe_id}', {});",
                        if marked { "true" } else { "false" }
                    );
                    let _ = webview.evaluate_script(&js);
                }
                SubprocessEvent::Close => {
                    *control_flow = ControlFlow::Exit;
                }
            },
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

fn handle_ipc_message(core: &AppCore, body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    if val.get("type").and_then(Value::as_str) != Some("HOYOLAB_MARKS") {
        return false;
    }
    let Some(map_id) = val
        .get("map_id")
        .and_then(Value::as_i64)
        .and_then(|id| i32::try_from(id).ok())
        .filter(|id| *id > 0)
    else {
        return false;
    };
    let logged_in = val.get("logged_in").and_then(Value::as_bool).unwrap_or(false);
    let account_name = val
        .get("account_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let account_avatar = val
        .get("account_avatar")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let mut marked_ids = HashSet::new();
    if let Some(arr) = val.get("marked_ids").and_then(Value::as_array) {
        for v in arr {
            if let Some(s) = v.as_str()
                && !s.is_empty()
            {
                marked_ids.insert(s.to_owned());
            }
        }
    }
    core.on_hoyolab_sync_marks(map_id, logged_in, account_name, account_avatar, marked_ids);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core::tests::{cleanup, fixture};

    #[test]
    fn stale_output_never_restores_a_closed_session() {
        let core = fixture(21);
        let (tx, rx) = mpsc::channel();
        for map in [-1i64, 0, 2, 7, 9, 34, 36, i64::MAX] {
            let payload = serde_json::json!({
                "type": "HOYOLAB_MARKS",
                "map_id": map,
                "logged_in": true,
                "marked_ids": ["1", "1", "2"]
            }).to_string();
            if map <= 0 || map > i32::MAX as i64 {
                assert!(!handle_ipc_message(&core, &payload));
            }
            tx.send(WebViewCommand::Close).unwrap();
            tx.send(WebViewCommand::ChildOutput(Arc::new(()), Some(format!("{IPC_PREFIX}{payload}")))).unwrap();
        }
        drop(tx);
        run_supervisor(core.clone(), rx);
        assert!(!core.prefs_snapshot().hoyolab_logged_in);
        assert!(core.hoyolab_account_marks.lock().unwrap().is_empty());
        cleanup(&core);
    }
}
