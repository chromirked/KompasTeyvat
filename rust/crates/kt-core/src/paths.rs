use std::path::{Path, PathBuf};

pub const GLOBAL_INDEX_FILENAME: &str = "teyvat_global_index_v4.npz";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeMode {
    Installed,
    Dev,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub mode: RuntimeMode,
    pub config_path: PathBuf,
    pub diagnostics_dir: PathBuf,
    pub data_dir: PathBuf,
    pub tiles_dir: PathBuf,
    pub ug_overlays_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub dev_data_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct PathEnv {
    pub appdata: Option<PathBuf>,
    pub localappdata: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub dev_root_env: Option<PathBuf>,
    pub data_dir_env: Option<PathBuf>,
    pub cargo_manifest_dir: Option<PathBuf>,
    pub exe_path: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
}

impl PathEnv {
    pub fn from_process() -> Self {
        let env_path = |key: &str| -> Option<PathBuf> {
            std::env::var_os(key).and_then(|val| {
                let s = val.to_string_lossy();
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
            })
        };

        let home = env_path("USERPROFILE").or_else(|| env_path("HOME"));
        Self {
            appdata: env_path("APPDATA"),
            localappdata: env_path("LOCALAPPDATA"),
            xdg_data_home: env_path("XDG_DATA_HOME"),
            home,
            dev_root_env: env_path("KOMPASTEYVAT_DEV_ROOT"),
            data_dir_env: env_path("KOMPASTEYVAT_DATA_DIR"),
            cargo_manifest_dir: env_path("CARGO_MANIFEST_DIR"),
            exe_path: std::env::current_exe().ok(),
            cwd: std::env::current_dir().ok(),
        }
    }
}

pub fn resolve_paths() -> AppPaths {
    AppPaths::resolve()
}

impl AppPaths {
    pub fn resolve() -> Self {
        let paths = Self::resolve_with(&PathEnv::from_process());
        migrate_legacy_cv_dataset_if_needed(&paths.data_dir);
        paths
    }

    pub fn resolve_with(env: &PathEnv) -> Self {
        let dev_root = detect_dev_root(env);

        #[cfg(windows)]
        let (user_app_roaming, user_app_local) = {
            let roaming_base = non_empty_path(env.appdata.as_ref())
                .or_else(|| {
                    non_empty_path(env.home.as_ref())
                        .map(|h| h.join("AppData").join("Roaming"))
                })
                .unwrap_or_else(|| PathBuf::from("."));
            let local_base = non_empty_path(env.localappdata.as_ref())
                .or_else(|| non_empty_path(env.appdata.as_ref()))
                .or_else(|| {
                    non_empty_path(env.home.as_ref())
                        .map(|h| h.join("AppData").join("Local"))
                })
                .unwrap_or_else(|| PathBuf::from("."));
            (
                roaming_base.join("KompasTeyvat"),
                local_base.join("KompasTeyvat"),
            )
        };

        #[cfg(not(windows))]
        let (user_app_roaming, user_app_local) = {
            let xdg_base = non_empty_path(env.xdg_data_home.as_ref())
                .or_else(|| {
                    non_empty_path(env.home.as_ref()).map(|h| h.join(".local").join("share"))
                })
                .unwrap_or_else(|| PathBuf::from("."));
            let app = xdg_base.join("kompas-teyvat");
            (app.clone(), app)
        };

        let data_dir =
            non_empty_path(env.data_dir_env.as_ref()).unwrap_or_else(|| user_app_local.join("data"));
        let tiles_dir = user_app_local.join("tiles");
        let ug_overlays_dir = user_app_local.join("ug_overlays");
        let cache_dir = user_app_local.join("cache");

        match dev_root {
            Some(root) => Self {
                mode: RuntimeMode::Dev,
                config_path: root.join("config.json"),
                diagnostics_dir: root.join("scratch").join("diagnostics"),
                data_dir,
                tiles_dir,
                ug_overlays_dir,
                cache_dir,
                dev_data_dir: Some(root.join("data")),
            },
            None => Self {
                mode: RuntimeMode::Installed,
                config_path: user_app_roaming.join("config.json"),
                diagnostics_dir: user_app_roaming.join("diagnostics"),
                data_dir,
                tiles_dir,
                ug_overlays_dir,
                cache_dir,
                dev_data_dir: None,
            },
        }
    }

    pub fn config_dir(&self) -> &Path {
        self.config_path.parent().unwrap_or_else(|| Path::new("."))
    }

    pub fn dev_root(&self) -> Option<&Path> {
        match self.mode {
            RuntimeMode::Dev => self.config_path.parent(),
            RuntimeMode::Installed => None,
        }
    }

    pub fn paimon_cache_path(&self) -> PathBuf {
        self.cache_dir.join("paimon_tpl.npz")
    }

    pub fn global_index_path(&self) -> PathBuf {
        self.cache_dir.join(GLOBAL_INDEX_FILENAME)
    }

    pub fn resolve_data_asset(&self, filename: &str) -> PathBuf {
        if let Some(dev_data) = &self.dev_data_dir {
            let candidate = dev_data.join(filename);
            if candidate.is_file() {
                return candidate;
            }
        }
        let cached = self.data_dir.join(filename);
        if cached.is_file() {
            return cached;
        }
        if let Some(dev_data) = &self.dev_data_dir {
            return dev_data.join(filename);
        }
        cached
    }
}

fn migrate_legacy_cv_dataset_if_needed(target_data_dir: &Path) {
    let required = [
        "multimap_v4.json",
        "terrain_n2_v4.npz",
        "cave_masks_v4.npz",
        "manifest.json",
    ];
    if target_data_dir.join("multimap_v4.json").is_file()
        && target_data_dir.join("terrain_n2_v4.npz").is_file()
    {
        return;
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let legacy = local.join("GenshinHelper").join("data");
    if !legacy.join("multimap_v4.json").is_file() {
        return;
    }
    let _ = std::fs::create_dir_all(target_data_dir);
    for name in required {
        let src = legacy.join(name);
        let dst = target_data_dir.join(name);
        if src.is_file() && !dst.is_file() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
}

fn non_empty_path(path: Option<&PathBuf>) -> Option<PathBuf> {
    path.and_then(|p| {
        let s = p.to_string_lossy();
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
    })
}

fn has_component_ci(path: &Path, target: &str) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(target)
    })
}

fn find_repo_root(start: &Path) -> Option<PathBuf> {
    let base = if start.is_file() {
        start.parent()?
    } else {
        start
    };
    for ancestor in base.ancestors() {
        if ancestor.parent().is_none() {
            continue;
        }
        if ancestor.join("rust").join("Cargo.toml").is_file()
            && ancestor.join("build.ps1").is_file()
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn detect_dev_root(env: &PathEnv) -> Option<PathBuf> {
    if env.exe_path.as_ref().is_some_and(|p| {
        has_component_ci(p, "dist")
            || has_component_ci(p, "Program Files")
            || has_component_ci(p, "Program Files (x86)")
    }) {
        return None;
    }
    if let Some(explicit) = non_empty_path(env.dev_root_env.as_ref()) {
        return Some(explicit);
    }
    let is_cargo_built = non_empty_path(env.cargo_manifest_dir.as_ref()).is_some()
        || env.exe_path.as_ref().is_some_and(|p| {
            has_component_ci(p, "target")
                || has_component_ci(p, "CargoTarget")
                || has_component_ci(p, "deps")
        });
    if is_cargo_built {
        if let Some(manifest_dir) = non_empty_path(env.cargo_manifest_dir.as_ref())
            && let Some(root) = find_repo_root(&manifest_dir)
        {
            return Some(root);
        }
        if let Some(cwd) = non_empty_path(env.cwd.as_ref())
            && let Some(root) = find_repo_root(&cwd)
        {
            return Some(root);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_mode_uses_kompasteyvat_dirs() {
        let env = PathEnv {
            appdata: Some(PathBuf::from(r"X:\Roaming")),
            localappdata: Some(PathBuf::from(r"X:\Local")),
            home: Some(PathBuf::from(r"X:\Home")),
            exe_path: Some(PathBuf::from(r"X:\dist\KompasTeyvat.exe")),
            ..PathEnv::default()
        };
        let paths = AppPaths::resolve_with(&env);
        assert_eq!(paths.mode, RuntimeMode::Installed);
        #[cfg(windows)]
        {
            assert_eq!(
                paths.data_dir,
                PathBuf::from(r"X:\Local\KompasTeyvat\data")
            );
            assert_eq!(
                paths.cache_dir,
                PathBuf::from(r"X:\Local\KompasTeyvat\cache")
            );
        }
    }
}
