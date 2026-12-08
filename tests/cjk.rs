//! Rendu hors écran de textes chinois, japonais et coréens (cargo test --test cjk -- --ignored).
use egui_kittest::Harness;
#[test]
#[ignore]
fn ecritures() {
    let mut h = Harness::builder().with_size(egui::vec2(520.0, 140.0)).build_ui(|ui| {
        melodyx::theme::install(ui.ctx());
        ui.label("中文歌曲 周杰伦 — 晴天");
        ui.label("日本語 ゆよゆっぱ 吉田 沙織");
        ui.label("한국어 아이유 — 좋은 날");
        ui.label("Ελληνικά · Русский · العربية · ไทย");
    });
    h.run_steps(3);
    h.render().unwrap().save("/private/tmp/claude-501/s/010444537648/scratchpad/cjk.png").unwrap();
}
