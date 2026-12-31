//! Apparence « façon Musique » : police du système (San Francisco sur Mac, Segoe UI sur Windows), couleurs claires
//! ou sombres selon le système, coins arrondis, interrupteurs et réglages groupés en cartes.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, RichText, Stroke, TextStyle, Theme, Ui};
use std::sync::Arc;
use eframe::egui::epaint::text::Blob;

pub use egui_phosphor::regular as ic;
use std::sync::atomic::{AtomicU32, Ordering};

/// Couleurs d'accent proposées (celles de macOS).
pub const ACCENTS: [(&str, &str, Color32); 8] = [
    ("rouge", "Rouge", Color32::from_rgb(250, 45, 72)),
    ("rose", "Rose", Color32::from_rgb(255, 55, 135)),
    ("orange", "Orange", Color32::from_rgb(255, 140, 0)),
    ("vert", "Vert", Color32::from_rgb(40, 185, 80)),
    ("bleu", "Bleu", Color32::from_rgb(0, 122, 255)),
    ("indigo", "Indigo", Color32::from_rgb(88, 86, 214)),
    ("violet", "Violet", Color32::from_rgb(175, 82, 222)),
    ("graphite", "Graphite", Color32::from_rgb(132, 132, 140)),
];

static ACCENT_RGB: AtomicU32 = AtomicU32::new(0xFA2D48);
static TINT_RGB: AtomicU32 = AtomicU32::new(0x3478F6);

/// Couleur des icônes de la barre latérale et des « ••• » : comme dans Musique sur Mac, celle choisie dans
/// Réglages Système (bleu par défaut) ; ailleurs, la couleur d'accent de l'appli.
pub fn tint() -> Color32 {
    if !cfg!(target_os = "macos") { return accent() }
    let v = TINT_RGB.load(Ordering::Relaxed);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Lit la couleur d'accent de macOS (defaults read -g AppleAccentColor ; absente = bleu).
fn read_system_tint() {
    if !cfg!(target_os = "macos") { return }
    let v = std::process::Command::new("defaults").args(["read", "-g", "AppleAccentColor"]).output().ok()
        .and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.trim().parse::<i32>().ok());
    let c: u32 = match v { Some(-1) => 0x8C8C8C, Some(0) => 0xFF5257, Some(1) => 0xF7821B, Some(2) => 0xFFC600, Some(3) => 0x62BA46,
                           Some(5) => 0xA550A7, Some(6) => 0xF74F9E, _ => 0x3478F6 };
    TINT_RGB.store(c, Ordering::Relaxed);
}

/// Fenêtre sans barre de titre sur Mac (boutons rouge, orange, vert posés sur la barre latérale, comme Musique).
pub fn mac_chrome() -> bool { cfg!(target_os = "macos") && std::env::var("MELO_TITRE_CLASSIQUE").is_err() }

/// Couleur d'accent choisie dans les réglages.
pub fn accent() -> Color32 {
    let v = ACCENT_RGB.load(Ordering::Relaxed);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Applique la couleur d'accent (nom des réglages) à toute l'interface.
pub fn set_accent(ctx: &egui::Context, name: &str) {
    let c = ACCENTS.iter().find(|a| a.0 == name).map(|a| a.2).unwrap_or(ACCENTS[0].2);
    ACCENT_RGB.store(((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32, Ordering::Relaxed);
    ctx.all_styles_mut(|s| {
        s.visuals.selection.bg_fill = c;
        s.visuals.hyperlink_color = c;
        s.visuals.text_cursor.stroke.color = c;
    });
}

/// Mode clair, sombre ou celui du système.
pub fn set_mode(ctx: &egui::Context, mode: &str) {
    ctx.set_theme(match mode { "light" => egui::ThemePreference::Light, "dark" => egui::ThemePreference::Dark, _ => egui::ThemePreference::System });
}

/// Graisse (polices variables) : 400 normal, 590 semi-gras, 700 gras.
pub fn w(t: impl Into<String>, weight: f32) -> RichText { RichText::new(t).variation(*b"wght", weight) }
pub fn semibold(t: impl Into<String>) -> RichText { w(t, 590.0).strong() }
pub fn title(t: impl Into<String>) -> RichText { w(t, 700.0).size(30.0).strong() }
pub fn section(t: impl Into<String>) -> RichText { w(t, 700.0).size(17.0).strong() }
/// Icône pleine (lecture, pause…), pour les commandes principales.
pub fn filled(icon: &str, size: f32) -> RichText { RichText::new(icon).family(FontFamily::Name("phosphor-fill".into())).size(size) }

/// Fichier de police projeté en mémoire, sans copie : seules les pages des caractères dessinés sont lues, et elles
/// restent partagées avec le cache du système (une police chinoise/japonaise fait 4 à 30 Mo).
fn map_font(path: impl AsRef<std::path::Path>) -> Option<Blob> {
    let f = std::fs::File::open(path).ok()?;
    // Sûr en pratique : les polices du système ne sont pas réécrites sur place (une mise à jour pose un nouveau fichier)
    let m = unsafe { memmap2::Mmap::map(&f) }.ok()?;
    (m.len() > 0).then(|| Arc::new(m) as Blob)
}

fn system_font() -> Option<(Blob, u32)> {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/HelveticaNeue.ttc"]
    } else if cfg!(windows) {
        &["C:\\Windows\\Fonts\\SegUIVar.ttf", "C:\\Windows\\Fonts\\segoeui.ttf"]
    } else {
        &["/usr/share/fonts/truetype/inter/Inter-Variable.ttf", "/usr/share/fonts/opentype/inter/InterVariable.ttf",
          "/usr/share/fonts/cantarell/Cantarell-VF.otf", "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"]
    };
    candidates.iter().find_map(|p| map_font(p).map(|d| (d, 0)))
        // Ailleurs (Fedora, Bazzite, Arch…) : la police sans empattement choisie dans le système, d'après fontconfig
        .or_else(|| fc_match("sans-serif").and_then(|(p, i)| map_font(p).map(|d| (d, i))))
}

/// Linux : fichier de police que fontconfig donne pour un motif (« sans-serif », « sans-serif:charset=30af »).
fn fc_match(pattern: &str) -> Option<(String, u32)> {
    if cfg!(any(target_os = "macos", windows)) { return None }
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", pattern]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut lines = text.lines();
    let file = lines.next()?.trim().to_string();
    let index = lines.next().and_then(|i| i.trim().parse().ok()).unwrap_or(0);
    let ext = file.rsplit('.').next().unwrap_or("").to_lowercase();
    (out.status.success() && ["ttf", "otf", "ttc"].contains(&ext.as_str())).then_some((file, index))
}

/// Polices de secours du système pour les écritures que la police principale n'a pas (chinois, japonais,
/// coréen, arabe, thaï…) : sans elles, ces titres s'affichaient en carrés vides. La première trouvée de chaque groupe.
fn fallback_fonts() -> Vec<(String, Blob)> {
    let groups: &[&[&str]] = if cfg!(target_os = "macos") {
        &[&["/System/Library/Fonts/Hiragino Sans GB.ttc", "/System/Library/Fonts/STHeiti Medium.ttc", "/System/Library/Fonts/STHeiti Light.ttc"],
          &["/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"],
          &["/System/Library/Fonts/AppleSDGothicNeo.ttc"],
          &["/System/Library/Fonts/Supplemental/Arial Unicode.ttf"]]
    } else if cfg!(windows) {
        &[&["C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\simsun.ttc"],
          &["C:\\Windows\\Fonts\\YuGothM.ttc", "C:\\Windows\\Fonts\\meiryo.ttc", "C:\\Windows\\Fonts\\msgothic.ttc"],
          &["C:\\Windows\\Fonts\\malgun.ttf"],
          &["C:\\Windows\\Fonts\\seguisym.ttf"], &["C:\\Windows\\Fonts\\arial.ttf"]]
    } else {
        &[&["/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc", "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            // Fedora, Bazzite
            "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc", "/usr/share/fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc",
            "/usr/share/fonts/google-droid-sans-fonts/DroidSansFallbackFull.ttf"],
          &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf"]]
    };
    let mut out: Vec<(String, Blob)> = groups.iter().enumerate().filter_map(|(i, g)| g.iter().find_map(map_font).map(|d| (format!("secours{i}"), d))).collect();
    // Linux sans police chinoise/japonaise/coréenne aux emplacements connus : celle que fontconfig trouve pour « ク »
    if !cfg!(any(target_os = "macos", windows)) && !out.iter().any(|(n, _)| n == "secours0")
        && let Some(d) = fc_match("sans-serif:charset=30af").filter(|(_, i)| *i == 0).and_then(|(p, _)| map_font(p)) {
        out.insert(0, ("secours0".into(), d));
    }
    out
}

pub fn install(ctx: &egui::Context) {
    read_system_tint();
    let mut fonts = egui::FontDefinitions::default();
    if let Some((data, index)) = system_font() {
        fonts.font_data.insert("systeme".into(), Arc::new(egui::FontData::from_blob(data, index)));
        if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) { f.insert(0, "systeme".into()) }
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    egui_phosphor::add_font_bytes_as_family(&mut fonts, "phosphor-fill", egui_phosphor::Variant::Fill.font_bytes());
    for (name, data) in fallback_fonts() {
        fonts.font_data.insert(name.clone(), Arc::new(egui::FontData::from_blob(data, 0)));
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(f) = fonts.families.get_mut(&fam) { f.push(name.clone()) }
        }
    }
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::proportional(19.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ].into();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(12.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.window_margin = egui::Margin::same(18);
        s.spacing.slider_rail_height = 4.0;
        s.spacing.slider_width = 160.0;
        s.spacing.combo_width = 180.0;
        s.spacing.scroll.bar_width = 7.0;
        s.spacing.scroll.floating = true;
        s.spacing.scroll.floating_allocated_width = 0.0;
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.selection.bg_fill = ACCENTS[0].2;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.hyperlink_color = ACCENTS[0].2;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(70) };
        v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(50) };
        v.collapsing_header_frame = false;
        v.indent_has_left_vline = false;

        for wv in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            wv.corner_radius = CornerRadius::same(7);
            wv.expansion = 0.0;
        }
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.active.bg_stroke = Stroke::NONE;
        v.widgets.open.bg_stroke = Stroke::NONE;
    });
    ctx.style_mut_of(Theme::Light, |s| {
        let v = &mut s.visuals;
        let ink = Color32::from_rgb(29, 29, 31);
        v.panel_fill = Color32::WHITE;
        v.window_fill = Color32::from_rgb(252, 252, 253);
        v.window_stroke = Stroke::new(1.0, Color32::from_black_alpha(22));
        v.faint_bg_color = Color32::from_rgb(243, 243, 243);
        v.extreme_bg_color = Color32::from_rgb(237, 237, 239);
        v.override_text_color = None;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(226, 226, 228));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(60, 60, 67));
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(236, 236, 240);
        v.widgets.inactive.bg_fill = Color32::from_rgb(222, 222, 228);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(226, 226, 231);
        v.widgets.hovered.bg_fill = Color32::from_rgb(212, 212, 219);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(214, 214, 220);
        v.widgets.active.bg_fill = Color32::from_rgb(200, 200, 208);
        v.widgets.active.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(226, 226, 231);
        v.widgets.open.fg_stroke = Stroke::new(1.0, ink);
    });
    ctx.style_mut_of(Theme::Dark, |s| {
        let v = &mut s.visuals;
        let ink = Color32::from_rgb(245, 245, 247);
        v.panel_fill = Color32::from_rgb(30, 30, 30);
        v.window_fill = Color32::from_rgb(40, 40, 43);
        v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(22));
        v.faint_bg_color = Color32::from_rgb(37, 37, 38);
        v.extreme_bg_color = Color32::from_rgb(50, 50, 52);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(56, 56, 58));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(205, 205, 210));
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(54, 54, 58);
        v.widgets.inactive.bg_fill = Color32::from_rgb(70, 70, 74);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(66, 66, 70);
        v.widgets.hovered.bg_fill = Color32::from_rgb(82, 82, 86);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(78, 78, 82);
        v.widgets.active.bg_fill = Color32::from_rgb(96, 96, 100);
        v.widgets.active.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(66, 66, 70);
        v.widgets.open.fg_stroke = Stroke::new(1.0, ink);
    });
}

fn dark(ui: &Ui) -> bool { ui.visuals().dark_mode }

/// Fond de la barre latérale et du panneau des paroles (couleurs relevées sur Musique de macOS).
pub fn sidebar_fill(ui: &Ui) -> Color32 {
    if dark(ui) { Color32::from_rgb(42, 42, 44) } else { Color32::from_rgb(236, 237, 238) }
}
/// Entrée choisie de la barre latérale.
pub fn sidebar_sel(ui: &Ui) -> Color32 {
    if dark(ui) { Color32::from_rgb(70, 70, 73) } else { Color32::from_rgb(214, 215, 216) }
}
/// Filet entre la barre latérale et le contenu.
pub fn divider(ui: &Ui) -> Stroke {
    Stroke::new(1.0, if dark(ui) { Color32::from_rgb(14, 14, 14) } else { Color32::from_rgb(211, 211, 212) })
}
/// Fond du mini-lecteur flottant (verre dépoli imité : presque opaque).
pub fn glass_fill(ui: &Ui) -> Color32 {
    if dark(ui) { Color32::from_rgba_unmultiplied(48, 48, 50, 242) } else { Color32::from_rgba_unmultiplied(248, 248, 248, 242) }
}
/// Fond d'une carte de réglages.
pub fn card_fill(ui: &Ui) -> Color32 {
    if dark(ui) { Color32::from_rgb(40, 40, 43) } else { Color32::from_rgb(246, 246, 248) }
}
/// Surbrillance au survol et sélection (lignes, entrées).
pub fn hover_fill(ui: &Ui) -> Color32 { if dark(ui) { Color32::from_white_alpha(10) } else { Color32::from_black_alpha(8) } }
pub fn selected_fill(ui: &Ui) -> Color32 { if dark(ui) { Color32::from_white_alpha(24) } else { Color32::from_black_alpha(18) } }
/// Ligne sur deux d'une liste (comme les tableaux de Musique).
pub fn stripe_fill(ui: &Ui) -> Color32 { if dark(ui) { Color32::from_rgb(38, 38, 39) } else { Color32::from_rgb(243, 243, 243) } }
pub fn hairline(ui: &Ui) -> Stroke { ui.visuals().widgets.noninteractive.bg_stroke }
pub fn weak(ui: &Ui) -> Color32 { ui.visuals().weak_text_color() }
pub fn ink(ui: &Ui) -> Color32 { ui.visuals().strong_text_color() }

/// Entrée de la barre latérale : icône de couleur, texte, sélection en pastille grise arrondie (comme Musique).
pub fn sidebar_item(ui: &mut Ui, icon: &str, label: &str, badge: Option<String>, selected: bool) -> egui::Response {
    let (resp, icon_rect) = sidebar_row(ui, label, badge, selected);
    if !icon.is_empty() {
        ui.painter().text(icon_rect.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(18.0), tint());
    }
    resp
}

/// Ligne de la barre latérale sans icône ; renvoie aussi la case où dessiner l'icône ou la pochette.
pub fn sidebar_row(ui: &mut Ui, label: &str, badge: Option<String>, selected: bool) -> (egui::Response, egui::Rect) {
    let h = 32.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 8, sidebar_sel(ui));
    } else if resp.hovered() {
        p.rect_filled(rect, 8, hover_fill(ui));
    }
    let text = ink(ui);
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 21.0, rect.center().y), egui::vec2(22.0, 22.0));
    let x = rect.left() + 41.0;
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text);
    let max = rect.right() - x - if badge.is_some() { 30.0 } else { 6.0 };
    let clip = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + max, rect.bottom()));
    p.with_clip_rect(clip).galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, text);
    if let Some(b) = badge {
        let g = ui.painter().layout_no_wrap(b, FontId::proportional(10.5), Color32::WHITE);
        let pill = egui::Rect::from_center_size(egui::pos2(rect.right() - 8.0 - (g.size().x + 10.0) / 2.0, rect.center().y), egui::vec2((g.size().x + 10.0).max(18.0), 17.0));
        p.rect_filled(pill, 8.5, accent());
        p.galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
    }
    (resp, icon_rect)
}

/// Titre de rubrique de la barre latérale (« Bibliothèque »…).
pub fn sidebar_header(ui: &mut Ui, t: &str) {
    ui.add_space(14.0);
    ui.horizontal(|ui| { ui.add_space(8.0); ui.label(w(t, 600.0).size(11.0).color(weak(ui))); });
    ui.add_space(4.0);
}

/// Interrupteur façon macOS.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let size = egui::vec2(34.0, 20.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let off = if dark(ui) { Color32::from_rgb(72, 72, 76) } else { Color32::from_rgb(218, 218, 224) };
    let bg = lerp_color(off, accent(), t);
    let r = rect.height() / 2.0;
    ui.painter().rect_filled(rect, r, bg);
    let cx = egui::lerp((rect.left() + r)..=(rect.right() - r), t);
    let c = egui::pos2(cx, rect.center().y);
    ui.painter().circle_filled(c + egui::vec2(0.0, 0.6), r - 1.6, Color32::from_black_alpha(28));
    ui.painter().circle_filled(c, r - 2.0, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Groupe de réglages : titre au-dessus, carte arrondie, lignes séparées par un filet.
pub struct Group<'a> { ui: &'a mut Ui, first: bool }

pub fn group(ui: &mut Ui, heading: &str, add: impl FnOnce(&mut Group)) {
    if !heading.is_empty() {
        ui.add_space(16.0);
        ui.horizontal(|ui| { ui.add_space(4.0); ui.label(w(heading, 600.0).size(13.0).strong()); });
        ui.add_space(4.0);
    }
    let fill = card_fill(ui);
    let stroke = hairline(ui);
    egui::Frame::new().fill(fill).stroke(stroke).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width().min(760.0));
        let mut g = Group { ui, first: true };
        add(&mut g);
    });
}

/// Note discrète sous une carte de réglages.
pub fn footnote(ui: &mut Ui, t: &str) {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| { ui.add_space(4.0); ui.set_max_width(740.0); ui.label(RichText::new(t).size(11.0).color(weak(ui))); });
}

impl Group<'_> {
    fn sep(&mut self) {
        if !self.first {
            let r = self.ui.available_rect_before_wrap();
            let y = r.top();
            self.ui.painter().hline(r.left()..=r.right(), y, hairline(self.ui));
        }
        self.first = false;
    }
    /// Ligne : libellé (et explication) à gauche, contrôle à droite.
    pub fn row<R>(&mut self, label: &str, help: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
        self.sep();
        let mut out = None;
        self.ui.horizontal(|ui| {
            ui.set_min_height(if help.is_empty() { 38.0 } else { 48.0 });
            let mut lid = None;
            if help.is_empty() { lid = Some(ui.label(RichText::new(label)).id) } else {
                ui.vertical(|ui| {
                    ui.add_space(7.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    lid = Some(ui.label(RichText::new(label)).id);
                    ui.label(RichText::new(help).size(11.0).color(weak(ui)));
                });
            }
            // Le libellé nomme les contrôles de la ligne (lecteurs d'écran), voir `named_by_row`
            if let Some(id) = lid { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("libelle-ligne"), id)); }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { out = Some(control(ui)); });
        });
        out.unwrap()
    }
    pub fn ui(&self) -> &Ui { self.ui }
    /// Ligne avec une icône d'état : le texte passe à la ligne au lieu de glisser sous les boutons.
    pub fn line(&mut self, icon: &str, tint: Color32, label: &str, help: &str, control: impl FnOnce(&mut Ui)) {
        self.sep();
        self.ui.allocate_ui_with_layout(egui::vec2(self.ui.available_width(), 46.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.set_min_height(46.0);
            control(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if !icon.is_empty() { ui.label(RichText::new(icon).size(20.0).color(tint)); }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(if help.is_empty() { 14.0 } else { 6.0 });
                    ui.add(egui::Label::new(RichText::new(label)).truncate());
                    if !help.is_empty() { ui.add(egui::Label::new(RichText::new(help).size(11.0).color(weak(ui))).wrap()); }
                    ui.add_space(6.0);
                });
            });
        });
    }
    /// Ligne avec interrupteur.
    pub fn toggle(&mut self, label: &str, help: &str, on: &mut bool) -> bool {
        self.row(label, help, |ui| toggle(ui, on).changed())
    }
    /// Ligne avec un curseur.
    pub fn slider<N: egui::emath::Numeric>(&mut self, label: &str, help: &str, v: &mut N, range: std::ops::RangeInclusive<N>, fmt: impl Fn(f64) -> String) -> bool {
        // Réglage centré sur zéro (balance, pré-ampli) : pas de remplissage depuis la gauche
        let bipolar = range.start().to_f64() < 0.0 && range.end().to_f64() > 0.0;
        self.row(label, help, |ui| {
            if bipolar { ui.visuals_mut().slider_trailing_fill = false }
            let r = ui.add(egui::Slider::new(v, range).show_value(false));
            named_by_row(ui, &r);
            ui.add_sized([64.0, 20.0], egui::Label::new(RichText::new(fmt(v.to_f64())).color(weak(ui)).size(12.0)));
            r.changed()
        })
    }
    /// Ligne avec menu de choix.
    pub fn choice(&mut self, label: &str, help: &str, value: &mut String, options: &[(&str, &str)]) -> bool {
        let id = format!("choice:{label}");
        self.row(label, help, |ui| {
            let mut ch = false;
            let cur = options.iter().find(|o| o.0 == value.as_str()).map(|o| o.1).unwrap_or("");
            let r = egui::ComboBox::from_id_salt(id).selected_text(cur).width(210.0).show_ui(ui, |ui| {
                for (v, l) in options { ch |= ui.selectable_value(value, v.to_string(), *l).changed(); }
            });
            named_by_row(ui, &r.response);
            ch
        })
    }
    /// Contenu libre sur toute la largeur.
    pub fn full(&mut self, add: impl FnOnce(&mut Ui)) {
        self.sep();
        self.ui.add_space(9.0);
        add(self.ui);
        self.ui.add_space(9.0);
    }
}

fn label_with_icon(icon: &str, label: &str) -> String {
    match (icon.is_empty(), label.is_empty()) { (true, _) => label.into(), (_, true) => icon.into(), _ => format!("{icon}  {label}") }
}

/// Bouton principal (couleur d'accent, texte blanc), en pastille.
pub fn primary(ui: &mut Ui, icon: &str, label: &str) -> egui::Response {
    ui.add(egui::Button::new(semibold(label_with_icon(icon, label)).color(Color32::WHITE)).fill(accent()).corner_radius(8).min_size(egui::vec2(96.0, 30.0)))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
/// Bouton secondaire (gris, texte de couleur comme dans Musique).
pub fn secondary(ui: &mut Ui, icon: &str, label: &str) -> egui::Response {
    ui.add(egui::Button::new(semibold(label_with_icon(icon, label)).color(accent())).corner_radius(8).min_size(egui::vec2(96.0, 30.0)))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
/// Bouton discret de barre d'outils (icône et texte).
pub fn tool(ui: &mut Ui, icon: &str, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label_with_icon(icon, label))).corner_radius(8).min_size(egui::vec2(0.0, 28.0)))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
/// Bouton rouge pour les actions qui effacent.
pub fn danger(ui: &mut Ui, icon: &str, label: &str) -> egui::Response {
    let c = if dark(ui) { Color32::from_rgb(255, 105, 97) } else { Color32::from_rgb(215, 0, 21) };
    ui.add(egui::Button::new(RichText::new(label_with_icon(icon, label)).color(c)).corner_radius(8).min_size(egui::vec2(0.0, 28.0)))
}

/// Bouton icône sans fond (barre de lecture), avec rond au survol.
pub fn icon_button(ui: &mut Ui, icon: &str, size: f32, color: Color32) -> egui::Response {
    icon_button_rt(ui, RichText::new(icon).size(size), size, color)
}
pub fn icon_button_rt(ui: &mut Ui, text: RichText, size: f32, color: Color32) -> egui::Response {
    let side = size + 14.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() { ui.painter().circle_filled(rect.center(), side / 2.0, hover_fill(ui)); }
        let scale = if resp.is_pointer_button_down_on() { 0.92 } else { 1.0 };
        let g = egui::WidgetText::from(text.color(color).size(size * scale)).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body);
        ui.painter().galley(rect.center() - g.size() / 2.0, g, color);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Bulle d'aide, et le même nom pour VoiceOver ou Narrateur (une icône seule n'en a pas).
pub fn named(r: egui::Response, label: &str) -> egui::Response {
    let name = label.split("  (").next().unwrap_or(label);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    r.on_hover_text(label)
}

/// Trois points pleins « ••• » (menu d'un morceau, comme dans Musique).
pub fn dots(ui: &Ui, center: egui::Pos2, color: Color32, r: f32) {
    for k in [-1.0, 0.0, 1.0] { ui.painter().circle_filled(center + egui::vec2(k * r * 3.2, 0.0), r, color); }
}

/// Bouton « ••• ».
pub fn dots_button(ui: &mut Ui, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Plus"));
    if resp.hovered() { ui.painter().circle_filled(rect.center(), 16.0, hover_fill(ui)); }
    dots(ui, rect.center(), color, 1.9);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Contrôle segmenté (choix exclusif) façon macOS.
pub fn segmented(ui: &mut Ui, selected: &mut usize, labels: &[&str]) -> bool {
    let mut changed = false;
    let font = FontId::proportional(12.5);
    let widths: Vec<f32> = labels.iter().map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), Color32::WHITE).size().x + 26.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, 28.0), egui::Sense::hover());
    let bg = if dark(ui) { Color32::from_rgb(48, 48, 52) } else { Color32::from_rgb(234, 234, 238) };
    ui.painter().rect_filled(rect, 8, bg);
    let mut x = rect.left() + 2.0;
    for (i, (l, wd)) in labels.iter().zip(&widths).enumerate() {
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), egui::vec2(*wd, rect.height() - 4.0));
        let resp = ui.interact(r, ui.scope_id().with(("seg", l, i)), egui::Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, *selected == i, *l));
        if resp.clicked() && *selected != i { *selected = i; changed = true }
        let on = *selected == i;
        if on {
            let fill = if dark(ui) { Color32::from_rgb(92, 92, 98) } else { Color32::WHITE };
            ui.painter().rect_filled(r.translate(egui::vec2(0.0, 0.5)), 6, Color32::from_black_alpha(20));
            ui.painter().rect_filled(r, 6, fill);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 6, hover_fill(ui));
        }
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *l, font.clone(), if on { ink(ui) } else { ui.visuals().text_color() });
        x += wd;
    }
    changed
}

/// Champ de recherche arrondi avec loupe et bouton pour effacer.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32, id: &str) -> egui::Response {
    let fill = ui.visuals().extreme_bg_color;
    let mut out = None;
    egui::Frame::new().fill(fill).corner_radius(14).inner_margin(egui::Margin { left: 10, right: 6, top: 0, bottom: 0 }).show(ui, |ui| {
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(ic::MAGNIFYING_GLASS).size(14.0).color(weak(ui)));
            let clear_w = if text.is_empty() { 0.0 } else { 20.0 };
            let r = ui.add(egui::TextEdit::singleline(text).id_salt(id).hint_text(hint).frame(egui::Frame::NONE).desired_width(ui.available_width() - clear_w).margin(egui::vec2(2.0, 0.0)).min_size(egui::vec2(0.0, 28.0)).align(egui::Align2::LEFT_CENTER));
            // Nom lu par VoiceOver / Narrateur (le texte grisé n'en est pas un)
            let hint_s = hint.to_string();
            ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(hint_s));
            if !text.is_empty() && icon_button(ui, ic::X_CIRCLE, 12.0, weak(ui)).clicked() { text.clear(); }
            out = Some(r);
        });
    });
    out.unwrap()
}

/// Titre de page, avec une ligne d'information discrète à côté.
pub fn page_title(ui: &mut Ui, t: &str, info: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(title(t));
        if !info.is_empty() { ui.add_space(4.0); ui.label(RichText::new(info).color(weak(ui))); }
    });
    ui.add_space(10.0);
}

/// Page vide : grande icône, titre, explication.
pub fn empty_state(ui: &mut Ui, icon: &str, t: &str, text: &str) {
    ui.add_space(50.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(icon).size(46.0).color(weak(ui).gamma_multiply(0.7)));
        ui.add_space(8.0);
        ui.label(w(t, 650.0).size(17.0).strong());
        ui.add_space(2.0);
        ui.set_max_width(440.0);
        ui.label(RichText::new(text).color(weak(ui)));
    });
    ui.add_space(20.0);
}

/// Curseur fin (volume) : piste grise, partie remplie, bouton visible au survol.
pub fn thin_slider(ui: &mut Ui, value: &mut f32, width: f32) -> egui::Response { thin_slider_ex(ui, value, width, false) }

/// Idem, réglable aussi à la molette (seulement hors d'une page qui défile : sinon faire défiler la page au-dessus
/// du curseur changeait le volume). La molette est alors gardée pour le curseur.
pub fn thin_slider_wheel(ui: &mut Ui, value: &mut f32, width: f32) -> egui::Response { thin_slider_ex(ui, value, width, true) }

fn thin_slider_ex(ui: &mut Ui, value: &mut f32, width: f32, wheel: bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(width, 20.0), egui::Sense::click_and_drag());
    let v0 = *value as f64;
    resp.widget_info(|| egui::WidgetInfo::slider(true, v0, "Volume"));
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(width - 10.0, 4.0));
    if let Some(p) = resp.interact_pointer_pos() && (resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on()) {
        *value = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
        resp.mark_changed();
    }
    if wheel && resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y + i.smooth_scroll_delta.x);
        if scroll.abs() > 0.1 {
            *value = (*value + scroll / 400.0).clamp(0.0, 1.0);
            resp.mark_changed();
            ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        }
    }
    let active = resp.hovered() || resp.dragged();
    let p = ui.painter();
    let h = if active { 5.0 } else { 4.0 };
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(width - 10.0, h));
    p.rect_filled(track, h / 2.0, weak(ui).gamma_multiply(0.3));
    let done = egui::Rect::from_min_max(track.min, egui::pos2(track.left() + track.width() * *value, track.max.y));
    p.rect_filled(done, h / 2.0, if active { accent() } else { weak(ui) });
    if active {
        let c = egui::pos2(done.right(), track.center().y);
        p.circle_filled(c + egui::vec2(0.0, 0.8), 7.0, Color32::from_black_alpha(35));
        p.circle_filled(c, 6.5, Color32::WHITE);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Pastille de texte (format, état…).
pub fn chip(ui: &mut Ui, t: &str, color: Color32) {
    egui::Frame::new().fill(color.gamma_multiply(0.14)).corner_radius(5).inner_margin(egui::Margin::symmetric(5, 1)).show(ui, |ui| {
        ui.label(RichText::new(t).size(10.0).color(color).strong());
    });
}

/// Texte sur une ligne, coupé par « … » s'il dépasse `rect`, centré verticalement.
pub fn paint_text(ui: &Ui, rect: egui::Rect, text: RichText, color: Color32) {
    if rect.width() < 8.0 { return }
    let mut job = egui::text::LayoutJob::default();
    text.color(color).append_to(&mut job, ui.style(), egui::FontSelection::Default, egui::Align::LEFT);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let g = ui.painter().layout_job(job);
    ui.painter().galley(egui::pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, color);
}

/// Pochette de remplacement : dégradé doux de la couleur d'accent et note de musique.
pub fn placeholder(ui: &Ui, rect: egui::Rect, rounding: f32, icon: &str) {
    let c = accent();
    ui.painter().rect_filled(rect, rounding, c.gamma_multiply(if dark(ui) { 0.28 } else { 0.16 }));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(rect.height() * 0.38), c);
}

/// Pastille ronde avec initiales (artistes sans photo), couleur tirée du nom.
pub fn initials(ui: &Ui, rect: egui::Rect, name: &str) {
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let base = ACCENTS[(h as usize) % 7].2;
    let top = lerp_color(base, Color32::WHITE, 0.25);
    ui.painter().circle_filled(rect.center(), rect.width() / 2.0, lerp_color(top, base, 0.5));
    let letters: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase();
    let letters = if letters.is_empty() { "?".into() } else { letters };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letters, FontId::proportional(rect.width() * 0.34), Color32::WHITE);
}

/// Ombre portée douce sous une pochette.
pub fn shadow(ui: &Ui, rect: egui::Rect, rounding: f32) {
    let s = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if dark(ui) { 90 } else { 40 }) };
    ui.painter().add(s.as_shape(rect, rounding));
}

/// Égaliseur 10 bandes : curseurs verticaux à glisser, courbe tracée entre eux, double-clic pour remettre à 0.
pub fn eq_editor(ui: &mut Ui, gains: &mut [f32; 10], enabled: bool) -> bool {
    const LABELS: [&str; 10] = ["32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
    let mut changed = false;
    let w = ui.available_width().min(700.0);
    let h = 170.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h + 22.0), egui::Sense::hover());
    let area = egui::Rect::from_min_max(rect.min + egui::vec2(40.0, 8.0), egui::pos2(rect.right() - 10.0, rect.top() + h));
    let p = ui.painter();
    let weak = weak(ui);
    let col = if enabled { accent() } else { weak };
    let y_of = |g: f32| area.center().y - g / 12.0 * area.height() / 2.0;
    for (g, l) in [(12.0, "+12"), (6.0, "+6"), (0.0, "0 dB"), (-6.0, "−6"), (-12.0, "−12")] {
        let y = y_of(g);
        p.hline(area.x_range(), y, egui::Stroke::new(if g == 0.0 { 1.0 } else { 0.5 }, weak.gamma_multiply(if g == 0.0 { 0.5 } else { 0.25 })));
        p.text(egui::pos2(area.left() - 8.0, y), egui::Align2::RIGHT_CENTER, l, FontId::proportional(10.0), weak);
    }
    let step = area.width() / 10.0;
    let xs: Vec<f32> = (0..10).map(|i| area.left() + step * (i as f32 + 0.5)).collect();
    let mut pts = vec![];
    for i in 0..10 {
        let x = xs[i];
        let track = egui::Rect::from_center_size(egui::pos2(x, area.center().y), egui::vec2(step.min(40.0), area.height() + 12.0));
        let id = ui.scope_id().with(("eq", i));
        let resp = ui.interact(track, id, egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeVertical);
        if resp.double_clicked() { gains[i] = 0.0; changed = true }
        else if (resp.dragged() || resp.clicked()) && let Some(pos) = resp.interact_pointer_pos() {
            let g = ((area.center().y - pos.y) / (area.height() / 2.0) * 12.0).clamp(-12.0, 12.0);
            let g = (g * 2.0).round() / 2.0;
            if (g - gains[i]).abs() > 0.01 { gains[i] = g; changed = true }
        }
        let p = ui.painter();
        p.vline(x, area.y_range(), egui::Stroke::new(3.0, weak.gamma_multiply(0.18)));
        let y = y_of(gains[i]);
        let zero = y_of(0.0);
        p.line_segment([egui::pos2(x, zero), egui::pos2(x, y)], egui::Stroke::new(3.0, col.gamma_multiply(0.6)));
        pts.push(egui::pos2(x, y));
        p.text(egui::pos2(x, area.bottom() + 16.0), egui::Align2::CENTER_CENTER, LABELS[i], FontId::proportional(10.0), weak);
        if resp.hovered() || resp.dragged() { p.text(egui::pos2(x, y - 14.0), egui::Align2::CENTER_CENTER, format!("{:+.1}", gains[i]), FontId::proportional(10.0), ink(ui)); }
    }
    ui.painter().add(egui::Shape::line(pts.clone(), egui::Stroke::new(2.0, col)));
    for c in pts {
        ui.painter().circle_filled(c + egui::vec2(0.0, 0.8), 7.0, Color32::from_black_alpha(30));
        ui.painter().circle_filled(c, 6.5, Color32::WHITE);
        ui.painter().circle_stroke(c, 6.5, egui::Stroke::new(1.5, col));
    }
    changed
}

/// Donne au contrôle le nom du libellé de sa ligne de réglages.
pub fn named_by_row(ui: &Ui, r: &egui::Response) {
    if let Some(id) = ui.ctx().data(|d| d.get_temp::<egui::Id>(egui::Id::unique("libelle-ligne"))) { r.clone().labelled_by(id); }
}
