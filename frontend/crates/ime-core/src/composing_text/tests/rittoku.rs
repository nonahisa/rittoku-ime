// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// オリジナルIME：配るモデルで1字ずつ打つと、
/// 大文字の略語のあとのローマ字はかなに、読点は「、」になる
#[test]
fn typing_after_a_capital_acronym_goes_back_to_kana() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    for casing in [crate::mixed::Casing::default(), crate::mixed::Casing { punctuation: false, ..Default::default() }] {
        for before in ["", "これは", "今日は"] {
            for (typed, want) in [("IMEno", "IMEの"), ("IME,mada,", "IME、まだ、"), ("IMEwotsukau", "IMEをつかう")] {
                let mut c = ComposingText::new();
                c.set_mixed(Some(model.clone()), &crate::config::default_symbol_map(), casing);
                c.set_before(before);
                let mut seen = vec![];
                for ch in typed.chars() {
                    c.input_char(ch);
                    seen.push(c.preedit());
                }
                assert_eq!(c.preedit(), want, "{before:?} {typed} {seen:?}");
                assert_eq!(c.full_reading(), want, "{before:?} {typed}");
            }
        }
    }
}
