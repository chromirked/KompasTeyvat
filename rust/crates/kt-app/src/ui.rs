use crate::app_core::{AppCore, KNOWN_MAPS, WebViewCommand};
use crate::progress::{CatalogLang, HoyolabMode, OverlayPrefs};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Margin, RichText, Stroke, TextureHandle,
    TextureOptions, Vec2, ViewportCommand,
};
use kt_net::farming::MaterialKind;
use kt_net::public_pins::PinCategory;
use kt_win32::game_settings::launch_genshin_borderless;
use kt_win32::runtime::trim_process_memory;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/app_icon.png");

const BG_BASE: Color32 = Color32::from_rgb(9, 9, 15);
const BG_SIDEBAR: Color32 = Color32::from_rgb(16, 14, 25);
const SURFACE_CARD: Color32 = Color32::from_rgb(23, 20, 33);
const SURFACE_HOVER: Color32 = Color32::from_rgb(40, 32, 61);
const BORDER_HAIRLINE: Color32 = Color32::from_rgb(53, 46, 72);
const AMETHYST: Color32 = Color32::from_rgb(169, 131, 255);
const LAVENDER: Color32 = Color32::from_rgb(201, 174, 255);
const FOREGROUND: Color32 = Color32::from_rgb(243, 240, 250);
const TEXT_MUTED: Color32 = Color32::from_rgb(164, 156, 184);
const SAGE_OK: Color32 = Color32::from_rgb(94, 186, 148);
const AMBER_WARN: Color32 = Color32::from_rgb(224, 171, 88);
const CRIMSON_ERR: Color32 = Color32::from_rgb(218, 108, 104);

const MAX_UI_TEXTURES: usize = 64;
const MAX_DECODES_PER_FRAME: usize = 2;

#[inline]
pub(crate) const fn tr(lang: CatalogLang, en: &'static str, id: &'static str) -> &'static str {
    match lang {
        CatalogLang::En => en,
        CatalogLang::Id => id,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    MapFilter,
    Farming,
    OverlayHotkey,
    Profile,
    Progress,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinViewFilter {
    All,
    ActiveOnly,
    IncompleteOnly,
    Favorites,
}

struct CachedMarkCounts {
    map_id: i32,
    lang: CatalogLang,
    mark_gen: u64,
    bundle: std::sync::Weak<kt_net::public_pins::MapPinBundle>,
    per_cat: BTreeMap<i32, usize>,
}

pub struct KompasAppUi {
    updater: crate::updater::Updater,
    core: Arc<AppCore>,
    tab: ActiveTab,
    search_pin: String,
    group: String,
    pin_view: PinViewFilter,
    search_char: String,
    element_filter: String,
    selected_char_id: Option<String>,
    status_banner: Option<(String, bool)>,
    confirm_reset: bool,
    hidden_to_tray: bool,
    emblem_tex: Option<TextureHandle>,
    url_textures: HashMap<String, TextureHandle>,
    url_tex_order: VecDeque<String>,
    decodes_this_frame: usize,
    mark_counts_cache: Option<CachedMarkCounts>,
}

impl KompasAppUi {
    pub fn new(cc: &eframe::CreationContext<'_>, core: Arc<AppCore>) -> Self {
        apply_amethyst_theme(&cc.egui_ctx);
        core.register_ui_context(cc.egui_ctx.clone());
        let emblem_tex = decode_egui_texture(&cc.egui_ctx, "kt_emblem", APP_ICON_PNG, 72);
        Self {
            updater: Default::default(),
            core,
            tab: ActiveTab::MapFilter,
            search_pin: String::new(),
            group: String::new(),
            pin_view: PinViewFilter::All,
            search_char: String::new(),
            element_filter: "All".to_owned(),
            selected_char_id: None,
            status_banner: None,
            confirm_reset: false,
            hidden_to_tray: false,
            emblem_tex,
            url_textures: HashMap::new(),
            url_tex_order: VecDeque::new(),
            decodes_this_frame: 0,
            mark_counts_cache: None,
        }
    }

    fn clear_url_textures(&mut self) {
        self.url_textures.clear();
        self.url_tex_order.clear();
    }

    fn get_or_load_url_tex(
        &mut self,
        ctx: &egui::Context,
        url: &str,
        max_dim: u32,
    ) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if let Some(tex) = self.url_textures.get(url) {
            return Some(tex.clone());
        }
        if self.decodes_this_frame >= MAX_DECODES_PER_FRAME {
            return None;
        }
        let bytes = self.core.icon_cache.get_url_bytes_or_request(url)?;
        self.decodes_this_frame += 1;
        let tex = decode_egui_texture(ctx, url, &bytes, max_dim)?;
        if self.url_textures.len() >= MAX_UI_TEXTURES
            && let Some(old) = self.url_tex_order.pop_front()
        {
            self.url_textures.remove(&old);
        }
        self.url_tex_order.push_back(url.to_owned());
        self.url_textures.insert(url.to_owned(), tex.clone());
        Some(tex)
    }

    fn ensure_mark_counts(
        &mut self,
        map_id: i32,
        lang: CatalogLang,
        prefs: &OverlayPrefs,
        bundle: &Arc<kt_net::public_pins::MapPinBundle>,
    ) {
        let mark_gen = self.core.mark_generation();
        let valid = self.mark_counts_cache.as_ref().is_some_and(|c| {
            c.map_id == map_id
                && c.lang == lang
                && c.mark_gen == mark_gen
                && c.bundle.ptr_eq(&Arc::downgrade(bundle))
        });
        if valid {
            return;
        }
        let local_marks = prefs.marked_pins.get(&map_id);
        let acct_marks = if prefs.mode == HoyolabMode::LoginSync {
            self.core.account_marks_for_map(map_id)
        } else {
            None
        };
        let mut per_cat: BTreeMap<i32, usize> = BTreeMap::new();
        if local_marks.is_some() || acct_marks.is_some() {
            for pin in &bundle.pins {
                let marked = local_marks.is_some_and(|m| m.contains(&pin.id))
                    || acct_marks.as_ref().is_some_and(|m| m.contains(&pin.id));
                if marked {
                    *per_cat.entry(pin.label_id).or_insert(0) += 1;
                }
            }
        }
        self.mark_counts_cache = Some(CachedMarkCounts {
            map_id,
            lang,
            mark_gen,
            per_cat,
            bundle: Arc::downgrade(bundle),
        });
    }
}

fn decode_egui_texture(
    ctx: &egui::Context,
    name: &str,
    bytes: &[u8],
    max_dim: u32,
) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = if img.width() > max_dim || img.height() > max_dim {
        img.thumbnail(max_dim, max_dim)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(name, color, TextureOptions::LINEAR))
}

fn apply_amethyst_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let family = egui::FontFamily::Name("title".into());
    let mut faces = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\georgia.ttf") {
        fonts
            .font_data
            .insert("Georgia".into(), egui::FontData::from_owned(bytes).into());
        faces.insert(0, "Georgia".into());
    }
    fonts.families.insert(family, faces);
    ctx.set_fonts(fonts);
    ctx.style_mut(|style| {
        style.animation_time = 0.15;
        style.spacing.button_padding = Vec2::new(10.0, 6.0);
        style.spacing.item_spacing = Vec2::new(10.0, 7.0);
        style.spacing.interact_size.y = 27.0;
    });
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = BG_BASE;
    visuals.extreme_bg_color = Color32::from_rgb(13, 11, 21);
    visuals.widgets.noninteractive.bg_fill = SURFACE_CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, FOREGROUND);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(40, 33, 58);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, FOREGROUND);
    visuals.widgets.hovered.bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, AMETHYST);
    visuals.widgets.active.bg_fill = Color32::from_rgb(70, 46, 111);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, LAVENDER);
    visuals.selection.bg_fill = Color32::from_rgb(78, 54, 123);
    visuals.selection.stroke = Stroke::new(1.0_f32, LAVENDER);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.weak_bg_fill = widget.bg_fill;
        widget.corner_radius = CornerRadius::same(7);
    }
    ctx.set_visuals(visuals);
}

fn category_grid(width: f32, gap: f32) -> (usize, f32) {
    let cols = ((width / 170.0).floor() as usize).max(1);
    let available = width - (cols - 1) as f32 * gap - 18.0;
    (cols, (available / cols as f32).clamp(0.0, 260.0))
}

fn character_width(width: f32) -> f32 {
    (width * 0.42).clamp(220.0, 290.0)
}

fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(SURFACE_CARD)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::same(12))
}

fn apply_preset(cats: &[PinCategory], preset: &str) -> Vec<i32> {
    let mut ids = Vec::new();
    for c in cats {
        let g = c.group_name.to_ascii_lowercase();
        let n = c.name.to_ascii_lowercase();
        let matched = match preset {
            "chest" => {
                g.contains("chest")
                    || g.contains("peti")
                    || n.contains("chest")
                    || n.contains("peti")
            }
            "oculus" => {
                g.contains("ocul")
                    || n.contains("oculus")
                    || n.contains("agate")
                    || n.contains("lumenspar")
                    || n.contains("plume")
                    || n.contains("spirit carp")
            }
            "puzzle" => {
                n.contains("seelie")
                    || n.contains("challenge")
                    || n.contains("tantangan")
                    || n.contains("monetoo")
                    || n.contains("puzzle")
            }
            "shrine" => n.contains("shrine") || n.contains("kuil"),
            _ => false,
        };
        if matched {
            ids.push(c.id);
        }
    }
    ids
}

impl eframe::App for KompasAppUi {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.core.capture_main_hwnd_if_missing();
        self.decodes_this_frame = 0;

        if self.core.quit_requested.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self
            .core
            .show_window_requested
            .swap(false, Ordering::AcqRel)
        {
            self.hidden_to_tray = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            let min_tray = self.core.prefs_snapshot().minimize_to_tray;
            if min_tray && !self.core.quit_requested.load(Ordering::Acquire) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.hidden_to_tray = true;
                self.clear_url_textures();
                self.core.icon_cache.clear_ram_cache();
                trim_process_memory();
                return;
            }
        }

        if self.hidden_to_tray {
            return;
        }

        let telemetry = self
            .core
            .telemetry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let prefs = self.core.prefs_snapshot();

        let lang = prefs.catalog_lang;
        egui::TopBottomPanel::top("brand")
            .frame(
                egui::Frame::NONE
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.emblem_tex {
                        ui.image((tex.id(), Vec2::splat(36.0)));
                    }
                    ui.label(
                        RichText::new("KompasTeyvat")
                            .strong()
                            .size(17.0)
                            .color(FOREGROUND),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut mmap_on = prefs.mmap_pins_enabled;
                        if overlay_switch(ui, tr(lang, "Map (M)", "Peta (M)"), &mut mmap_on) {
                            let mut p =
                                self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                            p.prefs.mmap_pins_enabled = mmap_on;
                            p.save();
                            if !mmap_on && self.core.active_guide_card().is_none() {
                                self.core.mmap_overlay.hide();
                            }
                        }
                        let mut mm_on = prefs.minimap_pins_enabled;
                        if overlay_switch(ui, "Minimap", &mut mm_on) {
                            let mut p =
                                self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                            p.prefs.minimap_pins_enabled = mm_on;
                            p.save();
                            if !mm_on {
                                self.core.hide_minimap();
                            }
                        }
                        let (badge_txt, badge_col) = if !telemetry.dataset_ready {
                            (tr(lang, "Preparing CV...", "Menyiapkan CV..."), AMBER_WARN)
                        } else if telemetry.map_open {
                            (tr(lang, "Map (M) Open", "Map (M) Terbuka"), LAVENDER)
                        } else if telemetry.game_found {
                            (tr(lang, "Tracking Active", "Tracking Aktif"), SAGE_OK)
                        } else {
                            (
                                tr(lang, "Waiting for Genshin", "Menunggu Genshin"),
                                TEXT_MUTED,
                            )
                        };

                        ui.colored_label(badge_col, badge_txt).on_hover_ui(|ui| {
                            let pos = match (telemetry.world_x, telemetry.world_y) {
                                (Some(x), Some(y)) => {
                                    let floor = if telemetry.is_underground {
                                        format!(
                                            "{} ({})",
                                            tr(lang, "Underground", "Bawah Tanah"),
                                            telemetry.floor_name
                                        )
                                    } else {
                                        tr(lang, "Surface", "Permukaan").to_owned()
                                    };
                                    format!(
                                        "Pos ({x:.0}, {y:.0})\n{floor} · {} {}",
                                        telemetry.visible_mmap_pins,
                                        tr(lang, "pins", "pin")
                                    )
                                }
                                _ => telemetry.dataset_status.clone(),
                            };
                            ui.label(RichText::new(pos).size(10.5).color(TEXT_MUTED));
                            if !telemetry.last_action_msg.is_empty() {
                                ui.label(
                                    RichText::new(&telemetry.last_action_msg)
                                        .size(10.5)
                                        .color(AMETHYST),
                                );
                            }
                        });
                    });
                });
            });
        egui::SidePanel::left("navigation")
            .resizable(false)
            .exact_width(68.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(12, 18)),
            )
            .show(ctx, |ui| self.navigation(ui, lang));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG_BASE)
                    .inner_margin(Margin::symmetric(26, 10)),
            )
            .show(ctx, |ui| {
                hero(ui, self.tab, lang);
                ui.add_space(8.0);
                let mut clear_banner = false;
                if let Some((ref msg, ok)) = self.status_banner {
                    let col = if ok { SAGE_OK } else { CRIMSON_ERR };
                    egui::Frame::NONE
                        .fill(Color32::from_rgb(28, 32, 42))
                        .corner_radius(CornerRadius::same(6))
                        .stroke(Stroke::new(1.0_f32, col))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(msg).size(12.0).color(col));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("×").clicked() {
                                            clear_banner = true;
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(8.0);
                }
                if clear_banner {
                    self.status_banner = None;
                }

                match self.tab {
                    ActiveTab::MapFilter => self.render_map_filter_tab(ui, ctx, &prefs),
                    ActiveTab::Farming => self.render_farming_tab(ui, ctx, &prefs),
                    ActiveTab::Progress => self.render_progress(ui, &prefs),
                    tab => {
                        egui::ScrollArea::vertical()
                            .id_salt(("details", tab as usize))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if tab == ActiveTab::OverlayHotkey {
                                    self.render_overlay_tab(ui, &prefs);
                                } else {
                                    self.render_data_tab(ui, ctx, &prefs, &telemetry);
                                }
                            });
                    }
                }
            });

        self.updater.tick(ctx, &self.core, lang);
        if self.decodes_this_frame > 0 {
            ctx.request_repaint_after(Duration::from_millis(60));
        } else {
            ctx.request_repaint_after(Duration::from_millis(550));
        }
    }
}

impl KompasAppUi {
    fn navigation(&mut self, ui: &mut egui::Ui, lang: CatalogLang) {
        for (i, tab) in [
            ActiveTab::MapFilter,
            ActiveTab::Farming,
            ActiveTab::Progress,
            ActiveTab::OverlayHotkey,
            ActiveTab::Settings,
            ActiveTab::Profile,
        ]
        .into_iter()
        .enumerate()
        {
            if i == 4 {
                ui.add_space((ui.available_height() - 104.0).max(0.0));
            }
            let active = self.tab == tab;
            let (r, response) = ui.allocate_exact_size(Vec2::splat(44.0), egui::Sense::click());
            let p = ui.painter();
            if active || response.hovered() {
                p.rect_filled(
                    r,
                    10,
                    if active {
                        Color32::from_rgb(61, 42, 99)
                    } else {
                        SURFACE_HOVER
                    },
                );
            }
            if active {
                p.rect_filled(
                    egui::Rect::from_center_size(
                        r.left_center() - Vec2::new(10.0, 0.0),
                        Vec2::new(3.0, 26.0),
                    ),
                    2,
                    AMETHYST,
                );
            }
            let color = if active { LAVENDER } else { TEXT_MUTED };
            let c = r.center();
            let st = Stroke::new(1.7_f32, color);
            let at = |x, y| c + Vec2::new(x, y);
            let line = |x, y, u, v| {
                p.line_segment([at(x, y), at(u, v)], st);
            };
            match tab {
                ActiveTab::MapFilter => {
                    p.circle_stroke(c, 10.0, st);
                    p.add(egui::Shape::convex_polygon(
                        vec![at(5.0, -5.0), at(2.0, 2.0), at(-5.0, 5.0), at(-2.0, -2.0)],
                        color,
                        Stroke::NONE,
                    ));
                }
                ActiveTab::Farming => {
                    line(0.0, 10.0, 0.0, -3.0);
                    for (x, y) in [(1.0, -2.0), (-1.0, 3.0)] {
                        p.add(egui::Shape::closed_line(
                            vec![
                                at(0.0, y + 3.0),
                                at(x * 1.0, y - 3.0),
                                at(x * 9.0, y - 8.0),
                                at(x * 8.0, y - 1.0),
                            ],
                            st,
                        ));
                    }
                }
                ActiveTab::Progress => {
                    for (x, y) in [(-7.0, 0.0), (0.0, -9.0), (7.0, -4.0)] {
                        line(x, y, x, 8.0);
                    }
                }
                ActiveTab::OverlayHotkey => {
                    p.rect_stroke(
                        egui::Rect::from_center_size(at(0.0, -2.0), Vec2::new(21.0, 14.0)),
                        2,
                        st,
                        egui::StrokeKind::Inside,
                    );
                    line(0.0, 5.0, 0.0, 9.0);
                    line(-5.0, 9.0, 5.0, 9.0);
                }
                ActiveTab::Settings => {
                    for d in [-5.0, 5.0] {
                        line(-10.0, d, 10.0, d);
                        p.circle(at(d, d), 3.0, BG_SIDEBAR, st);
                    }
                }
                ActiveTab::Profile => {
                    p.circle_stroke(at(0.0, -5.0), 4.5, st);
                    p.add(egui::Shape::line(
                        vec![
                            at(-9.0, 9.0),
                            at(-7.0, 4.0),
                            at(0.0, 2.0),
                            at(7.0, 4.0),
                            at(9.0, 9.0),
                        ],
                        st,
                    ));
                }
            }
            let name = page_title(tab, lang).0;
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, name)
            });
            if response.on_hover_text(name).clicked() && !active {
                self.confirm_reset = false;
                self.tab = tab;
                self.clear_url_textures();
                if tab == ActiveTab::Farming
                    && self
                        .core
                        .characters
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_empty()
                {
                    self.core.request_load_characters(false);
                    let p = self.core.prefs_snapshot();
                    if self
                        .core
                        .current_bundle(p.selected_map_id, CatalogLang::En)
                        .is_none()
                    {
                        self.core.request_load_public_map(
                            p.selected_map_id,
                            CatalogLang::En,
                            false,
                        );
                    }
                }
            }
        }
    }
    fn map_picker(&mut self, ui: &mut egui::Ui, prefs: &OverlayPrefs) {
        let name = KNOWN_MAPS
            .iter()
            .find(|v| v.0 == prefs.selected_map_id)
            .map_or("Map", |v| v.1);
        egui::ComboBox::from_id_salt("region")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for &(id, name) in KNOWN_MAPS {
                    if ui
                        .selectable_label(id == prefs.selected_map_id, name)
                        .clicked()
                        && id != prefs.selected_map_id
                    {
                        self.group.clear();
                        {
                            let mut p =
                                self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                            p.prefs.selected_map_id = id;
                            p.save();
                        }
                        self.clear_url_textures();
                        self.mark_counts_cache = None;
                        self.core
                            .request_load_public_map(id, prefs.catalog_lang, false);
                    }
                }
            });
    }
    fn render_progress(&mut self, ui: &mut egui::Ui, prefs: &OverlayPrefs) {
        let id = prefs.selected_map_id;
        let lang = prefs.catalog_lang;
        ui.horizontal(|ui| {
            self.map_picker(ui, prefs);
            ui.label(prefs.mode.label_for(lang));
            if ui.button(tr(lang, "Refresh", "Muat ulang")).clicked() {
                self.core.request_load_public_map(id, lang, true);
            }
        });
        let Some(bundle) = self.core.current_bundle(id, lang) else {
            ui.label(tr(lang, "Waiting for catalog", "Menunggu katalog"));
            return;
        };
        self.ensure_mark_counts(id, lang, prefs, &bundle);
        let marks = &self.mark_counts_cache.as_ref().unwrap().per_cat;
        let totals = |cat: &PinCategory| {
            (
                marks
                    .get(&cat.id)
                    .copied()
                    .unwrap_or(0)
                    .min(cat.total_count),
                cat.total_count,
            )
        };
        let (done, total) = bundle
            .categories
            .iter()
            .map(totals)
            .fold((0, 0), |(a, b), (c, d)| (a + c, b + d));
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "{done} / {total} {}",
                tr(lang, "pins collected", "pin terkumpul")
            ))
            .size(21.0)
            .color(LAVENDER),
        );
        ui.add(
            egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                .fill(AMETHYST)
                .show_percentage(),
        );
        egui::ScrollArea::vertical()
            .id_salt("progress")
            .show(ui, |ui| {
                for cat in &bundle.categories {
                    let (count, all) = totals(cat);
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [ui.available_width() * 0.52, 28.0],
                            egui::Label::new(&cat.name).truncate(),
                        )
                        .on_hover_text(&cat.name);
                        ui.add(
                            egui::ProgressBar::new(count as f32 / all.max(1) as f32)
                                .fill(AMETHYST)
                                .text(format!("{count} / {all}")),
                        );
                    });
                }
            });
    }
    fn render_map_filter_tab(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        prefs: &OverlayPrefs,
    ) {
        let map_id = prefs.selected_map_id;
        let lang = prefs.catalog_lang;
        let bundle = self.core.current_bundle(map_id, lang);
        let favorites = prefs.favorite_categories.get(&map_id);
        let favorite = |id: &i32| favorites.is_some_and(|f| f.contains(id));
        let is_loading = *self
            .core
            .loading_map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            == Some((map_id, lang));
        let load_err = self
            .core
            .load_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let field_width = (ui.available_width() - 427.0).max(150.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_pin)
                        .hint_text(tr(lang, "Search pins...", "Cari pin..."))
                        .desired_width(field_width),
                );
                self.map_picker(ui, prefs);
                if let Some(b) = &bundle {
                    let groups = b
                        .categories
                        .iter()
                        .map(|c| c.group_name.as_str())
                        .collect::<std::collections::BTreeSet<_>>();
                    let all = tr(lang, "All categories", "Semua kategori");
                    if !groups.contains(self.group.as_str()) {
                        self.group.clear();
                    }
                    egui::ComboBox::from_id_salt("groups")
                        .selected_text(if self.group.is_empty() {
                            all
                        } else {
                            &self.group
                        })
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(self.group.is_empty(), all).clicked() {
                                self.group.clear();
                            }
                            for g in groups {
                                if ui.selectable_label(self.group == g, g).clicked() {
                                    self.group = g.to_owned();
                                }
                            }
                        });
                }
                if ui.button(tr(lang, "Refresh", "Refresh")).clicked() {
                    self.core.request_load_public_map(map_id, lang, true);
                }
                if ui.button(tr(lang, "Clear", "Kosongkan")).clicked() {
                    let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                    p.prefs.enabled_categories.remove(&map_id);
                    p.save();
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.menu_button(tr(lang, "Presets", "Preset"), |ui| {
                    for (key, lbl) in [
                        ("chest", tr(lang, "All Chests", "Semua Chest")),
                        ("oculus", "Oculus"),
                        ("puzzle", "Seelie & Challenge"),
                        ("shrine", tr(lang, "Shrines", "Shrine")),
                    ] {
                        if ui.small_button(lbl).clicked()
                            && let Some(ref b) = bundle
                        {
                            let ids = apply_preset(&b.categories, key);
                            if !ids.is_empty() {
                                self.core
                                    .progress
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .merge_categories(map_id, ids);
                            }
                        }
                    }
                });
                ui.separator();
                for (vf, lbl) in [
                    (PinViewFilter::All, tr(lang, "All pins", "Semua pin")),
                    (PinViewFilter::ActiveOnly, tr(lang, "Active", "Aktif")),
                    (
                        PinViewFilter::IncompleteOnly,
                        tr(lang, "Incomplete", "Belum 100%"),
                    ),
                    (PinViewFilter::Favorites, tr(lang, "Favorites", "Favorit")),
                ] {
                    if ui.selectable_label(self.pin_view == vf, lbl).clicked() {
                        self.pin_view = vf;
                    }
                }
            });
        });

        ui.add_space(8.0);

        if let Some(err) = load_err {
            ui.label(RichText::new(err).color(CRIMSON_ERR));
        }
        if is_loading && bundle.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr(
                    lang,
                    "Downloading HoYoLAB pin catalog...",
                    "Mengunduh katalog pin HoYoLAB...",
                ));
            });
            return;
        }
        let Some(bundle) = bundle else {
            ui.label(tr(
                lang,
                "No catalog loaded yet. Click Refresh.",
                "Belum ada data katalog. Klik Refresh.",
            ));
            return;
        };

        self.ensure_mark_counts(map_id, lang, prefs, &bundle);
        let q = self.search_pin.trim().to_ascii_lowercase();
        let enabled_set = prefs.enabled_categories.get(&map_id);
        let mut grouped: BTreeMap<&str, Vec<(i32, &str, &str, usize, usize, bool)>> =
            BTreeMap::new();
        for cat in &bundle.categories {
            if !self.group.is_empty() && self.group != cat.group_name {
                continue;
            }
            if !q.is_empty()
                && !cat.name.to_ascii_lowercase().contains(&q)
                && !cat.group_name.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let is_enabled = enabled_set.is_some_and(|s| s.contains(&cat.id));
            let done = self
                .mark_counts_cache
                .as_ref()
                .and_then(|c| c.per_cat.get(&cat.id).copied())
                .unwrap_or(0);
            match self.pin_view {
                PinViewFilter::Favorites if !favorite(&cat.id) => continue,
                PinViewFilter::ActiveOnly if !is_enabled => continue,
                PinViewFilter::IncompleteOnly if done >= cat.total_count => continue,
                _ => {}
            }
            grouped.entry(&cat.group_name).or_default().push((
                cat.id,
                &cat.name,
                &cat.icon_url,
                done,
                cat.total_count,
                is_enabled,
            ));
        }

        if grouped.is_empty() {
            ui.label(tr(
                lang,
                "No matching pins. Use the star on a tile to save a favorite.",
                "Tidak ada pin yang cocok. Klik bintang untuk menyimpan favorit.",
            ));
        }
        let avail_w = ui.available_width();
        let (cols, tile_w) = category_grid(avail_w, ui.spacing().item_spacing.x);

        egui::ScrollArea::vertical()
            .id_salt((
                "amethyst_tiles",
                map_id,
                self.pin_view as u8,
                &self.group,
                q.is_empty(),
            ))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut sections: Vec<_> = grouped.into_iter().collect();
                sections.sort_by_key(|(name, _)| {
                    let g = name.to_lowercase();
                    !(g.contains("specialt") || g.contains("khas") || g.contains("specialit"))
                });
                for (index, (group_name, cats)) in sections.into_iter().enumerate() {
                    egui::CollapsingHeader::new(
                        RichText::new(format!("{group_name}  ({})", cats.len()))
                            .font(egui::FontId::new(
                                19.0,
                                egui::FontFamily::Name("title".into()),
                            ))
                            .color(LAVENDER),
                    )
                    .id_salt((
                        map_id,
                        self.pin_view as u8,
                        group_name,
                        q.is_empty(),
                        self.group.is_empty(),
                    ))
                    .default_open(
                        index == 0
                            || !q.is_empty()
                            || self.pin_view != PinViewFilter::All
                            || !self.group.is_empty(),
                    )
                    .show(ui, |ui| {
                        for row in cats.chunks(cols) {
                            ui.horizontal(|ui| {
                                for (cat_id, name, icon_url, done, total, enabled) in row {
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(tile_w, 152.0),
                                        egui::Sense::click(),
                                    );
                                    if ui.is_rect_visible(rect) {
                                        let tex = self.get_or_load_url_tex(ctx, icon_url, 88);
                                        paint_category_tile(
                                            ui,
                                            rect,
                                            name,
                                            *done,
                                            *total,
                                            *enabled,
                                            resp.hovered(),
                                            tex.as_ref(),
                                            favorite(cat_id),
                                            lang,
                                        );
                                    }
                                    let star = |pos: egui::Pos2| {
                                        pos.x > rect.right() - 36.0 && pos.y < rect.top() + 36.0
                                    };
                                    let over_star = resp.hover_pos().is_some_and(star);
                                    let resp = resp.on_hover_text(if over_star {
                                        tr(lang, "Toggle favorite", "Ubah favorit")
                                    } else {
                                        *name
                                    });
                                    if resp.secondary_clicked()
                                        || (resp.clicked()
                                            && resp.interact_pointer_pos().is_some_and(star))
                                    {
                                        self.core
                                            .progress
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .toggle_favorite(map_id, *cat_id);
                                    } else if resp.clicked() {
                                        self.core
                                            .progress
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .toggle_category(map_id, *cat_id);
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
                }
            });
    }

    fn render_farming_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, prefs: &OverlayPrefs) {
        let lang = prefs.catalog_lang;
        let chars = self
            .core
            .characters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let loading_chars = self.core.characters_loading.load(Ordering::Acquire);
        let char_err = self
            .core
            .characters_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_char)
                        .hint_text(tr(lang, "Search characters...", "Cari karakter..."))
                        .desired_width(250.0),
                );
                if ui
                    .button(tr(lang, "Update Catalog", "Perbarui Katalog"))
                    .clicked()
                {
                    self.core.request_load_characters(true);
                }
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        chars.len(),
                        tr(lang, "characters (auto-update)", "karakter (auto-update)")
                    ))
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for (val, lbl) in [
                    ("All", tr(lang, "All", "Semua")),
                    ("Pyro", "Pyro"),
                    ("Hydro", "Hydro"),
                    ("Anemo", "Anemo"),
                    ("Electro", "Electro"),
                    ("Dendro", "Dendro"),
                    ("Cryo", "Cryo"),
                    ("Geo", "Geo"),
                ] {
                    if ui
                        .selectable_label(self.element_filter == val, lbl)
                        .clicked()
                    {
                        self.element_filter = val.to_owned();
                    }
                }
            });
        });

        ui.add_space(8.0);
        if let Some(err) = char_err {
            ui.label(RichText::new(err).color(CRIMSON_ERR));
        }
        if loading_chars && chars.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr(
                    lang,
                    "Downloading Genshin Impact character list...",
                    "Mengunduh daftar karakter Genshin Impact...",
                ));
            });
            return;
        }

        let q = self.search_char.trim().to_ascii_lowercase();
        let filtered: Vec<_> = chars
            .iter()
            .filter(|ch| {
                (q.is_empty() || ch.name.to_ascii_lowercase().contains(&q))
                    && (self.element_filter == "All" || ch.element == self.element_filter)
            })
            .collect();

        let total_w = ui.available_width();
        let left_w = character_width(total_w);
        let avail_h = ui.available_height().max(155.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, avail_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("farming_char_list_vertical")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let row_w = (ui.available_width() - 8.0).max(180.0);
                            for ch in &filtered {
                                let selected =
                                    self.selected_char_id.as_deref() == Some(ch.id.as_str());
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(row_w, 46.0),
                                    egui::Sense::click(),
                                );
                                if ui.is_rect_visible(rect) {
                                    let tex = self.get_or_load_url_tex(ctx, &ch.icon_url, 144);
                                    paint_character_row(
                                        ui,
                                        rect,
                                        &ch.name,
                                        &ch.element,
                                        ch.rank,
                                        selected,
                                        resp.hovered(),
                                        tex.as_ref(),
                                    );
                                }
                                if resp.clicked() {
                                    self.selected_char_id = Some(ch.id.clone());
                                    self.core
                                        .request_load_character_materials(ch.id.clone(), false);
                                }
                                ui.add_space(4.0);
                            }
                        });
                },
            );

            ui.add_space(10.0);

                ui.allocate_ui_with_layout(
                Vec2::new((total_w - left_w - 14.0).max(240.0), avail_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    let active_route_summary = {
                        let g = self
                            .core
                            .farming_route
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        g.as_ref().map(|r| {
                            (
                                r.char_name.clone(),
                                r.done_stops(),
                                r.total_stops(),
                                r.active_cluster + 1,
                                r.clusters.len(),
                                r.active_cluster_ref()
                                    .map_or(0, |c| c.remaining_count()),
                            )
                        })
                    };
                    if let Some((r_name, done, total, cur_c, total_c, rem_c)) =
                        active_route_summary
                    {
                        card_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{}: {r_name}",
                                        tr(lang, "Active Route", "Rute Aktif")
                                    ))
                                    .strong()
                                    .size(13.0)
                                    .color(LAVENDER),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{done}/{total} {} · Teleport {cur_c}/{total_c} ({rem_c} {})",
                                        tr(lang, "stops", "titik"),
                                        tr(lang, "left", "sisa")
                                    ))
                                    .size(11.5)
                                    .color(SAGE_OK),
                                );
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .small_button(tr(
                                        lang,
                                        "◀ Cluster [Alt+[]",
                                        "◀ Klaster [Alt+[]",
                                    ))
                                    .clicked()
                                {
                                    self.core.step_farming_cluster(-1);
                                }
                                if ui
                                    .small_button(tr(
                                        lang,
                                        "Cluster ▶ [Alt+]]",
                                        "Klaster ▶ [Alt+]]",
                                    ))
                                    .clicked()
                                {
                                    self.core.step_farming_cluster(1);
                                }
                                if ui
                                    .small_button(tr(
                                        lang,
                                        "Reset Route (Respawn)",
                                        "Reset Rute (Respawn)",
                                    ))
                                    .clicked()
                                {
                                    self.core.reset_farming_route();
                                }
                                if ui
                                    .small_button(
                                        RichText::new(tr(lang, "Stop Route", "Matikan Rute"))
                                            .color(CRIMSON_ERR),
                                    )
                                    .clicked()
                                {
                                    self.core.clear_farming_route();
                                }
                            });
                        });
                        ui.add_space(8.0);
                    }

                    let Some(ref sel_id) = self.selected_char_id else {
                        card_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "Select a character on the left",
                                    "Pilih karakter di daftar kiri",
                                ))
                                .strong()
                                .size(14.0)
                                .color(LAVENDER),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "Ascension materials (Local Specialty, Mob Drop, World Boss) appear here and can be activated onto Map (M) & Minimap with an optimal teleport farming route.",
                                    "Material ascension (Local Specialty, Mob Drop, World Boss) akan tampil di sini dan bisa diaktifkan ke Map (M) & Minimap dengan rute farming otomatis.",
                                ))
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                        });
                        return;
                    };

                    let Some(ch) = chars.iter().find(|c| &c.id == sel_id) else {
                        return;
                    };
                    let mats = self
                        .core
                        .char_materials
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(sel_id)
                        .cloned();
                    let loading_mat = self
                        .core
                        .char_materials_loading
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_deref()
                        == Some(sel_id.as_str());

                    card_frame().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if let Some(tex) = self.get_or_load_url_tex(ctx, &ch.icon_url, 144) {
                                ui.image((tex.id(), Vec2::splat((ui.available_width()*0.26).clamp(74.0,132.0))));
                            }
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} ({}★ · {})",
                                        ch.name, ch.rank, ch.element
                                    ))
                                    .strong()
                                    .size(15.0)
                                    .color(LAVENDER),
                                );
                                ui.label(
                                    RichText::new(tr(
                                        lang,
                                        "Choose material types to show on Map (M) & Minimap:",
                                        "Pilih jenis material untuk ditampilkan di Map (M) & Minimap:",
                                    ))
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                                );
                            });
                        });
                        ui.add_space(10.0);

                        ui.horizontal_wrapped(|ui| {
                            let mut spec = prefs.farm_include_specialty;
                            if ui.checkbox(&mut spec, "Local Specialty").changed() {
                                let mut p =
                                    self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                                p.prefs.farm_include_specialty = spec;
                                p.save();
                            }
                            let mut mob = prefs.farm_include_mob;
                            if ui.checkbox(&mut mob, "Mob Drop").changed() {
                                let mut p =
                                    self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                                p.prefs.farm_include_mob = mob;
                                p.save();
                            }
                            let mut boss = prefs.farm_include_boss;
                            if ui.checkbox(&mut boss, "World Boss").changed() {
                                let mut p =
                                    self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                                p.prefs.farm_include_boss = boss;
                                p.save();
                            }
                        });

                        ui.add_space(10.0);
                        if loading_mat && mats.is_none() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(tr(
                                    lang,
                                    "Loading ascension materials...",
                                    "Memuat material ascension...",
                                ));
                            });
                        } else if let Some(list) = mats {
                            for m in &list {
                                let active = match m.kind {
                                    MaterialKind::LocalSpecialty => prefs.farm_include_specialty,
                                    MaterialKind::MobDrop => prefs.farm_include_mob,
                                    MaterialKind::WorldBoss => prefs.farm_include_boss,
                                };
                                egui::Frame::NONE
                                    .fill(if active {
                                        Color32::from_rgb(56, 38, 87)
                                    } else {
                                        Color32::from_rgb(26, 30, 38)
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if active { AMETHYST } else { BORDER_HAIRLINE },
                                    ))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            if let Some(tex) =
                                                self.get_or_load_url_tex(ctx, &m.icon_url, 32)
                                            {
                                                ui.image((tex.id(), Vec2::splat(26.0)));
                                            }
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(&m.name)
                                                        .strong()
                                                        .size(12.5)
                                                        .color(if active {
                                                            FOREGROUND
                                                        } else {
                                                            TEXT_MUTED
                                                        }),
                                                );
                                                ui.label(
                                                    RichText::new(m.kind.label_id())
                                                        .size(10.5)
                                                        .color(AMETHYST),
                                                );
                                            });
                                        });
                                    });
                                ui.add_space(5.0);
                            }

                            ui.add_space(8.0);
                            let btn = egui::Button::new(
                                RichText::new(format!(
                                    "{} {}",
                                    tr(
                                        lang,
                                        "Activate Farming Route for",
                                        "Aktifkan Pin Farming",
                                    ),
                                    ch.name
                                ))
                                .strong()
                                .color(BG_SIDEBAR),
                            )
                            .fill(AMETHYST)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(ui.available_width(), 32.0));
                            if ui.add(btn).clicked() {
                                match self.core.activate_character_farming(&ch.name, &ch.id) {
                                    Ok(n) => {
                                        self.status_banner = Some((
                                            format!(
                                                "{} {} ({n} {})",
                                                tr(lang, "Farming route active:", "Farming aktif:"),
                                                ch.name,
                                                tr(lang, "categories enabled", "kategori aktif")
                                            ),
                                            true,
                                        ));
                                    }
                                    Err(msg) => {
                                        self.status_banner = Some((msg, false));
                                    }
                                }
                            }
                        }
                    });
                },
            );
        });
    }

    fn render_overlay_tab(&mut self, ui: &mut egui::Ui, prefs: &OverlayPrefs) {
        let lang = prefs.catalog_lang;
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(tr(
                    lang,
                    "IN-GAME OVERLAY APPEARANCE",
                    "TAMPILAN OVERLAY IN-GAME",
                ))
                .strong()
                .size(13.0)
                .color(LAVENDER),
            );
            ui.add_space(8.0);

            let mut mmap_scale = prefs.mmap_icon_scale;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Map (M) Pin Size:", "Ukuran Pin Map (M):"))
                        .color(FOREGROUND),
                );
                if ui
                    .add(egui::Slider::new(&mut mmap_scale, 0.6..=1.8).fixed_decimals(2))
                    .changed()
                {
                    let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                    p.prefs.mmap_icon_scale = mmap_scale;
                    p.save();
                }
                for (val, lbl) in [
                    (0.75_f32, tr(lang, "Small", "Kecil")),
                    (1.00_f32, tr(lang, "Medium", "Sedang")),
                    (1.35_f32, tr(lang, "Large", "Besar")),
                ] {
                    let active = (mmap_scale - val).abs() < 0.04;
                    if ui.selectable_label(active, lbl).clicked() {
                        let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                        p.prefs.mmap_icon_scale = val;
                        p.save();
                    }
                }
            });

            let mut mm_scale = prefs.minimap_icon_scale;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Minimap Pin Size:", "Ukuran Pin Minimap:"))
                        .color(FOREGROUND),
                );
                if ui
                    .add(egui::Slider::new(&mut mm_scale, 0.6..=1.8).fixed_decimals(2))
                    .changed()
                {
                    let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                    p.prefs.minimap_icon_scale = mm_scale;
                    p.save();
                }
                for (val, lbl) in [
                    (0.75_f32, tr(lang, "Small", "Kecil")),
                    (1.00_f32, tr(lang, "Medium", "Sedang")),
                    (1.35_f32, tr(lang, "Large", "Besar")),
                ] {
                    let active = (mm_scale - val).abs() < 0.04;
                    if ui.selectable_label(active, lbl).clicked() {
                        let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                        p.prefs.minimap_icon_scale = val;
                        p.save();
                    }
                }
            });

            let mut opacity = prefs.overlay_opacity;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Overlay Opacity:", "Opacity Overlay:"))
                        .color(FOREGROUND),
                );
                if ui
                    .add(egui::Slider::new(&mut opacity, 0.45..=1.0).fixed_decimals(2))
                    .changed()
                {
                    let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                    p.prefs.overlay_opacity = opacity;
                    p.save();
                }
            });

            ui.add_space(8.0);
            let mut hide_off = prefs.hide_off_floor;
            if ui
                .checkbox(
                    &mut hide_off,
                    tr(
                        lang,
                        "Hide pins on other floors (underground vs surface)",
                        "Sembunyikan pin beda lantai (bawah tanah vs permukaan)",
                    ),
                )
                .changed()
            {
                let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                p.prefs.hide_off_floor = hide_off;
                p.save();
            }

            let mut drag_fade = prefs.fast_drag_fade;
            if ui
                .checkbox(
                    &mut drag_fade,
                    tr(
                        lang,
                        "Soft fade during fast Map (M) pan/zoom",
                        "Fade lembut saat geser/zoom cepat Map (M)",
                    ),
                )
                .changed()
            {
                let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                p.prefs.fast_drag_fade = drag_fade;
                p.save();
            }

            let mut min_tray = prefs.minimize_to_tray;
            if ui
                .checkbox(
                    &mut min_tray,
                    tr(
                        lang,
                        "Minimize to System Tray when closing window",
                        "Minimize ke System Tray saat tombol X diklik",
                    ),
                )
                .changed()
            {
                let mut p = self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                p.prefs.minimize_to_tray = min_tray;
                p.save();
            }

            ui.add_space(10.0);
            if ui.button("Launch Genshin Borderless Windowed").clicked() {
                let res = launch_genshin_borderless(None, None, None, false);
                self.status_banner = Some(if res.ok {
                    (
                        tr(
                            lang,
                            "Launched Genshin Impact in Borderless Windowed mode.",
                            "Genshin Impact diluncurkan dalam mode Borderless Windowed.",
                        )
                        .to_owned(),
                        true,
                    )
                } else {
                    (
                        format!(
                            "{}: {}",
                            tr(
                                lang,
                                "Failed to launch borderless",
                                "Gagal launch borderless"
                            ),
                            res.error.unwrap_or_else(|| "not found".to_owned())
                        ),
                        false,
                    )
                });
            }
        });

        ui.add_space(10.0);
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(tr(
                    lang,
                    "GLOBAL HOTKEYS (PASSIVE READ-ONLY)",
                    "DAFTAR HOTKEY (READ-ONLY GLOBAL)",
                ))
                .strong()
                .size(13.0)
                .color(LAVENDER),
            );
            ui.add_space(6.0);
            egui::Grid::new("hotkey_grid")
                .num_columns(2)
                .spacing([20.0, 6.0])
                .show(ui, |ui| {
                    for (key, desc) in [
                        (
                            "Alt + M",
                            tr(
                                lang,
                                "Toggle Map (M) pin overlay",
                                "Toggle overlay ikon di Map (M)",
                            ),
                        ),
                        (
                            "Alt + `",
                            tr(
                                lang,
                                "Toggle in-game Minimap pin overlay",
                                "Toggle overlay ikon di Minimap in-game",
                            ),
                        ),
                        (
                            "Alt + H",
                            tr(
                                lang,
                                "Open / close nearest HoYoLAB Guide Card",
                                "Buka / tutup Guide Card HoYoLAB pin terdekat",
                            ),
                        ),
                        (
                            "Alt + N",
                            tr(
                                lang,
                                "Cycle to next guide tip / photo",
                                "Ganti tip / foto panduan berikutnya",
                            ),
                        ),
                        (
                            "Alt + F",
                            tr(
                                lang,
                                "Mark nearest pin within 65m",
                                "Tandai (Mark) pin terdekat dalam radius 65m",
                            ),
                        ),
                        (
                            "Alt + T",
                            tr(
                                lang,
                                "Undo last marked pin / route stop",
                                "Undo tanda pin / titik rute terakhir",
                            ),
                        ),
                        (
                            "Alt + [ / ]",
                            tr(
                                lang,
                                "Switch previous / next farming teleport cluster",
                                "Pindah klaster Teleport rute farming sebelumnya / berikutnya",
                            ),
                        ),
                        (
                            "Shift + Left Click",
                            tr(
                                lang,
                                "Open Guide Card for pin under cursor (Map M)",
                                "Buka Guide Card pin di bawah kursor (Map M)",
                            ),
                        ),
                        (
                            "Shift + Right Click",
                            tr(
                                lang,
                                "Mark pin under cursor (Map M)",
                                "Tandai (Mark) pin di bawah kursor (Map M)",
                            ),
                        ),
                    ] {
                        egui::Frame::NONE
                            .fill(Color32::from_rgb(24, 27, 36))
                            .corner_radius(CornerRadius::same(4))
                            .stroke(Stroke::new(1.0_f32, AMETHYST))
                            .inner_margin(Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(RichText::new(key).strong().size(11.5).color(LAVENDER));
                            });
                        ui.label(RichText::new(desc).size(12.0).color(FOREGROUND));
                        ui.end_row();
                    }
                });
        });
    }

    fn render_data_tab(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        prefs: &OverlayPrefs,
        telemetry: &crate::app_core::LiveTelemetry,
    ) {
        let lang = prefs.catalog_lang;

        if self.tab == ActiveTab::Profile {
            ui.add_space(12.0);
            ui.label(
                RichText::new(tr(lang, "HOYOLAB MODE", "MODE HOYOLAB"))
                    .size(10.5)
                    .strong()
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            ui.columns(2, |cols| {
                for (i, (mode, lbl)) in [
                    (HoyolabMode::Local, tr(lang, "Local", "Lokal")),
                    (HoyolabMode::LoginSync, tr(lang, "Account", "Akun")),
                ]
                .into_iter()
                .enumerate()
                {
                    let active = prefs.mode == mode;
                    let btn = egui::Button::new(
                        RichText::new(lbl).size(12.0).strong().color(if active {
                            BG_SIDEBAR
                        } else {
                            FOREGROUND
                        }),
                    )
                    .fill(if active { AMETHYST } else { SURFACE_CARD })
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(cols[i].available_width(), 28.0));
                    if cols[i].add(btn).clicked() {
                        self.core.switch_mode(mode);
                    }
                }
            });

            card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(tr(
                    lang,
                    "HOYOLAB ACCOUNT & SYNC",
                    "AKUN & SINKRONISASI HOYOLAB",
                ))
                .strong()
                .size(13.0)
                .color(LAVENDER),
            );
            ui.add_space(8.0);
            if telemetry.hoyolab_logged_in {
                let display_name = if telemetry.hoyolab_account_name.is_empty() {
                    tr(lang, "HoYoLAB Traveler", "Traveler HoYoLAB")
                } else {
                    telemetry.hoyolab_account_name.as_str()
                };
                let avatar_tex = if !telemetry.hoyolab_account_avatar.is_empty() {
                    self.get_or_load_url_tex(ctx, &telemetry.hoyolab_account_avatar, 72)
                } else {
                    None
                };
                egui::Frame::NONE
                    .fill(Color32::from_rgb(23, 27, 36))
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(66, 94, 82)))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (av_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
                            paint_account_avatar(
                                ui,
                                av_rect,
                                display_name,
                                avatar_tex.as_ref(),
                                true,
                            );
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(display_name)
                                        .strong()
                                        .size(14.5)
                                        .color(FOREGROUND),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} {}",
                                        tr(
                                            lang,
                                            "Session saved automatically",
                                            "Sesi tersimpan otomatis",
                                        ),
                                        telemetry.hoyolab_synced_marks,
                                        tr(lang, "pins synced", "pin tersinkron")
                                    ))
                                    .size(11.5)
                                    .color(SAGE_OK),
                                );
                                ui.label(
                                    RichText::new(tr(
                                        lang,
                                        "No need to reopen HoYoLAB on restart — use Sync Now anytime to refresh in background.",
                                        "Tidak perlu buka HoYoLAB lagi saat restart — klik Sinkron Sekarang kapan saja di latar belakang.",
                                    ))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                                );
                            });
                        });
                    });
            } else {
                ui.label(
                    RichText::new(format!(
                        "{}: {}",
                        tr(lang, "Current mode", "Mode saat ini"),
                        prefs.mode.label_for(lang)
                    ))
                    .size(12.5)
                    .color(FOREGROUND),
                );
                ui.label(
                    RichText::new(tr(
                        lang,
                        "Local progress is saved on your PC without signing in. Sign in once to sync your HoYoLAB map pins automatically.",
                        "Progress lokal disimpan di PC tanpa login. Login sekali untuk sinkron otomatis pin akun HoYoLAB.",
                    ))
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            }
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if telemetry.hoyolab_logged_in {
                    if ui
                        .add_enabled(
                            !telemetry.hoyolab_syncing,
                            egui::Button::new(tr(
                                lang,
                                "↻ Sync Now (Background)",
                                "↻ Sinkron Sekarang (Background)",
                            )),
                        )
                        .clicked()
                    {
                        self.core.send_webview_cmd(WebViewCommand::SilentSync(
                            prefs.selected_map_id,
                        ));
                    }
                    if ui
                        .button(tr(lang, "Open HoYoLAB Window", "Buka Jendela HoYoLAB"))
                        .clicked()
                    {
                        self.core.send_webview_cmd(WebViewCommand::OpenHoyolabLogin(
                            prefs.selected_map_id,
                        ));
                    }
                    if prefs.mode == HoyolabMode::LoginSync
                        && ui
                            .button(tr(lang, "Switch to Local Mode", "Pindah ke Mode Lokal"))
                            .clicked()
                    {
                        self.core.switch_mode(HoyolabMode::Local);
                    }
                    if ui
                        .button(
                            RichText::new(tr(lang, "Sign Out", "Keluar Akun")).color(CRIMSON_ERR),
                        )
                        .clicked()
                    {
                        self.core.sign_out_hoyolab();
                        self.status_banner = Some((
                            tr(
                                lang,
                                "Signed out and cleared saved HoYoLAB session.",
                                "Berhasil keluar dan menghapus sesi HoYoLAB tersimpan.",
                            )
                            .to_owned(),
                            true,
                        ));
                    }
                } else {
                    let sign_in_btn = egui::Button::new(
                        RichText::new(tr(lang, "Sign In to HoYoLAB", "Masuk ke HoYoLAB"))
                            .strong()
                            .color(BG_SIDEBAR),
                    )
                    .fill(AMETHYST);
                    if ui.add(sign_in_btn).clicked() {
                        self.core.switch_mode(HoyolabMode::LoginSync);
                    }
                }
            });
        });

            return;
        }
        self.updater.settings(ui, lang);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(tr(lang, "Language", "Bahasa"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (val, lbl) in [(CatalogLang::Id, "ID"), (CatalogLang::En, "EN")] {
                    let active = lang == val;
                    let btn = egui::Button::new(
                        RichText::new(lbl).size(11.5).strong().color(if active {
                            BG_SIDEBAR
                        } else {
                            FOREGROUND
                        }),
                    )
                    .fill(if active { AMETHYST } else { SURFACE_CARD })
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(32.0, 26.0));
                    if ui.add(btn).clicked() && !active {
                        {
                            let mut p =
                                self.core.progress.lock().unwrap_or_else(|e| e.into_inner());
                            p.prefs.catalog_lang = val;
                            p.save();
                        }
                        self.mark_counts_cache = None;
                        self.core
                            .request_load_public_map(prefs.selected_map_id, val, false);
                    }
                }
            });
        });

        self.map_picker(ui, prefs);
        ui.add_space(10.0);
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(tr(
                    lang,
                    "LOCAL PROGRESS & BACKUP",
                    "RINGKASAN PROGRESS LOKAL & BACKUP",
                ))
                .strong()
                .size(13.0)
                .color(LAVENDER),
            );
            ui.add_space(6.0);
            for &(id, name) in KNOWN_MAPS {
                let marked = prefs.marked_pins.get(&id).map_or(0, |s| s.len());
                let active_cats = prefs.enabled_categories.get(&id).map_or(0, |s| s.len());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).strong().color(FOREGROUND));
                    ui.label(
                        RichText::new(format!(
                            "· {marked} {} · {active_cats} {}",
                            tr(lang, "marked pins", "pin ditandai"),
                            tr(lang, "active categories", "kategori aktif")
                        ))
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );
                });
            }

            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(tr(lang, "Export JSON Backup", "Export Backup JSON"))
                    .clicked()
                {
                    let path = self.core.backup_default_path();
                    let res = self
                        .core
                        .progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .export_backup(&path);
                    self.status_banner = Some(match res {
                        Ok(()) => (
                            format!(
                                "{} {}",
                                tr(lang, "Backup saved to", "Backup tersimpan di"),
                                path.display()
                            ),
                            true,
                        ),
                        Err(e) => (format!("Export failed: {e}"), false),
                    });
                }
                if ui
                    .button(tr(lang, "Import JSON Backup", "Import Backup JSON"))
                    .clicked()
                {
                    let path = self.core.backup_default_path();
                    let res = self
                        .core
                        .progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .import_backup(&path);
                    self.core.bump_mark_gen();
                    self.status_banner = Some(match res {
                        Ok(n) => (
                            format!(
                                "{} {n} {}",
                                tr(lang, "Imported", "Berhasil import"),
                                tr(lang, "pins from backup.", "pin dari backup.")
                            ),
                            true,
                        ),
                        Err(e) => (format!("Import failed: {e}"), false),
                    });
                }

                if !self.confirm_reset {
                    if ui
                        .button(
                            RichText::new(tr(lang, "Reset Current Map", "Reset Map Saat Ini"))
                                .color(CRIMSON_ERR),
                        )
                        .clicked()
                    {
                        self.confirm_reset = true;
                    }
                } else {
                    if ui
                        .button(
                            RichText::new(tr(
                                lang,
                                "Confirm Clear Progress",
                                "Konfirmasi Hapus Progress",
                            ))
                            .color(CRIMSON_ERR),
                        )
                        .clicked()
                    {
                        let n = self
                            .core
                            .progress
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .reset_map_progress(prefs.selected_map_id);
                        self.core.bump_mark_gen();
                        self.confirm_reset = false;
                        self.status_banner = Some((
                            format!(
                                "{} ({n} {})",
                                tr(lang, "Local progress cleared", "Progress lokal direset"),
                                tr(lang, "pins removed", "pin dihapus")
                            ),
                            true,
                        ));
                    }
                    if ui.button(tr(lang, "Cancel", "Batal")).clicked() {
                        self.confirm_reset = false;
                    }
                }
            });
        });
    }
}

fn paint_account_avatar(
    ui: &egui::Ui,
    rect: egui::Rect,
    display_name: &str,
    avatar_tex: Option<&TextureHandle>,
    online: bool,
) {
    let p = ui.painter();
    let center = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    p.circle_filled(center, r, Color32::from_rgb(38, 36, 30));
    if let Some(tex) = avatar_tex {
        let inset = rect.shrink(1.5);
        p.image(
            tex.id(),
            inset,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let initial: String = display_name
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase();
        let glyph = if initial.is_empty() { "HL" } else { &initial };
        p.text(
            center,
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional((r * 0.72).max(11.0)),
            LAVENDER,
        );
    }
    p.circle_stroke(center, r - 0.5, Stroke::new(1.5_f32, AMETHYST));
    if online {
        let dot_pos = egui::pos2(rect.max.x - 4.0, rect.max.y - 4.0);
        p.circle_filled(dot_pos, 5.2, Color32::from_rgb(24, 29, 39));
        p.circle_filled(dot_pos, 3.6, SAGE_OK);
    }
}

fn overlay_switch(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 20.0), egui::Sense::click());
    let text = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
    let changed = resp.clicked() || text.clicked();
    if changed {
        *value = !*value;
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, label)
    });
    let t = ui.ctx().animate_bool(resp.id, *value);
    let track = if *value {
        Color32::from_rgb(136, 89, 232)
    } else {
        BORDER_HAIRLINE
    };
    ui.painter().rect_filled(rect, 10, track);
    ui.painter().circle_filled(
        rect.left_center() + Vec2::X * (10.0 + 14.0 * t),
        7.0,
        FOREGROUND,
    );
    changed
}

fn page_title(tab: ActiveTab, l: CatalogLang) -> (&'static str, &'static str) {
    match tab {
        ActiveTab::MapFilter => (
            tr(l, "Exploration", "Eksplorasi"),
            tr(
                l,
                "Choose which pins appear on your map and minimap.",
                "Pilih pin yang muncul di peta dan minimap.",
            ),
        ),
        ActiveTab::Farming => (
            tr(l, "Farming", "Farming"),
            tr(
                l,
                "Plan a gathering route for your character.",
                "Susun rute pengumpulan material karakter.",
            ),
        ),
        ActiveTab::Progress => (
            tr(l, "Progress", "Progres"),
            tr(
                l,
                "Review collected pins by category.",
                "Lihat pin yang sudah dikumpulkan per kategori.",
            ),
        ),
        ActiveTab::OverlayHotkey => (
            "Overlay",
            tr(
                l,
                "Customize the in-game display and shortcuts.",
                "Sesuaikan tampilan dalam game dan pintasan.",
            ),
        ),
        ActiveTab::Settings => (
            tr(l, "Settings", "Pengaturan"),
            tr(
                l,
                "Manage language and local backups.",
                "Kelola bahasa dan cadangan lokal.",
            ),
        ),
        ActiveTab::Profile => (
            tr(l, "Profile", "Profil"),
            tr(
                l,
                "Manage your HoYoLAB connection.",
                "Kelola koneksi HoYoLAB.",
            ),
        ),
    }
}
fn hero(ui: &mut egui::Ui, tab: ActiveTab, l: CatalogLang) {
    let height = if ui.available_height() < 610.0 {
        94.0
    } else {
        126.0
    };
    let (area, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let r = area.expand2(Vec2::new(26.0, 0.0));
    let p = ui.painter_at(r);
    let point = |x: f32, y: f32| r.min + Vec2::new(x * r.width(), y * height);
    p.rect_filled(r, 0, BG_SIDEBAR);
    let moon = point(0.80, 0.54);
    let mut halo = egui::Mesh::default();
    halo.colored_vertex(moon, Color32::from_rgb(164, 120, 235));
    for i in 0..=56 {
        let angle = std::f32::consts::TAU * i as f32 / 56.0;
        halo.colored_vertex(
            moon + Vec2::new(angle.cos() * r.width() * 0.41, angle.sin() * height * 1.9),
            BG_SIDEBAR,
        );
        if i > 0 {
            halo.add_triangle(0, i, i + 1);
        }
    }
    p.add(halo);
    for i in 1..92 {
        p.circle_filled(
            point(
                0.48 + (i * 139 % 313) as f32 / 605.0,
                (i * i * 71 % 199) as f32 / 270.0,
            ),
            if i % 7 == 0 { 1.3 } else { 0.65 },
            LAVENDER,
        );
    }
    for x in [0.35, 0.38] {
        p.circle_stroke(
            moon,
            x * height,
            Stroke::new(0.8_f32, Color32::from_white_alpha(80)),
        );
    }
    p.circle_filled(moon, height * 0.265, Color32::from_rgb(235, 218, 255));
    let points = [
        point(0.47, 0.39),
        point(0.54, 0.16),
        point(0.60, 0.31),
        point(0.67, 0.13),
        point(0.72, 0.36),
    ];
    for pt in points {
        p.line_segment(
            [pt - Vec2::Y * 4.0, pt + Vec2::Y * 4.0],
            Stroke::new(1.2_f32, LAVENDER),
        );
        p.line_segment(
            [pt - Vec2::X * 3.0, pt + Vec2::X * 3.0],
            Stroke::new(1.2_f32, LAVENDER),
        );
    }
    p.add(egui::Shape::line(
        points.to_vec(),
        Stroke::new(0.75_f32, Color32::from_white_alpha(80)),
    ));
    for (layer, color) in [
        Color32::from_rgb(108, 77, 164),
        Color32::from_rgb(66, 46, 109),
        Color32::from_rgb(34, 24, 58),
    ]
    .into_iter()
    .enumerate()
    {
        let mut mesh = egui::Mesh::default();
        for i in 0..=160u32 {
            let x = 0.32 + i as f32 * 0.68 / 160.0;
            let z = i as f32 + layer as f32 * 21.0;
            let y = 0.68
                + 0.125 * layer as f32
                + (z * 0.126).sin() * 0.115
                + (z * 0.31).sin() * 0.05
                + (z * 2.31).sin() * 0.025
                - (x - 0.89).max(0.0) * 2.1;
            let col = color.gamma_multiply(((x - 0.32) * 3.7).min(1.0));
            mesh.colored_vertex(point(x, y), col);
            mesh.colored_vertex(point(x, 1.0), col);
            if i > 0 {
                let k = i * 2;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k, k - 1, k + 1);
            }
        }
        p.add(mesh);
    }
    let (title, sub) = page_title(tab, l);
    for (y, text, font, color) in [
        (
            0.18,
            "K O M P A S   /   T E Y V A T",
            egui::FontId::proportional(10.0),
            LAVENDER,
        ),
        (
            0.49,
            title,
            egui::FontId::new(height * 0.29, egui::FontFamily::Name("title".into())),
            FOREGROUND,
        ),
        (0.80, sub, egui::FontId::proportional(13.0), FOREGROUND),
    ] {
        p.text(
            egui::pos2(area.left(), point(0.0, y).y),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            color,
        );
    }
}
#[allow(clippy::too_many_arguments)]
fn paint_category_tile(
    ui: &egui::Ui,
    rect: egui::Rect,
    name: &str,
    done: usize,
    total: usize,
    enabled: bool,
    hovered: bool,
    icon_tex: Option<&TextureHandle>,

    favorite: bool,
    lang: CatalogLang,
) {
    let p = ui.painter();
    let fill = if enabled {
        Color32::from_rgb(41, 30, 65)
    } else if hovered {
        SURFACE_HOVER
    } else {
        SURFACE_CARD
    };
    let border = if enabled {
        AMETHYST
    } else if hovered {
        Color32::from_rgb(151, 114, 219)
    } else {
        BORDER_HAIRLINE
    };
    p.rect(
        rect,
        CornerRadius::same(12),
        fill,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );

    let center = rect.center().x;
    let at = |dy| egui::pos2(center, rect.top() + dy);
    let icon_rect =
        egui::Rect::from_center_size(at(46.0), Vec2::splat(if hovered { 72.0 } else { 68.0 }));
    if let Some(tex) = icon_tex {
        p.image(
            tex.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        p.text(
            icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            "◆",
            egui::FontId::proportional(13.0),
            AMETHYST,
        );
    }

    let tick = egui::Rect::from_center_size(rect.min + Vec2::splat(17.0), Vec2::splat(15.0));
    p.rect(
        tick,
        4,
        if enabled {
            AMETHYST
        } else {
            Color32::TRANSPARENT
        },
        Stroke::new(1.0_f32, if enabled { AMETHYST } else { TEXT_MUTED }),
        egui::StrokeKind::Inside,
    );
    if enabled {
        let c = tick.center();
        p.add(egui::Shape::line(
            vec![
                c + Vec2::new(-4.0, 0.0),
                c + Vec2::new(-1.0, 3.0),
                c + Vec2::new(4.0, -3.0),
            ],
            Stroke::new(1.7_f32, BG_BASE),
        ));
    }
    p.text(
        rect.right_top() + Vec2::new(-18.0, 17.0),
        egui::Align2::CENTER_CENTER,
        if favorite { "\u{2605}" } else { "\u{2606}" },
        egui::FontId::proportional(19.0),
        if favorite { AMBER_WARN } else { TEXT_MUTED },
    );
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        egui::FontId::proportional(14.0),
        FOREGROUND,
    );
    job.wrap.max_width = rect.width() - 12.0;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = p.layout_job(job);
    p.galley(
        at(85.0) - Vec2::X * galley.size().x * 0.5,
        galley,
        FOREGROUND,
    );
    p.text(
        at(117.0),
        egui::Align2::CENTER_CENTER,
        format!(
            "{} / {} {}",
            total.saturating_sub(done),
            total,
            tr(lang, "left", "tersisa")
        ),
        egui::FontId::proportional(12.0),
        TEXT_MUTED,
    );
    let bar = egui::Rect::from_center_size(at(138.0), Vec2::new(rect.width() - 24.0, 4.0));
    p.rect_filled(bar, 2, Color32::from_white_alpha(22));
    if done > 0 {
        p.rect_filled(
            egui::Rect::from_min_size(
                bar.min,
                Vec2::new(
                    bar.width() * (done as f32 / total.max(1) as f32).min(1.0),
                    4.0,
                ),
            ),
            2,
            if enabled {
                AMETHYST
            } else {
                Color32::from_rgb(119, 105, 148)
            },
        );
    }
}
#[allow(clippy::too_many_arguments)]
fn paint_character_row(
    ui: &egui::Ui,
    rect: egui::Rect,
    name: &str,
    element: &str,
    rank: u8,
    selected: bool,
    hovered: bool,
    icon_tex: Option<&TextureHandle>,
) {
    let p = ui.painter();
    let fill = if selected {
        Color32::from_rgb(51, 36, 80)
    } else if hovered {
        SURFACE_HOVER
    } else {
        SURFACE_CARD
    };
    let border = if selected {
        LAVENDER
    } else if hovered {
        Color32::from_rgb(151, 114, 219)
    } else {
        BORDER_HAIRLINE
    };
    p.rect(
        rect,
        CornerRadius::same(12),
        fill,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );

    let icon_rect = egui::Rect::from_min_size(
        rect.min + Vec2::new(8.0, (rect.height() - 32.0) * 0.5),
        Vec2::splat(32.0),
    );
    if let Some(tex) = icon_tex {
        p.image(
            tex.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        p.circle_filled(icon_rect.center(), 14.0, Color32::from_rgb(24, 28, 36));
        p.text(
            icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            "★",
            egui::FontId::proportional(12.0),
            AMETHYST,
        );
    }

    let text_x = rect.min.x + 48.0;
    p.text(
        egui::pos2(text_x, rect.min.y + 15.0),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.0),
        if selected { LAVENDER } else { FOREGROUND },
    );
    p.text(
        egui::pos2(text_x, rect.min.y + 32.0),
        egui::Align2::LEFT_CENTER,
        format!("{element} · {rank}★"),
        egui::FontId::proportional(10.5),
        TEXT_MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_rows_and_farming_columns_fit_supported_widths() {
        for width in 160..=3840 {
            let w = width as f32;
            for gap in [4.0, 8.0, 12.0] {
                let (cols, tile) = category_grid(w, gap);
                assert!(tile > 0.0 && cols >= 1);
                assert!(cols as f32 * tile + (cols - 1) as f32 * gap + 18.0 <= w + 0.001);
            }
            if width >= 480 {
                let left = character_width(w);
                assert!(left >= 220.0 && w - left >= 240.0);
            }
        }
    }

    #[test]
    fn favorites_survive_reload_without_enabling_pins() {
        use crate::app_core::tests::{cleanup, fixture};
        let core = fixture(6);
        {
            let mut store = core.progress.lock().unwrap();
            let before = store.prefs.enabled_categories.clone();
            for id in 1..25 {
                store.toggle_favorite(2, id);
                store.toggle_favorite(7, id);
                store.toggle_favorite(7, id);
            }
            let saved = crate::progress::ProgressStore::load(
                core.paths.cache_dir.join("overlay_state/progress.json"),
            );
            assert_eq!(saved.prefs.favorite_categories[&2].len(), 24);
            assert!(saved.prefs.favorite_categories[&7].is_empty());
            assert_eq!(saved.prefs.enabled_categories, before);
        }
        cleanup(&core);
    }

    #[test]
    fn amethyst_pages_render_in_both_languages() {
        use crate::app_core::tests::{cleanup, fixture};
        use eframe::App;
        let core = fixture(6);
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = KompasAppUi::new(&cc, core.clone());
        let mut frame = eframe::Frame::_new_kittest();
        for lang in [CatalogLang::En, CatalogLang::Id] {
            core.progress.lock().unwrap().prefs.catalog_lang = lang;
            for tab in [
                ActiveTab::MapFilter,
                ActiveTab::Progress,
                ActiveTab::Profile,
                ActiveTab::OverlayHotkey,
                ActiveTab::Settings,
                ActiveTab::Farming,
            ] {
                app.tab = tab;
                for size in [Vec2::new(780.0, 520.0), Vec2::new(1280.0, 720.0)] {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    let output = ctx.run(input, |ctx| app.update(ctx, &mut frame));
                    assert!(output.shapes.iter().any(|v|matches!(&v.shape,egui::Shape::Text(t) if t.galley.text()==page_title(tab,lang).0)));
                }
            }
        }
        cleanup(&core);
    }
    #[test]
    fn farming_rows_stack_vertically_and_tray_stops_painting() {
        use crate::app_core::tests::{cleanup, fixture};
        use eframe::App;

        let core = fixture(6);
        *core.characters.lock().unwrap() = (0..100)
            .map(|i| kt_net::farming::CharacterSummary {
                id: i.to_string(),
                name: format!("Fixture {i}"),
                element: "Geo".into(),
                rank: 4,
                icon_url: String::new(),
            })
            .collect();
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = KompasAppUi::new(&cc, core.clone());
        app.tab = ActiveTab::Farming;
        let mut frame = eframe::Frame::_new_kittest();
        for (w, h) in [(780., 520.), (960., 650.), (1280., 720.), (1920., 1080.)] {
            for hidden in [false, true] {
                app.hidden_to_tray = hidden;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, h))),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| app.update(ctx, &mut frame));
                let rows: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text().starts_with("Fixture ") => {
                            Some(t.pos)
                        }
                        _ => None,
                    })
                    .collect();
                if hidden {
                    assert!(rows.is_empty());
                } else {
                    assert!(rows.len() >= 2 && rows.len() < 100);
                    assert!(
                        rows.windows(2)
                            .all(|pair| pair[1].x == pair[0].x && pair[1].y > pair[0].y)
                    );
                }
            }
        }
        cleanup(&core);
    }
}
