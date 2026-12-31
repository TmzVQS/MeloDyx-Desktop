//! Page « En lecture » : grande pochette, titre et commandes à gauche ; à suivre, paroles ou titres similaires à droite.

use super::*;

/// « 3:07 », « 1:02:45 ».
fn clock(t: f64) -> String {
    let t = t.max(0.0) as i64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

impl App {
    /// Ouvre la page, ou revient d'où l'on vient.
    pub(super) fn toggle_now(&mut self) {
        if self.page != Page::NowPlaying { if self.player.current().is_some() { self.go(Page::NowPlaying) } return }
        self.page = self.history.pop().unwrap_or(Page::Home);
    }

    /// Fond : la couleur de la pochette, qui s'efface vers le bas.
    pub(super) fn now_background(&mut self, ui: &mut Ui, rect: egui::Rect) {
        let base = ui.visuals().panel_fill;
        // La couleur change en douceur d'un morceau à l'autre
        let target = self.now_color.unwrap_or(base);
        let ctx = ui.ctx().clone();
        let mix = |k: &str, v: u8| ctx.animate_value_with_time(egui::Id::unique("fond-lecture").with(k), v as f32, 0.4) as u8;
        let c = Color32::from_rgb(mix("r", target.r()), mix("v", target.g()), mix("b", target.b()));
        let top = theme::lerp_color(base, c, if ui.visuals().dark_mode { 0.42 } else { 0.30 });
        let mut m = egui::Mesh::default();
        for (p, col) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), base), (rect.left_bottom(), base)] { m.colored_vertex(p, col) }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(m));
    }

    pub(super) fn page_now(&mut self, ui: &mut Ui) {
        let Some(cur) = self.player.current().cloned() else {
            theme::empty_state(ui, ic::MUSIC_NOTES, "Rien en lecture", "Lance un morceau : il s'affiche ici en grand.");
            return;
        };
        let full = ui.available_rect_before_wrap();
        // Fenêtre étroite : la moitié droite disparaît plutôt que d'écraser les commandes
        let right_w = if full.width() >= 600.0 { (full.width() * 0.44).clamp(270.0, 480.0) } else { 0.0 };
        let left = egui::Rect::from_min_max(full.min + egui::vec2(26.0, 0.0), egui::pos2(full.right() - right_w - 26.0, full.bottom() - 18.0));
        self.now_controls(ui, left, &cur);
        if right_w <= 0.0 { return }
        let right = egui::Rect::from_min_max(egui::pos2(full.right() - right_w, full.top()), egui::pos2(full.right() - 18.0, full.bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(right).id_salt("lecture-droite"), |ui| {
            ui.set_clip_rect(right.intersect(ui.clip_rect()));
            theme::segmented(ui, &mut self.now_tab, &["À suivre", "Paroles", "Similaires"]);
            ui.add_space(12.0);
            match self.now_tab { 0 => self.queue_panel(ui, false), 1 => self.lyrics_panel(ui), _ => self.related_panel(ui, &cur.song) }
        });
    }

    fn now_controls(&mut self, ui: &mut Ui, area: egui::Rect, cur: &crate::player::QueueItem) {
        const CONTROLS: f32 = 196.0;
        let side = area.width().min(area.height() - CONTROLS).clamp(120.0, 560.0);
        let w = side.max(area.width().min(340.0));
        let top = area.top() + ((area.height() - side - CONTROLS) / 2.0).max(0.0);
        let x = area.center().x;
        let art = egui::Rect::from_min_size(egui::pos2(x - side / 2.0, top), egui::vec2(side, side));
        theme::shadow(ui, art.shrink(4.0), 12.0);
        // La couleur reste celle d'avant le temps que la nouvelle pochette arrive
        if let Some(c) = self.cover_at(ui, art, &cur.song, 12.0) { self.now_color = Some(c) }

        let (ink, weak) = (theme::ink(ui), theme::weak(ui));
        let local = self.core.lib.lock().unwrap().display_of(&cur.song.id);
        let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(cur.song.title.clone());
        let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(cur.song.artist.clone());
        let album = local.as_ref().map(|t| t.album.clone()).filter(|a| !a.is_empty()).unwrap_or(cur.song.album.clone());
        let row = |y: f32, h: f32| egui::Rect::from_min_size(egui::pos2(x - w / 2.0, art.bottom() + y), egui::vec2(w, h));

        // Titre, artiste (cliquable), favori et menu
        let head = row(16.0, 46.0);
        let text_r = head.right() - 72.0;
        theme::paint_text(ui, egui::Rect::from_min_max(head.min, egui::pos2(text_r, head.top() + 24.0)), theme::w(&title, 700.0).size(19.0), ink);
        let sub = egui::Rect::from_min_max(egui::pos2(head.left(), head.top() + 25.0), egui::pos2(text_r, head.bottom()));
        if let Some(e) = &self.player.error { theme::paint_text(ui, sub, RichText::new(e).size(13.5), ui.visuals().warn_fg_color) }
        else if self.player.loading { theme::paint_text(ui, sub, RichText::new("Chargement…").size(13.5), weak) }
        else {
            // Cliquable sur le texte seulement, pas sur le vide à sa droite
            let line = if album.is_empty() { artist.clone() } else { format!("{artist} — {album}") };
            let tw = ui.painter().layout_no_wrap(line.clone(), egui::FontId::proportional(14.0), ink).size().x.min(sub.width());
            let r = ui.interact(egui::Rect::from_min_size(sub.min, egui::vec2(tw, sub.height())), egui::Id::unique("lecture-artiste"), egui::Sense::click());
            theme::paint_text(ui, sub, RichText::new(line).size(14.0), if r.hovered() { ink } else { weak });
            if theme::named(r, "Voir l'artiste").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                let id = if cur.song.artist_id.is_empty() { local.as_ref().map(|t| t.artist_id.clone()).unwrap_or_default() } else { cur.song.artist_id.clone() };
                if !id.is_empty() { self.go(Page::Artist(id)) } else if local.is_some() { self.go(Page::LocalArtist(main_artist(&artist))) }
            }
        }
        let fav = self.core.lib.lock().unwrap().is_favorite(&cur.song.id);
        self.at(ui, egui::Rect::from_min_max(egui::pos2(text_r, head.top()), head.max), true, |app, ui| {
            app.more_button(ui, &Some(cur.clone()), ink);
            let heart = if fav { theme::filled(ic::HEART, 18.0) } else { RichText::new(ic::HEART) };
            if theme::named(theme::icon_button_rt(ui, heart, 18.0, if fav { accent() } else { ink }), if fav { "Retirer des favoris" } else { "Ajouter aux favoris" }).clicked() {
                app.core.lib.lock().unwrap().toggle_favorite(&cur.song);
            }
        });

        // Progression et temps
        let bar = row(76.0, 5.0);
        let (pos, dur) = (self.player.position(), self.player.duration.max(1.0));
        let r = ui.interact(bar.expand2(egui::vec2(0.0, 8.0)), egui::Id::unique("lecture-progression"), egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::slider(true, pos, "Progression"));
        let at = r.interact_pointer_pos().map(|p| ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
        let shown = if r.dragged() { at.unwrap_or(0.0) } else { (pos / dur).clamp(0.0, 1.0) as f32 };
        let hot = r.hovered() || r.dragged();
        ui.painter().rect_filled(bar, 2.5, ink.gamma_multiply(0.18));
        let done = egui::Rect::from_min_max(bar.min, egui::pos2(bar.left() + bar.width() * shown, bar.bottom()));
        ui.painter().rect_filled(done, 2.5, if hot { accent() } else { ink.gamma_multiply(0.75) });
        if hot { ui.painter().circle_filled(egui::pos2(done.right(), bar.center().y), 7.0, ink); }
        let (t, font) = (shown as f64 * dur, egui::FontId::proportional(11.5));
        ui.painter().text(bar.left_bottom() + egui::vec2(0.0, 7.0), egui::Align2::LEFT_TOP, clock(t), font.clone(), weak);
        ui.painter().text(bar.right_bottom() + egui::vec2(0.0, 7.0), egui::Align2::RIGHT_TOP, format!("-{}", clock(dur - t)), font, weak);
        if (r.drag_stopped() || r.clicked()) && let Some(f) = at { self.player.seek(f as f64 * dur) }
        r.on_hover_cursor(egui::CursorIcon::PointingHand);

        // Commandes : largeur connue d'avance pour être vraiment centrées
        let on = |b: bool| if b { accent() } else { weak };
        let sizes = [17.0f32, 25.0, 34.0, 25.0, 17.0];
        let gap = 12.0;
        let total: f32 = sizes.iter().map(|s| s + 14.0).sum::<f32>() + gap * 4.0;
        let line = row(100.0, 50.0);
        self.at(ui, egui::Rect::from_center_size(line.center(), egui::vec2(total, 50.0)), false, |app, ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if theme::named(theme::icon_button(ui, ic::SHUFFLE, sizes[0], on(app.player.shuffle)), "Aléatoire  (S)").clicked() { app.player.toggle_shuffle() }
            if theme::named(theme::icon_button_rt(ui, theme::filled(ic::REWIND, sizes[1]), sizes[1], ink), "Précédent  (⌘←)").clicked() { app.previous() }
            let play = if app.player.loading { ic::SPINNER_GAP } else if app.player.playing { ic::PAUSE } else { ic::PLAY };
            if theme::named(theme::icon_button_rt(ui, theme::filled(play, sizes[2]), sizes[2], ink), "Lecture / pause  (espace)").clicked() { app.toggle_play() }
            if theme::named(theme::icon_button_rt(ui, theme::filled(ic::FAST_FORWARD, sizes[3]), sizes[3], ink), "Suivant  (⌘→)").clicked() { app.next() }
            let rep = if app.player.repeat == Repeat::One { ic::REPEAT_ONCE } else { ic::REPEAT };
            if theme::named(theme::icon_button(ui, rep, sizes[4], on(app.player.repeat != Repeat::Off)), "Répéter  (R)").clicked() { app.cycle_repeat() }
        });

        // Volume et sortie audio
        let vw = w.min(300.0);
        self.at(ui, egui::Rect::from_center_size(row(154.0, 34.0).center(), egui::vec2(vw, 34.0)), false, |app, ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mi = if app.player.muted || app.player.volume <= 0.0 { ic::SPEAKER_SIMPLE_X } else { ic::SPEAKER_SIMPLE_LOW };
            if theme::named(theme::icon_button(ui, mi, 15.0, weak), "Couper / rétablir le son  (M)").clicked() { app.toggle_mute() }
            let mut v = if app.player.muted { 0.0 } else { app.player.volume };
            if theme::thin_slider_wheel(ui, &mut v, vw - 72.0).changed() { app.set_volume(v) }
            app.output_button(ui, weak);
        });
    }

    /// Commandes posées dans `rect`, de gauche à droite (ou de droite à gauche).
    fn at(&mut self, ui: &mut Ui, rect: egui::Rect, rtl: bool, add: impl FnOnce(&mut App, &mut Ui)) {
        let l = if rtl { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(l).id_salt((rect.min.x as i32, rect.min.y as i32)));
        add(self, &mut c);
    }

    /// Titres dans le même esprit (la radio de YouTube Music) : un clic lance la liste à partir de ce titre.
    fn related_panel(&mut self, ui: &mut Ui, song: &Song) {
        let Some(id) = song.youtube_id().map(String::from) else {
            theme::empty_state(ui, ic::RADIO, "Pas de titres similaires", "Ce fichier n'est pas relié à YouTube Music.");
            return;
        };
        let key = format!("radio:{id}");
        let vid = id.clone();
        match self.fetch_page(&key, move || Ok(OnlinePage { songs: youtube::next(Some(&vid), None)?.0, ..Default::default() })) {
            None => { ui.add_space(30.0); ui.vertical_centered(|ui| ui.spinner()); }
            Some(Err(e)) => {
                theme::empty_state(ui, ic::CLOUD_SLASH, "Titres similaires indisponibles", &e);
                ui.vertical_centered(|ui| if theme::secondary(ui, ic::ARROWS_CLOCKWISE, "Réessayer").clicked() {
                    self.cache.lock().unwrap().pages.remove(&key);
                    self.loading.remove(&key);
                });
            }
            Some(Ok(p)) => {
                let list: Vec<Song> = p.songs.iter().filter(|s| s.id != id).cloned().collect();
                if list.is_empty() { theme::empty_state(ui, ic::RADIO, "Pas de titres similaires", "YouTube Music n'en propose pas pour ce titre."); return }
                egui::ScrollArea::vertical().id_salt("similaires").auto_shrink([false; 2]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, s) in list.iter().enumerate() { self.song_row(ui, s, &list, i, None) }
                    ui.add_space(20.0);
                });
            }
        }
    }
}
