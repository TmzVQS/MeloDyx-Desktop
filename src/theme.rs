//! Apparence « façon Musique » : police du système (San Francisco sur Mac, Segoe UI sur Windows), couleurs claires
//! ou sombres selon le système, coins arrondis, interrupteurs et réglages groupés en cartes.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, RichText, Stroke, TextStyle, Theme, Ui};
use std::sync::Arc;

pub const ACCENT: Color32 = Color32::from_rgb(250, 45, 72);

/// Graisse (polices variables) : 400 normal, 590 semi-gras, 700 gras.
pub fn w(t: impl Into<String>, weight: f32) -> RichText { RichText::new(t).variation(*b"wght", weight) }
pub fn semibold(t: impl Into<String>) -> RichText { w(t, 590.0).strong() }
pub fn title(t: impl Into<String>) -> RichText { w(t, 700.0).size(28.0).strong() }
pub fn section(t: impl Into<String>) -> RichText { w(t, 700.0).size(19.0).strong() }

fn system_font() -> Option<(Vec<u8>, u32)> {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/HelveticaNeue.ttc"]
    } else if cfg!(windows) {
        &["C:\\Windows\\Fonts\\SegUIVar.ttf", "C:\\Windows\\Fonts\\segoeui.ttf"]
    } else {
        &["/usr/share/fonts/truetype/inter/Inter-Variable.ttf", "/usr/share/fonts/opentype/inter/InterVariable.ttf",
          "/usr/share/fonts/cantarell/Cantarell-VF.otf", "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"]
    };
    candidates.iter().find_map(|p| std::fs::read(p).ok().map(|d| (d, 0)))
}

/// Polices de secours du système pour les écritures que la police principale n'a pas (chinois, japonais,
/// coréen, arabe, thaï…) : sans elles, ces titres s'affichaient en carrés vides. La première trouvée de chaque groupe.
fn fallback_fonts() -> Vec<(String, Vec<u8>)> {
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
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc", "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"],
          &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf"]]
    };
    groups.iter().enumerate().filter_map(|(i, g)| g.iter().find_map(|p| std::fs::read(p).ok()).map(|d| (format!("secours{i}"), d))).collect()
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some((data, index)) = system_font() {
        let mut fd = egui::FontData::from_owned(data);
        fd.index = index;
        fonts.font_data.insert("systeme".into(), Arc::new(fd));
        if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) { f.insert(0, "systeme".into()) }
    }
    for (name, data) in fallback_fonts() {
        fonts.font_data.insert(name.clone(), Arc::new(egui::FontData::from_owned(data)));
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
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.window_margin = egui::Margin::same(16);
        s.spacing.slider_rail_height = 4.0;
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        let v = &mut s.visuals;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.hyperlink_color = ACCENT;
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_shadow = egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(60) };
        v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(45) };
        v.collapsing_header_frame = false;
        for wv in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            wv.corner_radius = CornerRadius::same(6);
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
        v.window_fill = Color32::WHITE;
        v.window_stroke = Stroke::new(1.0, Color32::from_black_alpha(25));
        v.faint_bg_color = Color32::from_rgb(247, 247, 249);
        v.extreme_bg_color = Color32::from_rgb(238, 238, 241);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(229, 229, 233));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(60, 60, 67));
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(232, 232, 237);
        v.widgets.inactive.bg_fill = Color32::from_rgb(222, 222, 228);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(222, 222, 228);
        v.widgets.hovered.bg_fill = Color32::from_rgb(210, 210, 217);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(208, 208, 215);
        v.widgets.active.bg_fill = Color32::from_rgb(200, 200, 208);
        v.widgets.active.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(222, 222, 228);
        v.widgets.open.fg_stroke = Stroke::new(1.0, ink);
    });
    ctx.style_mut_of(Theme::Dark, |s| {
        let v = &mut s.visuals;
        let ink = Color32::from_rgb(245, 245, 247);
        v.panel_fill = Color32::from_rgb(30, 30, 32);
        v.window_fill = Color32::from_rgb(40, 40, 43);
        v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
        v.faint_bg_color = Color32::from_rgb(36, 36, 38);
        v.extreme_bg_color = Color32::from_rgb(48, 48, 51);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(56, 56, 59));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(200, 200, 205));
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(58, 58, 61);
        v.widgets.inactive.bg_fill = Color32::from_rgb(70, 70, 74);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(70, 70, 74);
        v.widgets.hovered.bg_fill = Color32::from_rgb(82, 82, 86);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(86, 86, 90);
        v.widgets.active.bg_fill = Color32::from_rgb(96, 96, 100);
        v.widgets.active.fg_stroke = Stroke::new(1.0, ink);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(70, 70, 74);
        v.widgets.open.fg_stroke = Stroke::new(1.0, ink);
    });
}

/// Fond de la barre latérale (gris très clair, ou gris foncé en mode sombre).
pub fn sidebar_fill(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(38, 38, 41) } else { Color32::from_rgb(243, 243, 246) }
}
/// Fond d'une carte de réglages.
pub fn card_fill(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(44, 44, 47) } else { Color32::from_rgb(247, 247, 249) }
}
pub fn hairline(ui: &Ui) -> Stroke { ui.visuals().widgets.noninteractive.bg_stroke }

/// Entrée de la barre latérale : icône rouge, texte, sélection en pastille arrondie.
pub fn sidebar_item(ui: &mut Ui, icon: &str, label: &str, badge: Option<String>, selected: bool) -> egui::Response {
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    let p = ui.painter();
    let dark = ui.visuals().dark_mode;
    if selected {
        p.rect_filled(rect, 6, if dark { Color32::from_white_alpha(28) } else { Color32::from_black_alpha(22) });
    } else if resp.hovered() {
        p.rect_filled(rect, 6, if dark { Color32::from_white_alpha(12) } else { Color32::from_black_alpha(9) });
    }
    let text = ui.visuals().strong_text_color();
    if !icon.is_empty() {
        p.text(egui::pos2(rect.left() + 18.0, rect.center().y), egui::Align2::CENTER_CENTER, icon, FontId::proportional(14.0), ACCENT);
    }
    let x = if icon.is_empty() { rect.left() + 10.0 } else { rect.left() + 34.0 };
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), text);
    let max = rect.right() - x - if badge.is_some() { 30.0 } else { 6.0 };
    let clip = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + max, rect.bottom()));
    p.with_clip_rect(clip).galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, text);
    if let Some(b) = badge {
        p.text(egui::pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, b, FontId::proportional(11.0), ui.visuals().weak_text_color());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Titre de rubrique de la barre latérale (« Bibliothèque »…).
pub fn sidebar_header(ui: &mut Ui, t: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| { ui.add_space(10.0); ui.label(w(t, 600.0).size(11.0).color(ui.visuals().weak_text_color())); });
    ui.add_space(2.0);
}

/// Interrupteur façon macOS.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let size = egui::vec2(32.0, 19.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let off = if ui.visuals().dark_mode { Color32::from_rgb(72, 72, 76) } else { Color32::from_rgb(214, 214, 220) };
    let bg = lerp_color(off, ACCENT, t);
    let r = rect.height() / 2.0;
    ui.painter().rect_filled(rect, r, bg);
    let cx = egui::lerp((rect.left() + r)..=(rect.right() - r), t);
    ui.painter().circle(egui::pos2(cx, rect.center().y), r - 2.0, Color32::WHITE, Stroke::new(0.5, Color32::from_black_alpha(30)));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Groupe de réglages : titre au-dessus, carte arrondie, lignes séparées par un filet.
pub struct Group<'a> { ui: &'a mut Ui, first: bool }

pub fn group(ui: &mut Ui, heading: &str, add: impl FnOnce(&mut Group)) {
    if !heading.is_empty() {
        ui.add_space(14.0);
        ui.label(w(heading, 600.0).size(13.0).strong());
        ui.add_space(4.0);
    }
    let fill = card_fill(ui);
    let stroke = hairline(ui);
    egui::Frame::new().fill(fill).stroke(stroke).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width().min(720.0));
        let mut g = Group { ui, first: true };
        add(&mut g);
    });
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
            ui.set_min_height(if help.is_empty() { 36.0 } else { 46.0 });
            ui.vertical(|ui| {
                ui.add_space(if help.is_empty() { 0.0 } else { 6.0 });
                ui.label(RichText::new(label).strong());
                if !help.is_empty() { ui.label(RichText::new(help).size(11.0).weak()); }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { out = Some(control(ui)); });
        });
        out.unwrap()
    }
    /// Ligne avec interrupteur.
    pub fn toggle(&mut self, label: &str, help: &str, on: &mut bool) -> bool {
        self.row(label, help, |ui| toggle(ui, on).changed())
    }
    /// Contenu libre sur toute la largeur.
    pub fn full(&mut self, add: impl FnOnce(&mut Ui)) {
        self.sep();
        self.ui.add_space(8.0);
        add(self.ui);
        self.ui.add_space(8.0);
    }
}

/// Bouton principal (rouge, texte blanc).
pub fn primary(ui: &mut Ui, label: impl Into<String>) -> egui::Response {
    ui.add(egui::Button::new(semibold(label).color(Color32::WHITE)).fill(ACCENT).corner_radius(7).min_size(egui::vec2(0.0, 28.0)))
}
/// Bouton secondaire (gris, texte rouge comme dans Musique).
pub fn secondary(ui: &mut Ui, label: impl Into<String>) -> egui::Response {
    ui.add(egui::Button::new(semibold(label).color(ACCENT)).corner_radius(7).min_size(egui::vec2(0.0, 28.0)))
}
/// Bouton icône sans fond (barre de lecture).
pub fn icon_button(ui: &mut Ui, icon: &str, size: f32, color: Color32) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(icon).size(size).color(color)).frame(false).min_size(egui::vec2(size + 12.0, size + 10.0)))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
