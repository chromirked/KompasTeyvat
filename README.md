# KompasTeyvat

[![English](docs/lang-en.svg)](README.md) [![Bahasa Indonesia](docs/lang-id.svg)](README-ID.md)

KompasTeyvat shows **HoYoLAB Interactive Map** pins on the Genshin Impact map and minimap on Windows. Pick a material, plan a farming route, and check location photos without switching windows. You can start without signing in.

**[Download for Windows x64](https://github.com/chromirked/KompasTeyvat/releases/latest/download/KompasTeyvat-Windows-x64.zip)** · [Release notes](https://github.com/chromirked/KompasTeyvat/releases) · [Watch the 60-second demo](https://github.com/chromirked/KompasTeyvat/releases/download/v1.0.0/KompasTeyvat-Showcase-v2.mp4)

[![Choosing pins, following Mualani’s farming route and opening a Guide Card](docs/demo.gif)](https://github.com/chromirked/KompasTeyvat/releases/download/v1.0.0/KompasTeyvat-Showcase-v2.mp4)

*Click the preview to open the full video with sound. The desktop demo uses sample progress.*

## Getting started

1. Extract the entire ZIP to a writable folder. Keep `KompasTeyvat.exe` and `WebView2Loader.dll` together.
2. Run `KompasTeyvat.exe` and select **Yes** in the Windows administrator prompt. If you select **No**, the app shows instructions and exits. To try again, right-click the EXE and choose **Run as administrator**. Wait for the initial map download.
3. Choose **Profile → Local** to play without linking an account. Open **Exploration** and select a map and pin categories.
4. Open Genshin Impact and press `M`. To plan a route, open **Farming**, choose a character and materials, then activate the route.

## How the overlay works and what it means for your account

**KompasTeyvat tracks the visible map without reading or writing game memory or injecting DLLs.** It runs as a separate Windows application. When you move or zoom the map, it matches landmarks in captured images to map data on your PC and redraws the pins in its own transparent window.

| Question | What the code does |
| --- | --- |
| How does it find the game? | [Windows capture](rust/crates/kt-win32/src/capture.rs) checks window and process information, such as the executable name. [Tracking](rust/crates/kt-app/src/tracking.rs) analyzes screen images locally. It does not extract coordinates from the game's memory. |
| Why is there a DLL in the ZIP? | `WebView2Loader.dll` loads the browser component for the [HoYoLAB sign-in window](rust/crates/kt-app/src/webview_bridge.rs). KompasTeyvat does not inject this DLL or other code into Genshin Impact. |
| Does it change the game? | The [map](rust/crates/kt-hud/src/mmap_overlay.rs) and [minimap](rust/crates/kt-hud/src/radar_map.rs) overlays draw in separate windows. They do not patch game files. The optional [borderless launcher](rust/crates/kt-win32/src/game_settings.rs) starts the installed game with display arguments. |
| Does it play for me? | No. [Windows hotkeys](rust/crates/kt-win32/src/hotkey.rs) control the companion. Route progression changes the next suggested target. You still move, teleport and collect items yourself. |

### Account access and privacy

| Mode | Data and access |
| --- | --- |
| **Local** | No sign-in required. Pin marks stay on your PC. Catalogs, icons and map data still require internet access. |
| **Account** | The app opens [HoYoLAB](https://act.hoyolab.com/ys/app/interactive-map/index.html) in a separate WebView2 process with its own browser profile. It uses your signed-in session to read and sync pins, including requests to mark or unmark pins on your account map. |
| **Updates** | The [updater](rust/crates/kt-app/src/updater.rs) checks GitHub over HTTPS and downloads packages only after you agree. It uses a separate client without HoYoLAB cookies. |

KompasTeyvat has no password form of its own. Its [sync script](rust/crates/kt-app/src/webview_bridge.rs) runs inside the WebView2 page. It checks cookies and local storage for signs of a login and reads the page's network responses. The sync message to the desktop app contains login status, map ID, account name, avatar URL and marked pin IDs. It does not include your password or cookie values. Choose **Local** if you prefer not to give the companion access to a signed-in session.

By default, preferences, progress and synced profile data are stored in `%LOCALAPPDATA%\KompasTeyvat\cache\overlay_state\progress.json`. Session cookies can persist in `cache\webview2_profile`. Keep the cache private. On shared PCs, use **Profile → Sign Out** to request deletion of the local profile. Switching to Local alone keeps the session. See [how sign-out and sync work](rust/crates/kt-app/src/app_core.rs).

## Features

- **Exploration** lets you filter pins by map and category. Click a tile to toggle visibility. Click the star or right-click to save a favorite for that map.
- **Map and minimap** follow panning and zooming, with optional fading during fast drags. The minimap supports both North-Up and Follow View.
- **Farming** uses the character and ascension material catalog from `gi.yatta.moe`. Select local specialties, mob drops or world bosses.
- **Guide Cards** show HoYoLAB instructions below the location photo. If the selected language has no text, the card checks the other language and labels the result **EN** or **ID**. Some pins only have a photo.
- **Progress** counts collected pins by category. Account mode combines local and synced marks.
- **Settings** lets you switch the interface and catalog between English and Indonesian.
- **Tracking status** shows coordinates and floor information when you hover over the status in the top bar.

## Keyboard and mouse shortcuts

The map and minimap highlight one nearby, unmarked collectible from your enabled Oculus categories. This includes Crimson Agate, Lumenspar, Plume of Purifying Light and Spirit Carp. The ring moves to the next eligible pin after you mark one.

- **Solid purple ring (up to 65 m)** — `Alt + F` marks this pin and `Alt + H` opens its guide.
- **Dashed purple ring (over 65 m, up to 120 m)** — `Alt + H` opens its guide. Move closer to mark it. Pressing `Alt + F` now can mark a different nearby pin.
- Each shortcut falls back to other enabled pins when no collectible is in its range.

| Shortcut | Action |
| --- | --- |
| `Alt + M` | Toggle pins on the full map |
| <kbd>Alt</kbd> + <kbd>&#96;</kbd> | Toggle minimap pins |
| `Alt + H` | Open the target's Guide Card within 120 m or close the current card |
| `Alt + N` | Show the next tip or photo |
| `Alt + F` | Mark the target within 65 m |
| `Alt + T` | Undo the last mark |
| `Shift + Left click` | Open the Guide Card under the cursor on the full map |
| `Shift + Right click` | Mark the pin under the cursor on the full map |

## Updates

KompasTeyvat checks GitHub for stable releases on startup and every six hours while the window is active. You can also choose **Settings → Check for updates**. If the app is in the tray, reopen the window to see the prompt.

- **Update and restart** downloads the ZIP and signature. The app verifies the version and Ed25519 signature before replacing the EXE and restarting. It saves the previous executable as `KompasTeyvat-<version>.previous`.
- **Later** postpones that version for this session. Newer releases can still trigger a prompt. You can return to Settings to update earlier.
- If verification fails, the loader changes or the folder is locked, exit through the tray and get a fresh ZIP from [GitHub Releases](https://github.com/chromirked/KompasTeyvat/releases). Discard any file that failed verification.

## Recording with OBS

Add **Display Capture** for your game monitor above Game Capture or Window Capture. Check the preview for the map, minimap and Guide Card. The whole display is captured, including notifications and any visible UID.

## Build from source

Run the following in PowerShell from the repository root.

```powershell
.\build.ps1
```

The output is `dist\KompasTeyvat.exe` alongside `dist\WebView2Loader.dll`.
