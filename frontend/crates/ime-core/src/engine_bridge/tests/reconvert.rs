// rittoku: 再変換の試し（engine_bridge/reconvert.rs）
use super::*;
use crate::engine_bridge::reconvert::marks_of;

fn word(surface: &str, reading: Option<&str>) -> crate::engine_client::Word {
    crate::engine_client::Word {
        surface: surface.into(),
        reading: reading.map(Into::into),
        ..Default::default()
    }
}

/// 傘 を かさ で確定したブリッジ
fn bridge_after_kasa() -> (EngineBridge, MockClient) {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasa");
    mock.set_result("かさ", &["傘", "笠"]);
    bridge.apply_async_result();
    bridge.handle_space();
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["傘"]);
    (bridge, mock)
}

#[test]
fn the_reading_comes_from_a_commit_then_the_analyzer_then_the_text() {
    let (mut bridge, mock) = bridge_after_kasa();
    assert_eq!(
        bridge.reconversion_reading("傘"),
        ("かさ".to_string(), ReadingFrom::Commit)
    );
    mock.state.analyses.borrow_mut().insert(
        "雨傘を".into(),
        vec![word("雨傘", Some("あまがさ")), word("を", Some("を"))],
    );
    assert_eq!(
        bridge.reconversion_reading("雨傘を"),
        ("あまがさを".to_string(), ReadingFrom::Analyzer)
    );
    // 読みの無い語は字のまま（かな・英字はそのまま読める）
    mock.state.analyses.borrow_mut().insert(
        "Rittokuで".into(),
        vec![word("Rittoku", None), word("で", Some("で"))],
    );
    assert_eq!(
        bridge.reconversion_reading("Rittokuで"),
        ("Rittokuで".to_string(), ReadingFrom::Analyzer)
    );
    // 漢字に読みが付かなければ字のまま
    mock.state
        .analyses
        .borrow_mut()
        .insert("鬱金".into(), vec![word("鬱金", None)]);
    assert_eq!(
        bridge.reconversion_reading("鬱金"),
        ("鬱金".to_string(), ReadingFrom::AsIs)
    );
    // 解析器が無い（答えない）
    assert_eq!(
        bridge.reconversion_reading("雨"),
        ("雨".to_string(), ReadingFrom::AsIs)
    );
    // 確定した組がいちばん先
    mock.state
        .analyses
        .borrow_mut()
        .insert("傘".into(), vec![word("傘", Some("からかさ"))]);
    assert_eq!(bridge.reconversion_reading("傘").1, ReadingFrom::Commit);
    // 選んで変換すると、その読みで変換する
    let out = bridge.start_reconversion("傘", None).unwrap();
    assert!(out.consumed);
    assert_eq!(mock.dispatched_readings().last().unwrap(), "かさ");
    assert!(bridge.is_reconverting());
}

/// 確定した組に無い字は、再変換の印を付けてエンジンに頼む（作品辞書の名前などを丸ごと1語で返してくる）
#[test]
fn the_engine_is_asked_for_a_reading_of_a_name_it_knows() {
    let (mut bridge, mock) = bridge_after_kasa();
    mock.state
        .analyses
        .borrow_mut()
        .insert("月影丸が来た".into(), vec![word("月影丸が来た", Some("つきかげまるがきた"))]);
    assert_eq!(
        bridge.reconversion_reading("月影丸が来た"),
        ("つきかげまるがきた".to_string(), ReadingFrom::Analyzer)
    );
    let last = mock.state.asked.borrow().last().cloned().unwrap();
    assert!(last.reconvert && last.context.is_empty() && last.reading.is_none(), "{last:?}");
    // 確定した組にある字は頼まない
    let n = mock.state.asked.borrow().len();
    assert_eq!(bridge.reconversion_reading("傘").1, ReadingFrom::Commit);
    assert_eq!(mock.state.asked.borrow().len(), n);
    let out = bridge.start_reconversion("月影丸が来た", None).unwrap();
    assert!(out.consumed);
    assert_eq!(mock.dispatched_readings().last().unwrap(), "つきかげまるがきた");
}

#[test]
fn the_reading_given_reaches_the_engine_as_it_is() {
    for reading in ["かづの", "かずの", "おk", "123", "カタカナ", "「あ」", "きづ"] {
        let (mut bridge, mock) = voicing_bridge_for_reconvert();
        bridge.start_reconversion("元", Some(reading)).unwrap();
        assert_eq!(
            mock.dispatched_readings().last().unwrap(),
            reading,
            "{reading}"
        );
    }
}

/// 英字の読み（英日混在）でも変換に入り、Space の「空白を打つ」道に入らない
#[test]
fn an_english_reading_is_converted_not_spaced() {
    for reading in ["OK", "test", "Rittoku", "IMEの", "AIで書く"] {
        let (mut bridge, mock) = voicing_bridge_for_reconvert();
        let out = bridge.start_reconversion("元", Some(reading)).unwrap();
        let out = bridge.guard_reconversion(out.actions);
        assert!(commits(&out).is_empty(), "{reading}: {out:?}");
        assert!(bridge.is_converting(), "{reading}: {out:?}");
        let last = mock.dispatched_readings().last().cloned().unwrap_or_default();
        assert!(!last.ends_with(' '), "{reading}: {last:?}");
        assert_eq!(last.trim_end(), reading, "{reading}");
    }
}

#[test]
fn a_reading_as_is_is_not_learned_or_told() {
    let dir = std::env::temp_dir().join(format!("rittoku-reconvert-learn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut bridge, mock) = bridge_with_mock();
    let cfg = crate::config::LearningCfg::at_once();
    bridge.set_learning(Some(Learning::at(dir.join("learning.jsonl"), &cfg)));
    // 読みが推せない字（解析器なし）：字のまま
    bridge.start_reconversion("鬱金", None).unwrap();
    mock.set_result("鬱金", &["鬱金", "欝金"]);
    let shown_now = bridge.apply_async_result();
    assert!(
        shown(&shown_now).is_some_and(|(l, _)| l.len() >= 2),
        "{shown_now:?}"
    );
    bridge.handle_down();
    let out = bridge.handle_enter();
    let out = bridge.guard_reconversion(out.actions);
    assert_eq!(commits(&out), vec!["欝金"]);
    assert!(mock.state.commits.borrow().is_empty(), "確定の知らせ");
    assert_eq!(bridge.reconversion_reading("欝金").1, ReadingFrom::AsIs, "組");
    let learned = std::fs::read_to_string(dir.join("learning.jsonl")).unwrap_or_default();
    assert!(learned.is_empty(), "{learned}");
    let _ = std::fs::remove_dir_all(&dir);
    // 確定した組の読みなら、今までどおり記録する
    let (mut bridge, mock) = reconverting();
    let before = mock.state.commits.borrow().len();
    bridge.handle_down();
    bridge.handle_enter();
    assert_eq!(mock.state.commits.borrow().len(), before + 1);
}

fn voicing_bridge_for_reconvert() -> (EngineBridge, MockClient) {
    let (mut bridge, mock) = bridge_with_mock();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    bridge.set_mixed(
        Some(std::sync::Arc::new(
            crate::mixed::MixedModel::load(&dir).unwrap(),
        )),
        &crate::config::default_symbol_map(),
        crate::mixed::Casing::default(),
    );
    (bridge, mock)
}

/// 再変換を始めて候補を出したブリッジ（元の字 傘、読み かさ）
fn reconverting() -> (EngineBridge, MockClient) {
    let (mut bridge, mock) = bridge_after_kasa();
    let before = mock.state.commits.borrow().len();
    let out = bridge.start_reconversion("傘", None).unwrap();
    let out = bridge.guard_reconversion(out.actions);
    assert!(commits(&out).is_empty(), "{out:?}");
    mock.set_result("かさ", &["傘", "笠", "かさ"]);
    let shown_list = bridge.apply_async_result();
    let _ = bridge.guard_reconversion(shown_list);
    assert!(bridge.is_converting());
    assert_eq!(mock.state.commits.borrow().len(), before);
    (bridge, mock)
}

/// 「え゛」を選んで変換すると、くっつく濁点の形も候補に出る（D0311）。元の形は1番目に残り、やめれば元のまま
#[test]
fn a_loose_dakuten_reconverts_to_the_joined_one() {
    for choose in [true, false] {
        let (mut bridge, mock) = bridge_after_kasa();
        let out = bridge.start_reconversion("え゛", None).unwrap();
        let _ = bridge.guard_reconversion(out.actions);
        mock.set_result("え゛", &["え゛", "エ゛"]);
        let shown = bridge.apply_async_result();
        let _ = bridge.guard_reconversion(shown);
        let out = if choose {
            bridge.handle_down();
            bridge.handle_enter().actions
        } else {
            bridge.cancel()
        };
        let out = bridge.guard_reconversion(out);
        assert_eq!(commits(&out), vec![if choose { "え\u{3099}" } else { "え゛" }]);
    }
}

/// 選んだあとで打ち足したら、元の字とその濁点の形は足さない（選ぶと、打ち足した字が消える）
#[test]
fn a_reconversion_typed_further_does_not_offer_the_old_text() {
    let (mut bridge, mock) = bridge_after_kasa();
    let out = bridge.start_reconversion("彼のエ゛", Some("かれのえ゛")).unwrap();
    let _ = bridge.guard_reconversion(out.actions);
    mock.set_result("かれのえ゛", &["枯れの絵"]);
    let list = |a: &[Action]| a.iter().find_map(|a| if let Action::ShowCandidates { list, .. } = a { Some(list.clone()) } else { None }).unwrap_or_default();
    assert_eq!(list(&bridge.apply_async_result())[1..3], ["彼のエ\u{3099}", "彼のエ゛"]);
    bridge.handle_backspace();
    bridge.handle_char('k');
    bridge.handle_char('a');
    let out = bridge.handle_space();
    let reading = bridge.composing.full_reading();
    assert_ne!(reading, "かれのえ゛");
    mock.set_result(&reading, &["枯れの絵か"]);
    let mut shown = list(&bridge.apply_async_result());
    if shown.is_empty() {
        shown = list(&out.actions);
    }
    assert!(!shown.is_empty() && !shown.iter().any(|c| c.contains("彼のエ")), "{shown:?}");
}

/// どの出口でも元の字が戻り、確定の知らせは増えない
#[test]
fn every_way_out_without_a_choice_puts_the_text_back() {
    let exits: Vec<(&str, fn(&mut EngineBridge) -> Vec<Action>)> = vec![
        ("Escape", |b| b.handle_escape().actions),
        ("cancel", |b| b.cancel()),
        ("flush_shown", |b| b.flush_shown().actions),
        ("Escape を2回", |b| {
            let mut a = b.handle_escape().actions;
            a.extend(b.handle_escape().actions);
            a
        }),
        ("Backspace で空", |b| {
            let mut all = Vec::new();
            for _ in 0..10 {
                let out = b.handle_backspace().actions;
                let done = out.iter().any(|a| {
                    matches!(a, Action::EndComposition)
                        || matches!(a, Action::UpdatePreedit { text } if text.is_empty())
                });
                all.extend(out);
                if done {
                    break;
                }
            }
            all
        }),
    ];
    for (name, exit) in exits {
        let (mut bridge, mock) = reconverting();
        let before = mock.state.commits.borrow().len();
        let actions = exit(&mut bridge);
        let actions = bridge.guard_reconversion(actions);
        assert_eq!(commits(&actions), vec!["傘"], "{name}: {actions:?}");
        assert!(!bridge.is_reconverting(), "{name}");
        assert!(!bridge.is_active(), "{name}");
        assert_eq!(mock.state.commits.borrow().len(), before, "{name}");
        // 終わったあとは、守りは何もしない
        let later = bridge.guard_reconversion(vec![Action::EndComposition]);
        assert_eq!(later, vec![Action::EndComposition], "{name}");
    }
}

#[test]
fn a_candidate_chosen_replaces_the_text() {
    let (mut bridge, mock) = reconverting();
    bridge.handle_down();
    let out = bridge.handle_enter();
    let out = bridge.guard_reconversion(out.actions);
    assert_eq!(commits(&out), vec!["笠"]);
    assert!(!bridge.is_reconverting());
    assert_eq!(mock.state.commits.borrow().last().unwrap().0, "笠");
    // 選び直した組を覚える
    assert_eq!(bridge.reconversion_reading("笠").0, "かさ");
}

/// ルビと傍点の印は、字だけを替えて残す。やめたら元のまま。学習と知らせには字だけ
#[test]
fn ruby_and_emphasis_marks_stay_when_the_word_is_changed() {
    for (original, want) in [("傘《かさ》", "笠《かさ》"), ("｜傘《かさ》", "｜笠《かさ》"), ("《《傘》》", "《《笠》》"), ("赤い傘《かさ》を", "笠")] {
        for escape in [false, true] {
            let (mut bridge, mock) = bridge_after_kasa();
            let out = bridge.start_reconversion(original, Some("かさ")).unwrap();
            assert!(commits(&bridge.guard_reconversion(out.actions)).is_empty());
            mock.set_result("かさ", &["傘", "笠", "かさ"]);
            let shown = bridge.apply_async_result();
            let _ = bridge.guard_reconversion(shown);
            let out = if escape {
                bridge.cancel()
            } else {
                bridge.handle_down();
                bridge.handle_enter().actions
            };
            let out = bridge.guard_reconversion(out);
            assert_eq!(commits(&out), vec![if escape { original } else { want }], "{original}");
            if !escape {
                assert_eq!(mock.state.commits.borrow().last().unwrap().0, "笠", "知らせは字だけ");
            }
            // 次の確定に、前の印が付かない
            type_str(&mut bridge, "kasa");
            mock.set_result("かさ", &["傘"]);
            bridge.apply_async_result();
            let out = bridge.handle_enter().actions;
            assert!(commits(&bridge.guard_reconversion(out)).iter().all(|c| !c.contains(['《', '｜'])), "{original}");
        }
    }
    assert_eq!(marks_of("漢字《かんじ》"), Some(("", "漢字", "《かんじ》")));
    for no in ["漢字", "《かんじ》", "漢字《》", "漢字《かんじ》の", "山《やま》川《かわ》", "《《》》", "｜《かんじ》", "漢《か》ん《じ》"] {
        assert_eq!(marks_of(no), None, "{no}");
    }
}

/// 候補を選んだまま次の字を打つ（Enter を押さない）と、印はその確定で前後とも付き、次の言葉にはずれない（レビュー）
#[test]
fn the_marks_do_not_move_to_the_next_word() {
    for (original, want) in [("傘《かさ》", "笠《かさ》"), ("｜傘《かさ》", "｜笠《かさ》"), ("《《傘》》", "《《笠》》")] {
        let next: [(&str, fn(&mut EngineBridge) -> Vec<Action>); 3] = [
            ("かな", |b| b.handle_char('k').actions),
            ("句点", |b| b.handle_punctuation("。").actions),
            ("大文字", |b| b.handle_shifted_alpha('K').actions),
        ];
        for (name, key) in next {
            for escape in [false, true] {
                let (mut bridge, mock) = bridge_after_kasa();
                let out = bridge.start_reconversion(original, Some("かさ")).unwrap();
                let _ = bridge.guard_reconversion(out.actions);
                mock.set_result("かさ", &["傘", "笠", "かさ"]);
                let shown = bridge.apply_async_result();
                let _ = bridge.guard_reconversion(shown);
                bridge.handle_down();
                let out = key(&mut bridge);
                assert_eq!(commits(&bridge.guard_reconversion(out)), vec![want], "{original} {name}");
                let out = if escape { bridge.cancel() } else { bridge.handle_enter().actions };
                let rest = commits(&bridge.guard_reconversion(out));
                assert!(rest.iter().all(|c| !c.contains(['《', '》', '｜'])), "{original} {name}: {rest:?}");
            }
        }
    }
}

/// 英数のモードのままでも、再変換は変換になる（空白を打たない）。前は `かさ 《かさ》` になった
#[test]
fn a_reconversion_in_an_alphanumeric_mode_converts() {
    for mode in [crate::engine_bridge::InputMode::HalfAlnum, crate::engine_bridge::InputMode::FullAlnum] {
        let (mut bridge, mock) = bridge_after_kasa();
        let _ = bridge.set_input_mode(mode);
        let out = bridge.start_reconversion("傘《かさ》", Some("かさ")).unwrap();
        let _ = bridge.guard_reconversion(out.actions);
        mock.set_result("かさ", &["傘", "笠"]);
        let shown = bridge.apply_async_result();
        let _ = bridge.guard_reconversion(shown);
        assert!(bridge.is_converting(), "{mode:?}");
        bridge.handle_down();
        let out = bridge.handle_enter().actions;
        assert_eq!(commits(&bridge.guard_reconversion(out)), vec!["笠《かさ》"], "{mode:?}");
    }
}

/// 読みを渡さない（ふだんの）再変換で、読みに印が残らない。エンジンが答えないときも、印は二重にならない
#[test]
fn the_reading_of_a_marked_word_has_no_marks() {
    for original in ["《《雨傘》》", "雨傘《あまがさ》", "｜雨傘《あまがさ》"] {
        for answers in [true, false] {
            let (mut bridge, mock) = bridge_with_mock();
            if answers {
                // 印つきのままだと、記号の間に読みが付いて返る形
                mock.state.analyses.borrow_mut().insert(
                    "《《雨傘》》".into(),
                    vec![word("《《", None), word("雨傘", Some("あまがさ")), word("》》", None)],
                );
                mock.state.analyses.borrow_mut().insert("雨傘".into(), vec![word("雨傘", Some("あまがさ"))]);
            }
            let out = bridge.start_reconversion(original, None).unwrap();
            let _ = bridge.guard_reconversion(out.actions);
            assert_eq!(bridge.composing.full_reading(), if answers { "あまがさ" } else { "雨傘" }, "{original}");
            let out = bridge.handle_enter().actions;
            let got = commits(&bridge.guard_reconversion(out)).concat();
            assert_eq!(got.matches('《').count(), original.matches('《').count(), "{original}: {got}");
        }
    }
}

#[test]
fn the_app_ending_the_composition_leaves_what_was_shown() {
    let (mut bridge, _mock) = reconverting();
    let _ = bridge.discard();
    assert!(!bridge.is_reconverting());
}

#[test]
fn what_is_not_reconverted() {
    let (mut bridge, _mock) = bridge_with_mock();
    assert!(bridge.start_reconversion("", None).is_none());
    assert!(bridge.start_reconversion("一行\n二行", None).is_none());
    assert!(bridge.start_reconversion("   ", None).is_none());
    let long: String = "あ".repeat(RECONVERT_MAX_CHARS + 1);
    assert!(bridge.start_reconversion(&long, None).is_none());
    assert!(bridge.can_reconvert(&"あ".repeat(RECONVERT_MAX_CHARS)));
    // 打っているあいだ
    type_str(&mut bridge, "ka");
    assert!(bridge.start_reconversion("傘", None).is_none());
    // パスワード欄
    let (mut bridge, _mock) = bridge_with_mock();
    bridge.set_private_field(true);
    assert!(bridge.start_reconversion("傘", None).is_none());
}

#[test]
fn a_secret_committed_is_not_kept_for_reconversion() {
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_private_field(true);
    type_str(&mut bridge, "kasa");
    mock.set_result("かさ", &["傘"]);
    bridge.apply_async_result();
    bridge.handle_space();
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["傘"]);
    bridge.set_private_field(false);
    assert_eq!(bridge.reconversion_reading("傘").1, ReadingFrom::AsIs);
}

/// 変換キーのメニュー（再変換・単語を登録・この文を学習）
fn menu_after_kasa() -> (EngineBridge, MockClient) {
    let (mut bridge, mock) = bridge_after_kasa();
    let out = bridge.start_reconversion_menu("傘").unwrap();
    assert!(out.consumed);
    assert_eq!(
        out.actions,
        vec![
            Action::UpdatePreedit { text: "傘".into() },
            Action::ShowCandidates {
                list: RECONVERT_MENU.iter().map(|s| s.to_string()).collect(),
                selected: 0
            },
        ]
    );
    assert!(bridge.is_reconversion_menu() && bridge.is_reconverting() && bridge.is_active());
    (bridge, mock)
}

fn menu_key(bridge: &mut EngineBridge, kind: KeyKind) -> Vec<Action> {
    let out = bridge.reconversion_menu_key(&kind).expect("メニューのキー");
    assert!(out.consumed, "{kind:?}");
    bridge.guard_reconversion_for_frontend(out.actions).0
}

#[test]
fn the_menu_moves_and_reconverts() {
    let (mut bridge, mock) = menu_after_kasa();
    let before = mock.dispatched_readings().len();
    let a = menu_key(&mut bridge, KeyKind::Down);
    assert!(matches!(&a[..], [Action::ShowCandidates { selected: 1, .. }]), "{a:?}");
    let a = menu_key(&mut bridge, KeyKind::Up);
    assert!(matches!(&a[..], [Action::ShowCandidates { selected: 0, .. }]), "{a:?}");
    let a = menu_key(&mut bridge, KeyKind::Up);
    assert!(matches!(&a[..], [Action::ShowCandidates { selected: 2, .. }]), "{a:?}");
    menu_key(&mut bridge, KeyKind::Tab);
    // メニューのあいだは、エンジンへ何も頼まない
    assert_eq!(mock.dispatched_readings().len(), before);
    let a = menu_key(&mut bridge, KeyKind::Enter);
    assert!(commits(&a).is_empty(), "{a:?}");
    assert!(!bridge.is_reconversion_menu());
    assert!(bridge.is_reconverting());
    assert_eq!(mock.dispatched_readings().last().unwrap(), "かさ");
    assert!(bridge.take_menu_request().is_none());
    // そのあとはふつうの再変換：Esc で元の字
    let out = bridge.handle_escape();
    let (a, restored) = bridge.guard_reconversion_for_frontend(out.actions);
    assert_eq!(commits(&a), vec!["傘"]);
    assert!(restored, "元の字を戻す確定の印");
}

#[test]
fn the_menu_asks_to_register_or_learn() {
    for (keys, want) in [
        (vec![KeyKind::Down, KeyKind::Enter], MenuRequest::Register { word: "傘".into(), reading: "かさ".into() }),
        (vec![KeyKind::Char('2')], MenuRequest::Register { word: "傘".into(), reading: "かさ".into() }),
        (vec![KeyKind::Char('3')], MenuRequest::Learn { text: "傘".into() }),
        (vec![KeyKind::Up, KeyKind::Space], MenuRequest::Learn { text: "傘".into() }),
    ] {
        let (mut bridge, mock) = menu_after_kasa();
        let before = mock.state.commits.borrow().len();
        let mut last = Vec::new();
        for k in keys.clone() {
            let out = bridge.reconversion_menu_key(&k).unwrap();
            last = out.actions;
        }
        let (a, restored) = bridge.guard_reconversion_for_frontend(last);
        assert_eq!(commits(&a), vec!["傘"], "{keys:?}");
        assert!(a.contains(&Action::HideCandidates), "{a:?}");
        assert!(restored, "{keys:?}");
        assert!(!bridge.is_active() && !bridge.is_reconverting());
        assert_eq!(bridge.take_menu_request(), Some(want), "{keys:?}");
        assert!(bridge.take_menu_request().is_none());
        // 元の字を戻すのは確定の知らせ・学習にならない
        assert_eq!(mock.state.commits.borrow().len(), before);
    }
}

#[test]
fn the_menu_registers_with_no_reading_when_none_is_guessed() {
    let (mut bridge, _mock) = bridge_with_mock();
    bridge.start_reconversion_menu("鬱金").unwrap();
    bridge.reconversion_menu_key(&KeyKind::Char('2')).unwrap();
    assert_eq!(
        bridge.take_menu_request(),
        Some(MenuRequest::Register { word: "鬱金".into(), reading: String::new() })
    );
}

#[test]
fn other_keys_close_the_menu_and_put_the_text_back() {
    for k in [KeyKind::Escape, KeyKind::Char('a'), KeyKind::Backspace, KeyKind::Left, KeyKind::Char('9')] {
        let (mut bridge, _mock) = menu_after_kasa();
        let a = menu_key(&mut bridge, k.clone());
        assert_eq!(commits(&a), vec!["傘"], "{k:?}");
        assert!(!bridge.is_active(), "{k:?}");
        assert!(bridge.take_menu_request().is_none(), "{k:?}");
        assert!(bridge.reconversion_menu_key(&KeyKind::Enter).is_none(), "閉じたあと");
    }
    // フォーカスの外れ・アプリが終わらせたとき
    let (mut bridge, _mock) = menu_after_kasa();
    let out = bridge.flush_shown();
    let (a, restored) = bridge.guard_reconversion_for_frontend(out.actions);
    assert_eq!(commits(&a), vec!["傘"]);
    assert!(restored);
    assert!(!bridge.is_reconversion_menu());
    let (mut bridge, _mock) = menu_after_kasa();
    let _ = bridge.discard();
    assert!(!bridge.is_reconversion_menu() && !bridge.is_reconverting());
    // メニューは打っている間・受けない字では出ない
    let (mut bridge, _mock) = bridge_with_mock();
    assert!(bridge.start_reconversion_menu("一行\n二行").is_none());
    type_str(&mut bridge, "ka");
    assert!(bridge.start_reconversion_menu("傘").is_none());
}

/// Esc で元の字を戻す確定にも、括弧の対を足さない印が付く（ブリッジの中で守りを通す道）
#[test]
fn escape_restoring_marks_the_commit_as_restored() {
    let (mut bridge, _mock) = reconverting();
    let out = bridge.handle_escape();
    let (a, restored) = bridge.guard_reconversion_for_frontend(out.actions);
    assert_eq!(commits(&a), vec!["傘"]);
    assert!(restored);
    // 次のふつうの確定には付かない
    let (_, restored) = bridge.guard_reconversion_for_frontend(vec![Action::Commit { text: "x".into() }]);
    assert!(!restored);
}

/// メニューを通らない道（IME のオフ・執筆の道具のキーの Enter、フォーカスの外れ、F6〜F10）でも、メニューを閉じて元の字を戻す。
/// 元の字を戻す確定の印も付く（行頭の「 を選んでいても 」 を足さない）
#[test]
fn ways_around_the_menu_put_the_text_back() {
    let exits: Vec<(&str, fn(&mut EngineBridge) -> Vec<Action>)> = vec![
        ("Enter（IME のオフ・執筆の道具のキー）", |b| b.handle_enter().actions),
        ("フォーカスの外れ", |b| b.flush_shown().actions),
        ("F6〜F10", |b| b.handle_convert_to(crate::char_forms::Form::Katakana).actions),
        ("取り消し", |b| b.cancel()),
    ];
    for (name, exit) in exits {
        let (mut bridge, mock) = menu_after_kasa();
        let before = mock.state.commits.borrow().len();
        let actions = exit(&mut bridge);
        let (a, restored) = bridge.guard_reconversion_for_frontend(actions);
        assert_eq!(commits(&a), vec!["傘"], "{name}: {a:?}");
        assert!(restored, "{name}");
        assert!(!bridge.is_reconversion_menu() && !bridge.is_active(), "{name}");
        assert!(bridge.take_menu_request().is_none(), "{name}");
        assert_eq!(mock.state.commits.borrow().len(), before, "{name}");
    }
}

/// 実装の残り 96：直前の確定は、何も打っていないときだけ選び直しに渡す。
/// 読みは確定した組から引く（傘 → かさ）
#[test]
fn the_last_commit_is_offered_for_reconversion_only_when_idle() {
    let (mut bridge, _mock) = bridge_after_kasa();
    assert_eq!(bridge.last_commit_for_reconversion(), Some("傘"));
    let out = bridge.start_reconversion("傘", None).expect("再変換に入る");
    assert!(out.consumed);
    assert!(bridge.is_converting());
    assert_eq!(bridge.last_commit_for_reconversion(), None, "打っている（変換中の）ときは渡さない");
    bridge.handle_escape();
    let (mut bridge, _mock) = bridge_after_kasa();
    type_str(&mut bridge, "a");
    assert_eq!(bridge.last_commit_for_reconversion(), None, "打っている字があれば渡さない");
    let (mut bridge, _mock) = bridge_after_kasa();
    bridge.set_private_field(true);
    assert_eq!(bridge.last_commit_for_reconversion(), None, "パスワード欄");
    let (bridge, _mock) = bridge_with_mock();
    assert_eq!(bridge.last_commit_for_reconversion(), None, "まだ確定していない");
}

/// 実装の残り 65：候補の窓を開いたまま、選んでいる候補と読みを単語の登録へ。
/// 変換は続けたまま。変換していないときは渡さない
#[test]
fn ctrl_r_registers_the_candidate_shown_and_keeps_converting() {
    let (mut bridge, mock) = bridge_with_mock();
    assert!(bridge.register_shown_candidate().is_none(), "変換していない");
    type_str(&mut bridge, "kasa");
    mock.set_result("かさ", &["傘", "笠"]);
    bridge.apply_async_result();
    assert!(bridge.register_shown_candidate().is_none(), "打っている途中（窓が無い）");
    bridge.handle_space();
    bridge.handle_down();
    let out = bridge.register_shown_candidate().expect("登録へ");
    assert!(out.consumed && out.actions.is_empty(), "窓も字も替えない：{:?}", out.actions);
    assert!(bridge.is_converting(), "変換は続けたまま");
    assert_eq!(
        bridge.take_menu_request(),
        Some(MenuRequest::Register { word: "笠".into(), reading: "かさ".into() })
    );
    bridge.set_private_field(true);
    assert!(bridge.register_shown_candidate().is_none(), "パスワード欄");
}