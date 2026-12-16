use crate::{app_core::AppCore, progress::CatalogLang, ui::tr};
use ed25519_dalek::{Signature, VerifyingKey};
use eframe::egui;
use semver::Version;
use serde::Deserialize;
use std::{
    io::{Cursor, Read, Write},
    path::Path,
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

const KEY: &[u8; 32] = include_bytes!("../../../../assets/update.pub");
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "chromirked/KompasTeyvat";
const ZIP: &str = "KompasTeyvat-Windows-x64.zip";
const EXE: &str = "KompasTeyvat.exe";
const DLL: &str = "WebView2Loader.dll";
const MAX: u64 = 96 * 1024 * 1024;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
}

fn candidate(r: Release, current: &Version) -> Result<Option<Version>> {
    if r.draft || r.prerelease {
        return Ok(None);
    }
    let version = Version::parse(r.tag_name.strip_prefix('v').ok_or("invalid release tag")?)?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || !version.cmp_precedence(current).is_gt()
    {
        return Ok(None);
    }
    Ok(Some(version))
}

fn bounded(input: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err("invalid size".into());
    }
    Ok(bytes)
}
fn fetch(url: String, limit: u64) -> Result<Vec<u8>> {
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(if limit == MAX { 120 } else { 20 }))
        .user_agent(concat!("KompasTeyvat/", env!("CARGO_PKG_VERSION")))
        .build()?;
    bounded(client.get(url).send()?.error_for_status()?, limit)
}
fn check() -> Result<Option<Version>> {
    let body = fetch(
        format!("https://api.github.com/repos/{REPO}/releases/latest"),
        1024 * 1024,
    )?;
    let release: Release = serde_json::from_slice(&body)?;
    let complete = [ZIP.to_owned(), format!("{ZIP}.sig")]
        .iter()
        .all(|name| release.assets.iter().any(|a| a.name == *name));
    let v = candidate(release, &Version::parse(CURRENT)?)?;
    if v.is_some() && !complete {
        return Err("missing signed assets".into());
    }
    Ok(v)
}
fn verify(key: &[u8; 32], v: &Version, archive: &[u8], sig: &[u8]) -> Result<()> {
    let mut message = format!("KompasTeyvat/v{v}\n").into_bytes();
    message.extend_from_slice(archive);
    VerifyingKey::from_bytes(key)?.verify_strict(&message, &Signature::from_slice(sig)?)?;
    Ok(())
}
fn unpack(bytes: Vec<u8>, loader: &[u8]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    if bounded(zip.by_name(DLL)?, 8 * 1024 * 1024)? != loader {
        return Err("loader changed, install full ZIP".into());
    }
    let exe = bounded(zip.by_name(EXE)?, MAX)?;
    if !exe.starts_with(b"MZ") {
        return Err("invalid executable".into());
    }
    Ok(exe)
}
fn download(v: &Version) -> Result<Vec<u8>> {
    let url = format!("https://github.com/{REPO}/releases/download/v{v}/{ZIP}");
    let sig = fetch(format!("{url}.sig"), 64)?;
    let bytes = fetch(url, MAX)?;
    verify(KEY, v, &bytes, &sig)?;
    let loader = std::env::current_exe()?.with_file_name(DLL);
    unpack(
        bytes,
        &bounded(std::fs::File::open(loader)?, 8 * 1024 * 1024)?,
    )
}
fn install(path: &Path, data: &[u8]) -> Result<()> {
    if path.file_name() != Some(std::ffi::OsStr::new(EXE)) {
        return Err("unexpected executable name".into());
    }
    let mut next = tempfile::NamedTempFile::new_in(path.parent().ok_or("missing parent")?)?;
    next.write_all(data)?;
    next.as_file().sync_all()?;
    let backup = path.with_file_name(format!("KompasTeyvat-{CURRENT}.previous"));
    if backup.try_exists()? {
        return Err("backup already exists".into());
    }
    std::fs::rename(path, &backup)?;
    if let Err(err) = next.persist_noclobber(path) {
        std::fs::rename(backup, path)?;
        return Err(err.error.into());
    }
    Ok(())
}

enum Event {
    Checked(Option<Version>),
    Verified(Vec<u8>),
    Error,
}
#[derive(Default)]
pub(crate) struct Updater {
    rx: Option<mpsc::Receiver<Event>>,
    next: Option<Instant>,
    latest: Option<Version>,
    postponed: Option<Version>,
    prompt: bool,
    installing: bool,
    failed: bool,
}
impl Updater {
    fn spawn(&mut self, ctx: &egui::Context, version: Option<Version>) {
        if self.rx.is_some() {
            return;
        }
        self.installing = version.is_some();
        self.failed = false;
        self.next = Some(Instant::now() + Duration::from_secs(6 * 3600));
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match version {
                Some(v) => download(&v).map(Event::Verified),
                None => check().map(Event::Checked),
            };
            let event = result.unwrap_or_else(|e| {
                tracing::warn!("Update: {e}");
                Event::Error
            });
            let _ = tx.send(event);
            ctx.request_repaint();
        });
    }
    fn accept_check(&mut self, v: Option<Version>) {
        self.prompt = v.is_some() && self.postponed != v;
        self.latest = v;
    }
    pub(crate) fn tick(&mut self, ctx: &egui::Context, core: &AppCore, lang: CatalogLang) {
        if let Some(rx) = &self.rx {
            let event = match rx.try_recv() {
                Ok(ev) => Some(ev),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Event::Error),
            };
            if let Some(event) = event {
                self.rx = None;
                self.installing = false;
                match event {
                    Event::Checked(v) => self.accept_check(v),
                    Event::Verified(data) => {
                        match std::env::current_exe()
                            .map_err(Into::into)
                            .and_then(|p| install(&p, &data))
                        {
                            Ok(()) => {
                                self.prompt = false;
                                core.restart_requested.store(true, Ordering::Release);
                                core.request_quit();
                                return;
                            }
                            Err(e) => {
                                tracing::warn!("Install: {e}");
                                self.failed = true;
                            }
                        }
                    }
                    Event::Error => self.failed = true,
                }
            }
        }
        if !cfg!(test) && !self.prompt && self.next.is_none_or(|t| Instant::now() >= t) {
            self.spawn(ctx, None);
        }
        if !self.prompt {
            return;
        }
        let Some(v) = self.latest.clone() else { return };
        egui::Modal::new(egui::Id::new("release_available")).show(ctx, |ui| {
            ui.set_width(374.0);
            ui.heading(tr(lang, "Update available", "Pembaruan tersedia"));
            ui.label(format!("KompasTeyvat   v{CURRENT}  →  v{v}"));
            ui.add_space(8.0);
            if self.installing {
                ui.spinner();
                ui.label(tr(
                    lang,
                    "Downloading and verifying…",
                    "Mengunduh dan memverifikasi…",
                ));
                return;
            }
            if self.failed {
                ui.label(tr(
                    lang,
                    "Update failed. Retry or install the full ZIP from GitHub.",
                    "Pembaruan gagal. Coba lagi atau pasang ZIP lengkap dari GitHub.",
                ));
            } else {
                ui.label(tr(
                    lang,
                    "Download the signed update and restart KompasTeyvat?",
                    "Unduh pembaruan bertanda tangan dan mulai ulang KompasTeyvat?",
                ));
            }
            ui.hyperlink_to(
                tr(lang, "Release notes", "Catatan rilis"),
                format!("https://github.com/{REPO}/releases/tag/v{v}"),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(tr(lang, "Update and restart", "Perbarui dan mulai ulang"))
                    .clicked()
                {
                    self.spawn(ctx, Some(v.clone()));
                }
                if ui.button(tr(lang, "Later", "Nanti")).clicked() {
                    self.postponed = Some(v);
                    self.prompt = false;
                }
            });
        });
    }
    pub(crate) fn settings(&mut self, ui: &mut egui::Ui, lang: CatalogLang) {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("KompasTeyvat v{CURRENT}"));
            if self.rx.is_some() {
                ui.spinner();
            } else if let Some(v) = &self.latest {
                if ui
                    .button(format!("{} v{v}", tr(lang, "Update", "Perbarui")))
                    .clicked()
                {
                    self.prompt = true;
                }
            } else if self.failed {
                ui.label(tr(
                    lang,
                    "Could not check releases",
                    "Gagal memeriksa rilis",
                ));
            } else if self.next.is_some() {
                ui.label(tr(lang, "Up to date", "Versi terbaru"));
            }
            if ui
                .add_enabled(
                    self.rx.is_none(),
                    egui::Button::new(tr(lang, "Check for updates", "Cek pembaruan")),
                )
                .clicked()
            {
                self.postponed = None;
                self.spawn(ui.ctx(), None);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn only_newer_stable_versions_prompt() {
        let current = Version::parse("1.9.1").unwrap();
        for (tag, new) in [
            ("v1.9.0", false),
            ("v1.9.1", false),
            ("v1.9.2", true),
            ("v1.10.0", true),
            ("v2.0.0", true),
            ("v2.0.0-beta.2", false),
            ("v2.0.0+foo", false),
        ] {
            for draft in [false, true] {
                for prerelease in [false, true] {
                    let release = Release {
                        tag_name: tag.into(),
                        draft,
                        prerelease,
                        assets: vec![],
                    };
                    assert_eq!(
                        candidate(release, &current).unwrap().is_some(),
                        new && !draft && !prerelease
                    );
                }
            }
        }
    }
    #[test]
    fn later_suppresses_only_that_version_in_current_session() {
        let mut u = Updater::default();
        u.postponed = Some(Version::new(1, 1, 0));
        u.accept_check(u.postponed.clone());
        assert!(!u.prompt);
        u.accept_check(Some(Version::new(1, 2, 0)));
        assert!(u.prompt);
        assert!(!u.installing && u.rx.is_none());
    }
    #[test]
    fn signature_binds_version_and_content() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let sig = key.sign(b"KompasTeyvat/v1.2.0\nabc").to_bytes();
        let public = key.verifying_key().to_bytes();
        let v = Version::new(1, 2, 0);
        assert!(verify(&public, &v, b"abc", &sig).is_ok());
        assert!(verify(&public, &v, b"abd", &sig).is_err());
        assert!(verify(&public, &Version::new(1, 3, 0), b"abc", &sig).is_err());
        assert!(verify(KEY, &v, b"abc", &sig).is_err());
        for len in 0..64 {
            assert!(verify(&public, &v, b"abc", &sig[..len]).is_err());
        }
    }
    #[test]
    fn replacement_preserves_backup_and_fails_closed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(EXE);
        std::fs::write(&path, b"old").unwrap();
        install(&path, b"new").unwrap();
        assert!(install(&path, b"oops").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(
            std::fs::read(path.with_file_name(format!("KompasTeyvat-{CURRENT}.previous"))).unwrap(),
            b"old"
        );
    }
    #[test]
    fn limits_and_loader_match_are_enforced() {
        for size in 0..20 {
            assert_eq!(
                bounded(&vec![1u8; size][..], 8).is_ok(),
                (1..=8).contains(&size)
            );
        }
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [(DLL, "loader"), (EXE, "MZtest")] {
            z.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        let bytes = z.finish().unwrap().into_inner();
        assert!(unpack(bytes.clone(), b"other").is_err());
        assert_eq!(unpack(bytes, b"loader").unwrap(), b"MZtest");
    }
    #[test]
    fn verify_local_distribution_when_supplied() {
        let Some(path) = std::env::var_os("KT_VERIFY_PACKAGE") else {
            return;
        };
        let path = std::path::PathBuf::from(path);
        let zip = std::fs::read(&path).unwrap();
        let sig = std::fs::read(path.with_extension("zip.sig")).unwrap();
        verify(KEY, &Version::parse(CURRENT).unwrap(), &zip, &sig).unwrap();
        let dir = path.parent().unwrap().join("extracted");
        assert_eq!(
            unpack(zip, &std::fs::read(dir.join(DLL)).unwrap()).unwrap(),
            std::fs::read(dir.join(EXE)).unwrap()
        );
    }
}
