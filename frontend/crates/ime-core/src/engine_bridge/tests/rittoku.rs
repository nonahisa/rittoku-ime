// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// 元は 55bea78 で full_width_space を消した（Space はいつもアプリへ、Shift+Space で全角）。
/// Rittoku では効かせ、既定は入
#[test]
fn full_width_space_still_makes_space_type_a_full_width_space() {
    assert!(crate::config::FrontendCfg::default().full_width_space, "既定は入");
    let cfg = crate::config::FrontendCfg::default();
    let mut bridge = EngineBridge::with_frontend(None, &cfg);
    assert!(bridge.would_consume(&KeyKind::Space));
    assert!(!bridge.would_consume(&KeyKind::ShiftSpace));
    assert_eq!(commits(&bridge.handle_space().actions), vec!["\u{3000}"]);
    assert!(!bridge.handle_shift_space().consumed);
    // composing: Shift+Space converts like Space
    type_str(&mut bridge, "ka");
    bridge.handle_shift_space();
    assert!(bridge.is_converting());
    // 切：元のまま（Space は半角でアプリへ、Shift+Space で全角）
    let cfg = crate::config::FrontendCfg {
        full_width_space: false,
        ..Default::default()
    };
    let bridge = EngineBridge::with_frontend(None, &cfg);
    assert!(!bridge.would_consume(&KeyKind::Space));
    assert!(bridge.would_consume(&KeyKind::ShiftSpace));
}

/// 日本語入力以外の時は半角：/コマンドの名前をアプリへ素通ししている間（passing）は、入でも Space を取らない
#[test]
fn space_stays_half_width_while_a_command_name_passes_through() {
    let cfg = crate::config::FrontendCfg {
        pass_through_commands: true,
        ..Default::default()
    };
    let mut bridge = EngineBridge::with_frontend(None, &cfg);
    bridge.ctx.passing = true;
    assert!(!bridge.would_consume(&KeyKind::Space), "素通しの間は半角でアプリへ");
    assert!(!bridge.handle_space().consumed);
    assert!(!bridge.ctx.passing, "Space でコマンドの名前は終わる");
    assert!(bridge.would_consume(&KeyKind::Space));
    assert_eq!(commits(&bridge.handle_space().actions), vec!["\u{3000}"]);
}

/// オリジナルIME：打っている途中に読み全体の候補をもう受けていても、スペースでは、核へ「もしかして」を確かめ直す
/// 頼み（recheck）を送る。答えの2番目のひらがなの直し（もちろん）が窓に出て、1番目は選んだまま
#[test]
fn space_rechecks_the_typo_fix_with_the_core() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "morochinn");
    mock.set_result("もろちん", &["もろちん", "諸ちん"]);
    bridge.apply_async_result();
    let before = mock.dispatched_readings().len();
    bridge.handle_space();
    let after = mock.dispatched_readings();
    assert_eq!(after.len(), before + 1, "スペースで確かめ直しの頼みを送る");
    assert_eq!(after.last().map(String::as_str), Some("もろちん"));
    let last_id = mock.state.dispatched.borrow().last().unwrap().0;
    assert_eq!(crate::child_daemon::recheck_req(), last_id, "確かめ直しの印");
    mock.set_result("もろちん", &["もろちん", "もちろん", "諸ちん"]);
    let actions = bridge.apply_async_result();
    let shown = actions.iter().find_map(|a| match a {
        Action::ShowCandidates { list, selected } => Some((list.clone(), *selected)),
        _ => None,
    });
    let (list, selected) = shown.expect("窓を出し直す");
    assert_eq!(list.get(1).map(String::as_str), Some("もちろん"), "並び：{list:?}");
    assert_eq!(selected, 0);
}

/// オリジナルIME：打っているあいだはエンジンが zenz なしで速く答え、手が 0.3秒ほど止まったら
/// 裏で zenz の並べ直しを頼む。読みが変わっていなければ、見える字と候補を入れ替える
#[test]
fn a_pause_reorders_the_conversion_with_zenz() {
    let (mut bridge, mock) = bridge_with_mock();
    // 下線の待ち（既定は入）は別の時を持つので、並べ直しの時だけを見るために切る
    bridge.cfg.mark_uncertain = false;
    type_str(&mut bridge, "kareha");
    mock.set_result("かれは", &["枯れは", "彼は"]);
    assert_eq!(preedit(&bridge.apply_async_result()).as_deref(), Some("枯れは"));
    let wait = bridge.deferred_for().expect("並べ直しの時を待つ");
    assert!(wait <= Duration::from_millis(REORDER_IDLE_MS) && wait >= Duration::from_millis(REORDER_IDLE_MS - 50), "{wait:?}");
    let before = mock.dispatched_readings().len();
    assert!(bridge.tick().is_empty());
    assert_eq!(mock.dispatched_readings().len(), before, "0.3秒たつ前は頼まない");
    bridge.reorder.as_mut().unwrap().until = Instant::now();
    assert!(bridge.tick().is_empty(), "頼むだけで、見える字はまだ変えない");
    let sent = mock.dispatched_readings();
    assert_eq!(sent.len(), before + 1);
    assert_eq!(sent.last().map(String::as_str), Some("かれは"));
    let id = mock.state.dispatched.borrow().last().unwrap().0;
    assert_eq!(bridge.reorder_sent, id, "並べ直しの印");
    assert!(bridge.deferred_for().is_none(), "1回だけ頼む");
    mock.set_result("かれは", &["彼は", "枯れは"]);
    assert_eq!(preedit(&bridge.apply_async_result()).as_deref(), Some("彼は"));
    assert!(bridge.deferred_for().is_none(), "並べ直しの答えのあとは、もう頼まない");
    // スペースで開く窓も、並べ直した順
    let shown = bridge.handle_space().actions.into_iter().find_map(|a| match a {
        Action::ShowCandidates { list, .. } => Some(list),
        _ => None,
    });
    assert_eq!(shown.and_then(|l| l.first().cloned()).as_deref(), Some("彼は"));
}

/// 並べ直しを頼んだあとも打ち続けていたら（読みが変わったら）、その答えは捨てる
#[test]
fn a_reorder_is_dropped_when_the_reading_moved_on() {
    let reordered = |id: u64| EngineResult {
        req_id: id,
        reading: "かれは".into(),
        candidates: vec!["彼は".into(), "枯れは".into()],
        ..Default::default()
    };
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kareha");
    mock.set_result("かれは", &["枯れは", "彼は"]);
    bridge.apply_async_result();
    bridge.reorder.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    let id = bridge.reorder_sent;
    type_str(&mut bridge, "no");
    *mock.state.next.borrow_mut() = Some(reordered(id));
    assert!(bridge.apply_async_result().is_empty(), "打ち続けた：捨てる");
    // 手が止まる前に打ち続けたら、頼まない
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kareha");
    mock.set_result("かれは", &["枯れは", "彼は"]);
    bridge.apply_async_result();
    type_str(&mut bridge, "no");
    bridge.reorder.as_mut().unwrap().until = Instant::now();
    let before = mock.dispatched_readings().len();
    bridge.tick();
    assert_eq!(mock.dispatched_readings().len(), before, "読みが変わった：頼まない");
}

/// 並べ直しの答えが、スペースで窓を開いたあとに着いたとき：読みは同じなので入れ替える（エンジンはこの並べ方を覚え、
/// あとの確かめ直しも同じ並べ方で答える）。選び直した候補は、字で選んだまま
#[test]
fn a_reorder_after_space_swaps_the_window_and_keeps_the_choice() {
    let reordered = |id: u64| EngineResult {
        req_id: id,
        reading: "かれは".into(),
        candidates: vec!["彼は".into(), "枯れは".into(), "離れは".into()],
        ..Default::default()
    };
    let window = |actions: &[Action]| {
        actions.iter().find_map(|a| match a {
            Action::ShowCandidates { list, selected } => Some((list.clone(), *selected)),
            _ => None,
        })
    };
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kareha");
    mock.set_result("かれは", &["枯れは", "離れは", "彼は"]);
    bridge.apply_async_result();
    bridge.reorder.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    let id = bridge.reorder_sent;
    bridge.handle_space();
    *mock.state.next.borrow_mut() = Some(reordered(id));
    let (list, selected) = window(&bridge.apply_async_result()).expect("窓を出し直す");
    assert_eq!((list[0].as_str(), selected), ("彼は", 0));
    // 選び直してから着いたら、選んだ字のまま
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kareha");
    mock.set_result("かれは", &["枯れは", "離れは", "彼は"]);
    bridge.apply_async_result();
    bridge.reorder.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    let id = bridge.reorder_sent;
    bridge.handle_space();
    bridge.handle_down();
    *mock.state.next.borrow_mut() = Some(reordered(id));
    let (list, selected) = window(&bridge.apply_async_result()).expect("窓を出し直す");
    assert_eq!(list[selected], "離れは", "{list:?}");
}

/// オリジナルIME：エンジンが位置を決めた候補（印。ノートPC用の版では上から2個）を戻すのは、作者が自分で決めたこと
/// （ユーザー辞書の語・表示しない候補）より前の段で。作者の登録した語を2個の後ろへ押し下げず、隠した候補を戻さない
#[test]
fn the_engines_pins_do_not_override_the_authors_own_words() {
    let dir = std::env::temp_dir().join(format!("setsuna-bridge-pins-own-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (mut bridge, mock) = bridge_with_mock();
    let (entries, _) = crate::user_dict::parse("かさ\t笠\t名詞\n");
    bridge.set_user_dict(Some(crate::user_dict::UserDict::new(&entries)));
    bridge.set_hidden(Some(crate::hidden::Hidden::at(dir.join("hidden.jsonl"))));
    let convert = |bridge: &mut EngineBridge| {
        type_str(bridge, "kasa");
        let req_id = mock.state.dispatched.borrow().iter().rev().find(|(_, _, r)| r == "かさ").map_or(1, |r| r.0);
        *mock.state.next.borrow_mut() = Some(EngineResult {
            req_id,
            reading: "かさ".to_string(),
            candidates: ["傘", "嵩", "暈"].iter().map(|s| s.to_string()).collect(),
            scores: vec![0.0; 3],
            pinned: vec![true, true, false],
            ..Default::default()
        });
        bridge.apply_async_result();
        bridge.handle_space()
    };
    let (list, _) = shown(&convert(&mut bridge).actions).unwrap();
    assert_eq!(list[0], "笠", "{list:?}");
    assert_eq!(&list[1..3], ["傘", "嵩"], "{list:?}");
    // 印の付いた 嵩 を隠す（Ctrl+Delete）と、次から出ない
    bridge.handle_down();
    bridge.handle_down();
    bridge.handle_forget_candidate();
    bridge.handle_escape();
    bridge.handle_escape();
    let (list, _) = shown(&convert(&mut bridge).actions).unwrap();
    assert!(!list.contains(&"嵩".to_string()), "{list:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// オリジナルIME：直前が英字でも、句読点は 、。 のまま
/// （英文の頭の大文字・i→I は今のまま。Shift で打った英字の続きは英字のまま）
#[test]
fn japanese_input_keeps_its_punctuation_after_english() {
    let (mut bridge, _mock) = bridge_with_mock();
    bridge.set_app_context(Some("This is a pen"));
    let out = bridge.handle_punctuation("。");
    assert_eq!(preedit(&out.actions).as_deref(), Some("。"));
    bridge.handle_escape();
    bridge.set_app_context(Some("OK"));
    let out = bridge.handle_punctuation("、");
    assert_eq!(preedit(&out.actions).as_deref(), Some("、"));
    bridge.handle_escape();
    // Shift で打った英字の続きは、今までどおり
    bridge.handle_shifted_alpha('T');
    type_str(&mut bridge, "his");
    let out = bridge.handle_punctuation("！");
    assert_eq!(preedit(&out.actions).as_deref(), Some("This!"));
}

#[test]
fn japanese_input_keeps_its_punctuation_after_mixed_english() {
    let (mut bridge, _mock) = mixed_bridge();
    type_str(&mut bridge, "hello");
    let out = bridge.handle_punctuation("、");
    assert_eq!(preedit(&out.actions).as_deref(), Some("hello、"));
}

/// 六徳 IME：鍵や URL・パスワードを告げる語のような字（privacy::is_sensitive）は、選んでも学習にも予測にも書かない
/// （学習は辞書チューニングの MCP で外の AI へ渡ることがある）
#[test]
fn a_sensitive_pick_is_neither_learned_nor_recorded() {
    let dir = std::env::temp_dir().join(format!("rittoku-bridge-sensitive-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_learning(Some(Learning::at(dir.join("learning.jsonl"), &crate::config::LearningCfg::at_once())));
    type_str(&mut bridge, "pasuwa-do");
    mock.set_result("ぱすわーど", &["ぱすわーど", "パスワード"]);
    bridge.apply_async_result();
    bridge.handle_space();
    bridge.handle_down();
    assert_eq!(bridge.handle_enter().actions[0], Action::Commit { text: "パスワード".into() });
    let written = std::fs::read_to_string(dir.join("learning.jsonl")).unwrap_or_default();
    assert!(!written.contains("パスワード"), "学習に書かない：{written}");
    // ふつうの語は今までどおり覚える（同じ学習のファイルで、新しい橋から）
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_learning(Some(Learning::at(dir.join("learning.jsonl"), &crate::config::LearningCfg::at_once())));
    type_str(&mut bridge, "kami");
    mock.set_result("かみ", &["神", "紙"]);
    bridge.apply_async_result();
    bridge.handle_space();
    bridge.handle_down();
    bridge.handle_enter();
    assert!(std::fs::read_to_string(dir.join("learning.jsonl")).unwrap_or_default().contains("紙"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 六徳 IME：アプリ連動の口の段2。確定のたびに、字と読みを
/// エンジンへ知らせる（エンジンが、作者の許した口のアプリへだけ渡す）。パスワード欄・学習しない欄と、
/// 鍵や URL のような字は、フロントエンドから出さない
#[test]
fn each_commit_is_told_to_the_engine_but_not_from_a_private_field() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の"]);
    bridge.apply_async_result();
    bridge.handle_enter();
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の", "笠の"]);
    bridge.apply_async_result();
    bridge.handle_space();
    bridge.handle_down();
    bridge.handle_enter();
    assert_eq!(
        *mock.state.commits.borrow(),
        vec![("傘の".to_string(), "かさの".to_string()), ("笠の".to_string(), "かさの".to_string())]
    );
    bridge.set_private_field(true);
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の"]);
    bridge.apply_async_result();
    bridge.handle_enter();
    bridge.set_private_field(false);
    assert_eq!(mock.state.commits.borrow().len(), 2, "パスワード欄の確定は知らせない");
    // 変換を通らない確定（英字の Enter・英字のあとの記号・全角の空白）も知らせる。読みは無い
    mock.state.commits.borrow_mut().clear();
    bridge.handle_shifted_alpha('A');
    bridge.handle_shifted_alpha('B');
    bridge.handle_enter();
    // 英字のあとの記号で英字が確定するのは、打ち始めの英字の自動の判別（auto_ascii、既定は入）が切のとき。入のときは
    // 「C「」が英字の打ちかけのまま残り、Escape で消える（元の 4187cd5 の動き）
    bridge.set_auto_ascii(false);
    bridge.handle_shifted_alpha('C');
    bridge.handle_punctuation("「");
    bridge.handle_escape();
    bridge.set_auto_ascii(true);
    // 何も打っていない Space（既定の full_width_space は入）で全角の空白
    bridge.handle_space();
    let got: Vec<(String, String)> = mock.state.commits.borrow().clone();
    assert_eq!(
        got,
        vec![("AB".to_string(), String::new()), ("C".to_string(), String::new()), ("\u{3000}".to_string(), String::new())]
    );
}

/// 六徳 IME：先読みの係の代わり（頼んだもの〔番号・前の字・読み〕を溜め、置いた答えを返す）
#[derive(Clone, Default)]
struct MockSaki {
    asked: Rc<RefCell<Vec<(u64, String, String)>>>,
    next: Rc<RefCell<Option<crate::sakiyomi::SakiAnswer>>>,
    off: Rc<std::cell::Cell<bool>>,
    warmed: Rc<std::cell::Cell<u32>>,
    typing: Rc<std::cell::Cell<bool>>,
}

impl crate::sakiyomi::SakiyomiClient for MockSaki {
    fn wait(&self) -> Option<Duration> {
        (!self.off.get()).then(|| Duration::from_millis(1200))
    }
    fn dispatch(&self, req_id: u64, before: &str, reading: &str) {
        self.asked.borrow_mut().push((req_id, before.to_string(), reading.to_string()));
    }
    fn take_latest(&self) -> Option<crate::sakiyomi::SakiAnswer> {
        self.next.borrow_mut().take()
    }
    fn wake(&self) {
        self.warmed.set(self.warmed.get() + 1);
    }
    fn while_typing(&self) -> bool {
        self.typing.get()
    }
}

/// （実装の残り 88）：ライブ変換で打っている間（候補の窓が無いとき）は、先読みの設定の
/// 「打っている間も小窓を出す」が入のときだけ先読みを出す。切（既定）なら今までどおり出さない。出たら Tab と Enter で入る
#[test]
fn lookahead_shows_while_typing_only_when_the_setting_says_so() {
    for typing in [false, true] {
        let (mut bridge, mock) = bridge_with_mock();
        let saki = MockSaki::default();
        saki.typing.set(typing);
        bridge.set_sakiyomi(Some(Box::new(saki.clone())));
        type_str(&mut bridge, "kasano");
        mock.set_result("かさの", &["傘の"]);
        bridge.apply_async_result();
        assert!(!bridge.is_converting() && bridge.suggestions().is_empty(), "ライブ変換で、窓は無い");
        bridge.saki.as_mut().expect("先読みの時").until = Instant::now();
        bridge.tick();
        let asked = saki.asked.borrow().clone();
        assert_eq!(asked.len(), 1);
        *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: asked[0].0, lines: vec!["傘の下で待った。".into(), "傘の骨が折れた。".into()] });
        bridge.saki_show_at = Some(Instant::now());
        let shown = lookahead(&bridge.apply_async_result());
        if !typing {
            assert_eq!(shown, None, "切なら出さない");
            continue;
        }
        assert_eq!(shown, Some(vec!["傘の下で待った。".to_string(), "傘の骨が折れた。".to_string()]));
        let out = bridge.lookahead_key(&KeyKind::Tab).expect("先読みへ移る");
        assert!(out.actions.iter().any(|a| matches!(a, Action::ShowLookahead { selected: Some(0), .. })));
        let out = bridge.lookahead_key(&KeyKind::Enter).expect("先読みを入れる");
        assert_eq!(commits(&out.actions), vec!["傘の傘の下で待った。"]);
    }
}

/// 欄が替わったら（打ちかけは残っていても）、待っていた先読みはあとから出ず、見えない先読みに Tab を取られない
#[test]
fn a_lookahead_held_or_shown_goes_when_the_field_changes() {
    for held in [true, false] {
        let (mut bridge, mock) = bridge_with_mock();
        let saki = MockSaki::default();
        saki.typing.set(true);
        bridge.set_sakiyomi(Some(Box::new(saki.clone())));
        type_str(&mut bridge, "kasano");
        mock.set_result("かさの", &["傘の"]);
        bridge.apply_async_result();
        bridge.saki.as_mut().expect("先読みの時").until = Instant::now();
        bridge.tick();
        let id = saki.asked.borrow()[0].0;
        *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: id, lines: vec!["傘の下で待った。".into()] });
        bridge.saki_show_at = Some(Instant::now() + if held { Duration::from_secs(5) } else { Duration::ZERO });
        assert_eq!(lookahead(&bridge.apply_async_result()).is_some(), !held);
        bridge.forget_context();
        bridge.forget_saki();
        bridge.saki_show_at = bridge.saki_show_at.map(|_| Instant::now());
        assert_eq!(lookahead(&bridge.tick()), None);
        assert!(bridge.lookahead_key(&KeyKind::Tab).is_err(), "見えない先読みは Tab を取らない");
    }
}

fn lookahead(actions: &[Action]) -> Option<Vec<String>> {
    actions.iter().find_map(|a| match a {
        Action::ShowLookahead { lines, .. } => Some(lines.0.clone()),
        _ => None,
    })
}

/// 六徳 IME：先読み。打っている間か変換中に、エンジンの答えのあと
/// 係の待つ間（1.2秒）だけ手が止まったら1回だけ頼む。次のキーのあとに着いた前の答えは出さない
#[test]
fn lookahead_is_asked_once_after_the_pause_and_a_stale_answer_is_dropped() {
    let (mut bridge, mock) = bridge_with_mock();
    let saki = MockSaki::default();
    bridge.set_sakiyomi(Some(Box::new(saki.clone())));
    // 打っている間に予測の窓が出る形で（ライブ変換では、打っている間は窓が無いので先読みを出さない）
    bridge.cfg.live_conversion = false;
    bridge.set_app_context(Some("雨の夜だった。"));
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の"]);
    bridge.apply_async_result();
    assert!(bridge.deferred_for().is_some(), "時を合わせる");
    bridge.saki.as_mut().expect("先読みの時").until = Instant::now() + Duration::from_secs(5);
    bridge.tick();
    assert!(saki.asked.borrow().is_empty(), "頼む時のうちは頼まない");
    bridge.saki.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    bridge.tick();
    let asked = saki.asked.borrow().clone();
    assert_eq!(asked.len(), 1, "1回だけ");
    assert_eq!((asked[0].1.as_str(), asked[0].2.as_str()), ("雨の夜だった。", "かさの"));
    *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: asked[0].0, lines: vec!["傘の下で待った。".into(), "傘の骨が折れた。".into()] });
    bridge.saki_show_at = Some(Instant::now());
    assert_eq!(lookahead(&bridge.apply_async_result()), Some(vec!["傘の下で待った。".to_string(), "傘の骨が折れた。".to_string()]));
    // 次のキーのあとに着いた前の答えは出さない
    bridge.saki.as_mut().map(|s| s.until = Instant::now());
    type_str(&mut bridge, "si");
    mock.set_result("かさのし", &["傘の死"]);
    bridge.apply_async_result();
    bridge.saki.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    let first = saki.asked.borrow()[0].0;
    type_str(&mut bridge, "ta");
    *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: saki.asked.borrow()[1].0, lines: vec!["古い".into(), "答え".into()] });
    assert_eq!(lookahead(&bridge.apply_async_result()), None, "打ち続けたあとの古い答え");
    *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: first, lines: vec!["もっと古い".into(), "答え".into()] });
    assert_eq!(lookahead(&bridge.apply_async_result()), None);
}

/// 六徳 IME：先読みを選ぶキー。先読みの行が出ている間だけ、Tab のキーで先読みへ移る
/// （もう一度で次へ、Shift+Tab で戻る）。Enter のキーで、いまの変換を確定してから先読みの字を入れる。Escape のキーで先読みから出る。
/// ほかのキーで先読みは消え、出ていなければ Tab は今までどおり
#[test]
fn tab_moves_into_the_lookahead_only_while_it_is_shown() {
    let (mut bridge, mock) = bridge_with_mock();
    let saki = MockSaki::default();
    bridge.set_sakiyomi(Some(Box::new(saki.clone())));
    assert!(matches!(bridge.lookahead_key(&KeyKind::Tab), Err(ref a) if a.is_empty()), "出ていなければ今までどおり");
    let show = |bridge: &mut EngineBridge, mock: &MockClient| {
        type_str(bridge, "kasano");
        mock.set_result("かさの", &["傘の", "笠の"]);
        bridge.apply_async_result();
        bridge.handle_space();
        bridge.saki.as_mut().expect("先読みの時").until = Instant::now();
        bridge.tick();
        let id = saki.asked.borrow().last().unwrap().0;
        *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: id, lines: vec!["下で待った".into(), "骨が折れた".into()] });
        bridge.saki_show_at = Some(Instant::now());
        let a = bridge.apply_async_result();
        assert_eq!(lookahead(&a), Some(vec!["下で待った".to_string(), "骨が折れた".to_string()]));
    };
    show(&mut bridge, &mock);
    let sel = |o: Result<KeyOutcome, Vec<Action>>| match o {
        Ok(o) => o.actions.iter().find_map(|a| match a {
            Action::ShowLookahead { selected, .. } => Some(*selected),
            _ => None,
        }),
        Err(_) => panic!("先読みのキーとして受けていない"),
    };
    assert_eq!(sel(bridge.lookahead_key(&KeyKind::Tab)), Some(Some(0)), "Tab で1本目へ");
    assert_eq!(sel(bridge.lookahead_key(&KeyKind::Tab)), Some(Some(1)), "もう一度で次へ");
    assert_eq!(sel(bridge.lookahead_key(&KeyKind::Tab)), Some(Some(0)), "終わりから頭へ");
    assert_eq!(sel(bridge.lookahead_key(&KeyKind::ShiftTab)), Some(None), "Shift+Tab で戻ると、先読みから出る");
    assert_eq!(sel(bridge.lookahead_key(&KeyKind::ShiftTab)), Some(Some(1)), "Shift+Tab で終わりの1本へ");
    assert_eq!(sel(bridge.lookahead_key(&KeyKind::Escape)), Some(None), "Escape で先読みから出る（変換はそのまま）");
    assert!(bridge.is_converting());
    assert!(matches!(bridge.lookahead_key(&KeyKind::Enter), Err(_)), "選んでいなければ Enter は今までどおり");
    // Enter で入れる（いまの変換を確定してから、先読みの字）
    show(&mut bridge, &mock);
    bridge.lookahead_key(&KeyKind::Tab).ok().expect("Tab");
    let o = bridge.lookahead_key(&KeyKind::Enter).ok().expect("Enter");
    let commits: Vec<&str> = o.actions.iter().filter_map(|a| match a { Action::Commit { text } => Some(text.as_str()), _ => None }).collect();
    assert_eq!(commits, vec!["傘の下で待った"]);
    assert!(!bridge.is_active(), "確定して終わる");
    assert!(matches!(bridge.lookahead_key(&KeyKind::Tab), Err(ref a) if a.is_empty()), "入れたあとは今までどおり");
    // ほかのキーで消える
    show(&mut bridge, &mock);
    match bridge.lookahead_key(&KeyKind::Down) {
        Err(a) => assert_eq!(lookahead(&a), Some(vec![]), "消す"),
        Ok(_) => panic!("↓ は先読みのキーでない"),
    }
    assert!(matches!(bridge.lookahead_key(&KeyKind::Tab), Err(ref a) if a.is_empty()), "消えたあとの Tab は今までどおり");
}

/// 六徳 IME：先回り。エンジンの答えから 0.3秒（待つ間がそれより短ければ待つ間）で裏で頼み、
/// 答えは手が止まって待つ間が過ぎたときに出す（先に着いても待つ間までは出さない）。打てば、持っている答えも捨てる。
/// 係は置いただけでは起こさず、打ったとき（先読みが入っているときだけ）に起こす
#[test]
fn lookahead_is_asked_ahead_and_shown_when_the_pause_is_reached() {
    let (mut bridge, mock) = bridge_with_mock();
    bridge.cfg.live_conversion = false;
    let saki = MockSaki::default();
    bridge.set_sakiyomi(Some(Box::new(saki.clone())));
    assert_eq!(saki.warmed.get(), 0, "置いただけでは係を起こさない（2026-11-30 作者の選び B）");
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の"]);
    bridge.apply_async_result();
    assert!(saki.warmed.get() >= 1, "打ったときに起こす");
    let ask_in = bridge.saki.as_ref().expect("頼む時").until.saturating_duration_since(Instant::now());
    let show_in = bridge.saki_show_at.expect("出す時").saturating_duration_since(Instant::now());
    assert!(ask_in <= Duration::from_millis(300), "先回りで頼む：{ask_in:?}");
    assert!(show_in > Duration::from_millis(1000), "出すのは待つ間のあと：{show_in:?}");
    bridge.saki.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    let id = saki.asked.borrow().last().expect("頼んだ").0;
    *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: id, lines: vec!["下で待った".into(), "骨が折れた".into()] });
    assert_eq!(lookahead(&bridge.apply_async_result()), None, "待つ間までは出さない");
    let d = bridge.deferred_for().expect("出す時に起こしてもらう");
    assert!(d > Duration::from_millis(500), "{d:?}");
    assert_eq!(lookahead(&bridge.tick()), None, "まだ");
    bridge.saki_show_at = Some(Instant::now());
    assert_eq!(lookahead(&bridge.tick()), Some(vec!["下で待った".to_string(), "骨が折れた".to_string()]), "待つ間が過ぎたら出す");
    assert_eq!(lookahead(&bridge.tick()), None, "1回だけ");
    // 持っている答えは、打てば捨てる
    type_str(&mut bridge, "si");
    mock.set_result("かさのし", &["傘の死"]);
    bridge.apply_async_result();
    bridge.saki.as_mut().unwrap().until = Instant::now();
    bridge.tick();
    let id = saki.asked.borrow().last().unwrap().0;
    *saki.next.borrow_mut() = Some(crate::sakiyomi::SakiAnswer { req_id: id, lines: vec!["古い".into()] });
    bridge.apply_async_result();
    type_str(&mut bridge, "ta");
    bridge.saki_show_at = Some(Instant::now());
    assert_eq!(lookahead(&bridge.tick()), None, "打ったあとは、持っていた答えを出さない");
    // 切なら打っても起こさない
    let (mut bridge, mock) = bridge_with_mock();
    let off = MockSaki::default();
    off.off.set(true);
    bridge.set_sakiyomi(Some(Box::new(off.clone())));
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の"]);
    bridge.apply_async_result();
    assert_eq!(off.warmed.get(), 0);
}

/// 先読みを頼まない時：係の設定が切・パスワード欄・読みや前の字に鍵や URL のような字があるとき
#[test]
fn lookahead_is_not_asked_when_off_private_or_sensitive() {
    let ask_after = |bridge: &mut EngineBridge, mock: &MockClient| {
        type_str(bridge, "kasano");
        mock.set_result("かさの", &["傘の"]);
        bridge.apply_async_result();
        if let Some(s) = bridge.saki.as_mut() {
            s.until = Instant::now();
        }
        bridge.tick();
        bridge.handle_escape();
    };
    let (mut bridge, mock) = bridge_with_mock();
    let saki = MockSaki::default();
    saki.off.set(true);
    bridge.set_sakiyomi(Some(Box::new(saki.clone())));
    ask_after(&mut bridge, &mock);
    assert!(saki.asked.borrow().is_empty(), "係の設定が切");
    saki.off.set(false);
    bridge.set_private_field(true);
    ask_after(&mut bridge, &mock);
    bridge.set_private_field(false);
    assert!(saki.asked.borrow().is_empty(), "パスワード欄");
    bridge.set_app_context(Some("https://example.com/?token=abc"));
    ask_after(&mut bridge, &mock);
    assert!(saki.asked.borrow().iter().all(|(_, before, _)| !before.contains("example.com")), "URL は渡さない");
    let (mut bridge, mock) = bridge_with_mock();
    ask_after(&mut bridge, &mock);
    assert!(bridge.saki.is_none(), "係がいなければ待たない");
}

/// オリジナルIME：辞書でふるう段は、辞書の上でその読みと読める候補だけを残す。エンジンの「もしかして」が出す
/// ひらがなの直し（もろちん → もちろん）は、読みとは読めないが、落とさない（本物の IME で、この段で落ちて窓に出なかった）
#[test]
fn the_lexicon_keeps_the_typo_fix_in_hiragana() {
    let table = "諸	もろ	12.0	noun
ちん	ちん	12.0	noun
もちろん	もちろん	8.0	adv
";
    let path = std::env::temp_dir().join(format!(
        "setsuna-bridge-lexicon-typo-{}.lexicon",
        std::process::id()
    ));
    std::fs::write(&path, crate::lexicon::Lexicon::build(table, None).unwrap()).unwrap();
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_lexicon(&crate::config::LexiconCfg {
        file: Some(path.to_string_lossy().into_owned()),
    });
    type_str(&mut bridge, "morochinn");
    answer_scored(&mock, &["もろちん", "もちろん", "諸ちん"], &[-1.0, -1.1, -1.2]);
    bridge.apply_async_result();
    let (list, _) = shown(&bridge.handle_space().actions).unwrap();
    assert_eq!(list.get(1).map(String::as_str), Some("もちろん"), "{list:?}");
    let _ = std::fs::remove_file(&path);
}

/// オリジナルIME：エンジンが自分で位置を決めた候補（`candidate_pinned`。漢数字の形・旧字・作品の語など）は、
/// 辞書でふるう段でも落とさず、その位置のまま出す。本物の IME で、11gatu7ka の窓に「十一月七日」が無く、1番目が「11月7か」だった
/// （エンジンの点が 0 なので、この段が辞書の点だけで並べ直し、辞書で読めない「十一月七日」を落としていた）
#[test]
fn the_engines_pinned_candidates_keep_their_place() {
    let table = "月	がつ	6.0	suffix
日	か	9.0	suffix
か	か	3.0	particle
";
    let path = std::env::temp_dir().join(format!(
        "setsuna-bridge-lexicon-pinned-{}.lexicon",
        std::process::id()
    ));
    std::fs::write(&path, crate::lexicon::Lexicon::build(table, None).unwrap()).unwrap();
    let answer = |mock: &MockClient, cands: &[&str], pinned: &[bool]| {
        let (req_id, _, reading) = mock.state.dispatched.borrow().last().cloned().unwrap();
        *mock.state.next.borrow_mut() = Some(EngineResult {
            req_id,
            reading,
            candidates: cands.iter().map(|s| s.to_string()).collect(),
            scores: vec![0.0; cands.len()],
            pinned: pinned.to_vec(),
            ..Default::default()
        });
    };
    let lexicon = crate::config::LexiconCfg { file: Some(path.to_string_lossy().into_owned()) };
    // 横書き：1番目 11月7日・2番目 十一月七日
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_lexicon(&lexicon);
    type_str(&mut bridge, "11gatu7ka");
    answer(&mock, &["11月7日", "十一月七日", "11月7か", "11月7火"], &[true, true, false, false]);
    bridge.apply_async_result();
    let (list, _) = shown(&bridge.handle_space().actions).unwrap();
    assert_eq!(list.get(..2), Some(&["11月7日".to_string(), "十一月七日".to_string()][..]), "{list:?}");
    // 縦書き：1番目 十一月七日
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_lexicon(&lexicon);
    type_str(&mut bridge, "11gatu7ka");
    answer(&mock, &["十一月七日", "11月7日", "11月7か"], &[true, true, false]);
    bridge.apply_async_result();
    let (list, _) = shown(&bridge.handle_space().actions).unwrap();
    assert_eq!(list.first().map(String::as_str), Some("十一月七日"), "{list:?}");
    // 印の無い答え（前のエンジン）では、今までどおり辞書で並べる（落ちてもよい）
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_lexicon(&lexicon);
    type_str(&mut bridge, "11gatu7ka");
    answer(&mock, &["11月7日", "十一月七日", "11月7か"], &[]);
    bridge.apply_async_result();
    assert!(shown(&bridge.handle_space().actions).is_some());
    let _ = std::fs::remove_file(&path);
}

/// オリジナルIME：エンジンの答え1つ（NOVEL_IME_ONE の JSON：読み r・候補 c・印 p）を、本物の窓と同じ段に通し、
/// 段ごとの並びを出す。候補がどの段で足されたか（「學校の桜」など）を見る。作り物の読みだけに使う
/// `NOVEL_IME_ONE=<json> cargo test -p setsuna-core --lib window_stages_of_one_answer -- --ignored --nocapture`
#[test]
#[ignore]
fn window_stages_of_one_answer() {
    let lex = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("setsuna-ime/models/lexicon/lexicon-v1.lexicon");
    let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(std::env::var("NOVEL_IME_ONE").unwrap()).unwrap()).unwrap();
    let cfg = crate::config::LexiconCfg { file: Some(lex.to_string_lossy().into_owned()) };
    let (mut bridge, _mock) = bridge_with_mock();
    bridge.set_lexicon(&cfg);
    let reading = s["r"].as_str().unwrap().to_string();
    let cands: Vec<String> = s["c"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let pins: Vec<bool> = s["p"].as_array().unwrap().iter().map(|v| v.as_bool().unwrap()).collect();
    let mut res = EngineResult { reading: reading.clone(), scores: vec![0.0; cands.len()], candidates: cands.clone(), pinned: pins, ..Default::default() };
    bridge.order_engine_result(&mut res);
    println!("order_engine_result: {:?}", res.candidates);
    let raw = std::mem::take(&mut res.candidates);
    let p: Vec<(usize, String)> = raw.iter().enumerate().filter(|(i, _)| res.pinned.get(*i).copied().unwrap_or(false)).map(|(i, c)| (i, c.clone())).collect();
    println!("finish_list_pinned: {:?}", bridge.finish_list_pinned(&reading, None, raw, true, &p));
}

/// オリジナルIME：エンジンの1位と、本物の辞書で並べ直したあとの窓の1位が、どれだけ食い違うか。
/// NOVEL_IME_REAL_SET の JSON（並び：読み r・正しい字 gold・候補 c・印 p）を、本物の窓と同じ段（`order_engine_result`・
/// `finish_list`・`repin`）に通し、数だけを出す（本文は出さない）
/// `cargo test -p setsuna-core --lib how_often_the_window_changes_the_top -- --ignored --nocapture`
#[test]
#[ignore]
fn how_often_the_window_changes_the_top() {
    let lex = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("setsuna-ime/models/lexicon/lexicon-v1.lexicon");
    let set: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(std::env::var("NOVEL_IME_REAL_SET").unwrap()).unwrap()).unwrap();
    let cfg = crate::config::LexiconCfg { file: Some(lex.to_string_lossy().into_owned()) };
    let (mut bridge, _mock) = bridge_with_mock();
    bridge.set_lexicon(&cfg);
    let (mut n, mut differ, mut eng_ok, mut win_ok, mut win_ok_pinned_off, mut win_ok_all) = (0, 0, 0, 0, 0, 0);
    for s in &set {
        let reading = s["r"].as_str().unwrap().to_string();
        let gold = s["gold"].as_str().unwrap();
        let cands: Vec<String> = s["c"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        if cands.is_empty() {
            continue;
        }
        let pins: Vec<bool> = s["p"].as_array().unwrap().iter().map(|v| v.as_bool().unwrap()).collect();
        let mut window = |pinned: Vec<bool>| -> Vec<String> {
            let mut res = EngineResult { reading: reading.clone(), scores: vec![0.0; cands.len()], candidates: cands.clone(), pinned, ..Default::default() };
            bridge.order_engine_result(&mut res);
            let raw = std::mem::take(&mut res.candidates);
            let p: Vec<(usize, String)> = if res.pinned.len() == raw.len() {
                raw.iter().enumerate().filter(|(i, _)| res.pinned[*i]).map(|(i, c)| (i, c.clone())).collect()
            } else {
                Vec::new()
            };
            bridge.finish_list_pinned(&reading, None, raw, true, &p)
        };
        let w = window(pins);
        let w0 = window(Vec::new());
        // 案：エンジンの並びをそのまま使う（全部に印）
        let wa = window(vec![true; cands.len()]);
        win_ok_all += (wa.first().map(String::as_str) == Some(gold)) as usize;
        n += 1;
        differ += (w.first() != cands.first()) as usize;
        eng_ok += (cands[0] == gold) as usize;
        win_ok += (w.first().map(String::as_str) == Some(gold)) as usize;
        win_ok_pinned_off += (w0.first().map(String::as_str) == Some(gold)) as usize;
    }
    // 上から k 個だけに印（ほかの印はそのまま）：1位・3位までの当たり・窓の長さ（全部に印で妙な候補が残った）
    for k in [1usize, 2, 3, 5, 99] {
        let (mut t1, mut t3, mut len) = (0, 0, 0);
        for s in &set {
            let reading = s["r"].as_str().unwrap().to_string();
            let gold = s["gold"].as_str().unwrap();
            let cands: Vec<String> = s["c"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
            if cands.is_empty() {
                continue;
            }
            let p0: Vec<bool> = s["p"].as_array().unwrap().iter().map(|v| v.as_bool().unwrap()).collect();
            let pinned: Vec<bool> = (0..cands.len()).map(|i| i < k || p0.get(i).copied().unwrap_or(false)).collect();
            let mut res = EngineResult { reading: reading.clone(), scores: vec![0.0; cands.len()], candidates: cands.clone(), pinned, ..Default::default() };
            bridge.order_engine_result(&mut res);
            let raw = std::mem::take(&mut res.candidates);
            let p: Vec<(usize, String)> = if res.pinned.len() == raw.len() {
                raw.iter().enumerate().filter(|(i, _)| res.pinned[*i]).map(|(i, c)| (i, c.clone())).collect()
            } else {
                Vec::new()
            };
            let w = bridge.finish_list_pinned(&reading, None, raw, true, &p);
            t1 += (w.first().map(String::as_str) == Some(gold)) as usize;
            t3 += w.iter().take(3).any(|c| c == gold) as usize;
            len += w.len();
            if reading == "11がつ7か" || reading == "11がつ7にち" {
                println!("上から{k}：{reading} → {:?}", &w[..w.len().min(8)]);
            }
        }
        println!("上から{k}個に印：1位 {t1}・3位まで {t3}・窓の長さ 計 {len}");
    }
    println!("区切り {n}：窓の1位がエンジンの1位と違う {differ}。1位の当たり エンジン {eng_ok}・窓（印あり）{win_ok}・窓（印なし＝前の版）{win_ok_pinned_off}・案：エンジンの並びのまま {win_ok_all}");
}

/// オリジナルIME：本物の辞書（%LOCALAPPDATA%\setsuna-ime の lexicon-v1）と、エンジンの本物の答え
/// （環境変数 NOVEL_IME_REAL_ANSWERS の JSON：読みごとに候補 c と印 p）で、窓の並びを見る。
/// `cargo test -p setsuna-core --lib real_lexicon -- --ignored --nocapture`
#[test]
#[ignore]
fn real_lexicon_keeps_the_engines_pinned_candidates() {
    let lex = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("setsuna-ime/models/lexicon/lexicon-v1.lexicon");
    let answers: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(std::env::var("NOVEL_IME_REAL_ANSWERS").unwrap()).unwrap()).unwrap();
    let cfg = crate::config::LexiconCfg { file: Some(lex.to_string_lossy().into_owned()) };
    for (romaji, reading, pinned_on) in [("11gatu7ka", "11がつ7か", true), ("11gatu7ka", "11がつ7か", false), ("gakkounosakura", "がっこうのさくら", true)] {
        let a = &answers[reading];
        let cands: Vec<String> = a["c"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let pins: Vec<bool> = if pinned_on { a["p"].as_array().unwrap().iter().map(|v| v.as_bool().unwrap()).collect() } else { vec![] };
        let (mut bridge, mock) = bridge_with_mock();
        bridge.set_lexicon(&cfg);
        type_str(&mut bridge, romaji);
        let (req_id, _, r) = mock.state.dispatched.borrow().last().cloned().unwrap();
        *mock.state.next.borrow_mut() = Some(EngineResult {
            req_id,
            reading: r,
            scores: vec![0.0; cands.len()],
            candidates: cands.clone(),
            pinned: pins,
            ..Default::default()
        });
        bridge.apply_async_result();
        let (list, _) = shown(&bridge.handle_space().actions).unwrap();
        println!("{reading} 印{} → {:?}", if pinned_on { "あり" } else { "なし" }, &list[..list.len().min(6)]);
        println!("   後ろ {:?}", &list[list.len().saturating_sub(5)..]);
        if pinned_on && reading == "11がつ7か" {
            assert_eq!(&list[..2], ["11月7日", "十一月七日"]);
        }
        if pinned_on && reading == "がっこうのさくら" {
            assert!(list.contains(&"學校の櫻".to_string()), "{list:?}");
        }
    }
}

/// Rittoku IME：元の setsuna-ime の 3408bff（issue #6）の試しを、手元の作り（英日混在のモデルを直に読む）に合わせて移した
#[test]
fn a_shift_released_a_key_late_offers_the_reading_put_right_as_rittoku_reads_it() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let mixed_bridge = || {
        let (mut bridge, mock) = bridge_with_mock();
        bridge.set_mixed(Some(model.clone()), &crate::config::default_symbol_map(), crate::mixed::Casing::of(&crate::config::FrontendCfg::default()));
        (bridge, mock)
    };
    // 手元の英日混在は IMENo をはじめから IME＋の と読むことがあるので、直した読みが本読みか Space の別の読みの
    // どちらかで頼まれることを見る（元の試しは IMEN を英語のまま残す前提）
    for (typed, meant) in [("IMENotsukaikata", "IMEのつかいかた"), ("PCWokatta", "PCをかった"), ("AIDake", "AIだけ")] {
        let (mut bridge, mock) = mixed_bridge();
        type_str(&mut bridge, typed);
        let first = mock.dispatched_readings().last().unwrap().clone();
        mock.set_result(&first, &[first.as_str()]);
        bridge.apply_async_result();
        bridge.handle_space();
        let asked = mock.dispatched_readings();
        assert!(asked.iter().any(|r| r == meant), "{typed}: {asked:?}");
    }
    // 打ったとおりの英語の語（IMENote は英語でも読める）は、本読みを替えない
    let (mut bridge, mock) = mixed_bridge();
    type_str(&mut bridge, "IMENote");
    assert!(mock.dispatched_readings().last().unwrap().starts_with("IME"), "{:?}", mock.dispatched_readings());
}

/// Rittoku IME：元の setsuna-ime の aea41c4（issue #6）の考え方：Shift の押し残しを直した読みの候補を一度選ぶと、
/// 次からは1番目に出る（学習を、別の読みの候補も入った一覧全体にかける）。手元の英日混在に合わせて AIDake で
#[test]
fn a_slip_put_right_chosen_once_comes_first_after_as_rittoku_reads_it() {
    let dir = std::env::temp_dir().join(format!("setsuna-bridge-slip-learn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed")).unwrap());
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_mixed(Some(model), &crate::config::default_symbol_map(), crate::mixed::Casing::of(&crate::config::FrontendCfg::default()));
    bridge.set_learning(Some(Learning::at(dir.join("learning.jsonl"), &crate::config::LearningCfg::at_once())));
    let convert = |bridge: &mut EngineBridge| {
        type_str(bridge, "AIDake");
        let first = mock.dispatched_readings().last().unwrap().clone();
        mock.set_result(&first, &["AIDあけ"]);
        bridge.apply_async_result();
        bridge.handle_space();
        assert_eq!(mock.dispatched_readings().last().unwrap(), "AIだけ");
        mock.set_result("AIだけ", &["AIだけ", "AIダケ"]);
        shown(&bridge.apply_async_result()).unwrap()
    };
    let (list, _) = convert(&mut bridge);
    assert_ne!(list[0], "AIだけ", "{list:?}");
    let at = list.iter().position(|c| c == "AIだけ").unwrap();
    for _ in 0..at {
        bridge.handle_down();
    }
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["AIだけ"]);
    let (list, _) = convert(&mut bridge);
    assert_eq!(list[0], "AIだけ", "{list:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 辞書チューニングで上げた字・下げた字が、フロントエンドの辞書の並べ直しのあとも保たれるか（実機確認リスト 96）。
/// エンジンの答え（`RITTOKU_PRIO_ANSWERS`、仮の置き場で優先.json を当てて取ったもの）と本物の辞書（読むだけ）で。
/// `cargo test -p setsuna-core --lib real_lexicon_keeps_tuning -- --ignored --nocapture`
#[test]
#[ignore]
fn real_lexicon_keeps_tuning_priority() {
    let lex = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("setsuna-ime/models/lexicon/lexicon-v1.lexicon");
    let answers: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(std::env::var("RITTOKU_PRIO_ANSWERS").unwrap()).unwrap()).unwrap();
    let cfg = crate::config::LexiconCfg { file: Some(lex.to_string_lossy().into_owned()) };
    for key in ["きしゃ（優先なし）", "きしゃ"] {
        let cands: Vec<String> = answers[key]["c"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let pins: Vec<bool> = answers[key]["p"].as_array().unwrap().iter().map(|v| v.as_bool().unwrap()).collect();
        let (mut bridge, mock) = bridge_with_mock();
        bridge.set_lexicon(&cfg);
        type_str(&mut bridge, "kisya");
        let (req_id, _, r) = mock.state.dispatched.borrow().last().cloned().unwrap();
        *mock.state.next.borrow_mut() = Some(EngineResult {
            req_id,
            reading: r,
            scores: vec![0.0; cands.len()],
            candidates: cands.clone(),
            pinned: if pins.iter().any(|&p| p) { pins } else { vec![] },
            ..Default::default()
        });
        bridge.apply_async_result();
        let (list, _) = shown(&bridge.handle_space().actions).unwrap();
        println!("{key} エンジン {:?}", &cands[..cands.len().min(10)]);
        println!("{key} 窓     {:?}", &list[..list.len().min(10)]);
        if key == "きしゃ" {
            assert_eq!(list[0], "汽者", "{list:?}");
            let pos = list.iter().position(|c| c == "記者").unwrap();
            assert!(pos >= 8, "記者が {pos} 番目（0から）：{list:?}");
        }
    }
}

/// 「学習で1番目に上がってよい」（上がっても印は付けたまま）
#[test]
fn the_typo_fix_is_marked_for_the_window() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "morochinn");
    answer_scored(&mock, &["もろちん", "もちろん", "諸ちん"], &[-1.0, -1.1, -1.2]);
    bridge.apply_async_result();
    let (list, _) = shown(&bridge.handle_space().actions).unwrap();
    let marks = bridge.typo_marks(&list);
    let marked: Vec<&str> = list
        .iter()
        .zip(&marks)
        .filter(|(_, m)| **m)
        .map(|(c, _)| c.as_str())
        .collect();
    assert_eq!(marked, ["もちろん"], "{list:?}");
    // 学習で1番目に上がっても、印は付けたまま
    let learned: Vec<String> = ["もちろん", "もろちん", "モロチン"].iter().map(|s| s.to_string()).collect();
    assert_eq!(bridge.typo_marks(&learned), [true, false, false]);
}

#[test]
fn no_typo_marks_without_a_list_reading() {
    let (bridge, _mock) = bridge_with_mock();
    let list: Vec<String> = ["もちろん"].iter().map(|s| s.to_string()).collect();
    assert_eq!(bridge.typo_marks(&list), [false]);
}

// IME-N-05：エンジンが止まっても打てなくならない（かなで確定できる）

#[test]
fn no_engine_commits_the_kana() {
    let mut bridge = EngineBridge::new(None);
    type_str(&mut bridge, "kana");
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["かな"]);
    type_str(&mut bridge, "kana");
    let space = bridge.handle_space();
    assert!(space.consumed);
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["かな"]);
    type_str(&mut bridge, "kana");
    bridge.handle_convert_to(Form::Katakana);
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["カナ"]);
}

#[test]
fn an_engine_that_stops_mid_typing_still_commits() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "ka");
    mock.set_result("か", &["蚊"]);
    bridge.apply_async_result();
    mock.state.gone.set(true);
    type_str(&mut bridge, "na");
    bridge.apply_async_result();
    let out = bridge.handle_enter();
    // 止まる前の答え（蚊）は読みがもう違うので使わず、打った字のかなで確定する
    assert_eq!(commits(&out.actions), vec!["かな"]);
    type_str(&mut bridge, "kana");
    bridge.handle_space();
    bridge.apply_async_result();
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["かな"]);
}

#[test]
fn an_engine_that_never_answers_still_commits() {
    // 生きているが答えない（固まった）エンジン：キーの道は待たずに、かなで確定できる
    let (mut bridge, _mock) = bridge_with_mock();
    type_str(&mut bridge, "kana");
    bridge.apply_async_result();
    let t = Instant::now();
    let space = bridge.handle_space();
    assert!(space.consumed);
    let out = bridge.handle_enter();
    assert!(t.elapsed() < Duration::from_millis(400), "{:?}", t.elapsed());
    assert_eq!(commits(&out.actions), vec!["かな"]);
}

/// 六徳 IME（本物の IME で確かめた）：/ のキー（中点）を3回打って Space は、空白を打たず変換する
/// （英日混在が記号だけの入力を英語と見て、Space で空白を足していた。エンジンは「・・・」の1位に「…」を出す）
#[test]
fn three_slashes_and_space_convert_rather_than_type_a_space() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let mut symbols = crate::config::default_symbol_map();
    symbols.insert("slash".into(), "・".into());
    for before in [Some("あ"), Some(""), Some("これは")] {
        let (mut bridge, mock) = bridge_with_mock();
        bridge.set_mixed(Some(model.clone()), &symbols, crate::mixed::Casing::of(&crate::config::FrontendCfg::default()));
        bridge.set_app_context(before);
        for _ in 0..3 {
            bridge.handle_punctuation("・");
        }
        assert_eq!(bridge.composing.preedit(), "・・・", "{before:?}");
        let out = bridge.handle_space();
        assert_ne!(preedit(&out.actions).as_deref(), Some("・・・ "), "空白を足さない {before:?}");
        assert_ne!(preedit(&out.actions).as_deref(), Some("/// "), "空白を足さない {before:?}");
        assert_eq!(mock.state.dispatched.borrow().last().map(|d| d.2.clone()).as_deref(), Some("・・・"), "{before:?}");
    }
}

/// 六徳 IME：配るモデルで、Shift で打った略語のあとの
/// ローマ字はかなに、読点は「、」になる（キーの流れのまま：Shift の字・字・読点のキー）
#[test]
fn keys_after_a_shifted_acronym_go_back_to_kana() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let keys = |bridge: &mut EngineBridge, s: &str| {
        for c in s.chars() {
            match c {
                ',' => bridge.handle_punctuation("、"),
                c if c.is_ascii_uppercase() => bridge.handle_shifted_alpha(c),
                c => bridge.handle_char(c),
            };
        }
    };
    // エンジンが読みをそのまま1位に返す（本物の窓では、打つたびに答えが戻って先に当たる）
    let echo_keys = |bridge: &mut EngineBridge, mock: &MockClient, s: &str| {
        for c in s.chars() {
            match c {
                ',' => bridge.handle_punctuation("、"),
                c if c.is_ascii_uppercase() => bridge.handle_shifted_alpha(c),
                c => bridge.handle_char(c),
            };
            let last = mock.state.dispatched.borrow().last().map(|d| d.2.clone());
            if let Some(r) = last {
                mock.set_result(&r, &[r.as_str()]);
                bridge.apply_async_result();
            }
        }
    };
    for before in [None, Some(""), Some("これは")] {
        for (typed, want) in [("IMEno", "IMEの"), ("IME,", "IME、"), ("IME,mada,", "IME、まだ、")] {
            let (mut bridge, mock) = bridge_with_mock();
            bridge.set_mixed(Some(model.clone()), &crate::config::default_symbol_map(), crate::mixed::Casing::of(&crate::config::FrontendCfg::default()));
            bridge.set_app_context(before);
            echo_keys(&mut bridge, &mock, typed);
            let sent = mock.state.dispatched.borrow().last().map(|d| d.2.clone()).unwrap_or_default();
            assert_eq!(sent, want, "エンジンへの読み {before:?} {typed}");
        }
    }
    for before in [None, Some(""), Some("これは"), Some("今日は")] {
        for (typed, want) in [("IMEno", "IMEの"), ("IME,mada,", "IME、まだ、"), ("IMEwotsukau", "IMEをつかう"), ("IMENo", "IMEの")] {
            let (mut bridge, _mock) = bridge_with_mock();
            bridge.set_mixed(Some(model.clone()), &crate::config::default_symbol_map(), crate::mixed::Casing::of(&crate::config::FrontendCfg::default()));
            bridge.set_app_context(before);
            keys(&mut bridge, typed);
            let out = bridge.handle_enter();
            assert_eq!(commits(&out.actions).concat(), want, "{before:?} {typed}");
        }
    }
}

/// 元の 11365a6 の取り込み：下線が切のときは前の動きのまま、打っている途中の Tab は予測を開き、
/// ↓は変換する（元の新しい動きでは Tab が迷う区切りへ、↓が予測）。既定は入なので、切にして見る
#[test]
fn without_underlines_tab_opens_predictions_and_down_converts_as_before() {
    let path = std::env::temp_dir().join(format!(
        "rittoku-bridge-predict-tab-{}.jsonl",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let (mut bridge, mock) = bridge_with_mock();
    assert!(bridge.cfg.mark_uncertain, "2026-12-06 から既定は入");
    bridge.cfg.mark_uncertain = false;
    bridge.cfg.live_conversion = true;
    bridge.set_predictor(Some(crate::predict::Predictor::at(path.clone())));
    type_str(&mut bridge, "kasanoshita");
    mock.set_result("かさのした", &["傘の下"]);
    bridge.apply_async_result();
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["傘の下"]);
    type_str(&mut bridge, "kasanos");
    assert_eq!(bridge.predictions().len(), 1);
    let out = bridge.handle_tab(false);
    assert_eq!(preedit(&out.actions).as_deref(), Some("傘の下"));
    bridge.handle_escape();
    // ↓は予測を開かず、変換を頼む（Space と同じ）
    let n = mock.dispatched_readings().len();
    bridge.handle_down();
    assert!(mock.dispatched_readings().len() >= n);
    assert!(bridge.comp.prediction.is_none());
    let _ = std::fs::remove_file(&path);
}

/// 記号の隣の数字は、縦書きと分かった欄では効かせない。
/// 分からないときは横として入。欄が替われば（forget_context）測り直す
#[test]
fn symbol_digits_are_off_in_a_vertical_field() {
    let (mut bridge, _mock) = bridge_with_mock();
    assert!(bridge.cfg.symbol_digits, "既定は入");
    assert!(bridge.symbol_digits(), "分からないときは入");
    bridge.set_vertical_hint(Some(false));
    assert!(bridge.symbol_digits(), "横は入");
    bridge.set_vertical_hint(Some(true));
    assert!(!bridge.symbol_digits(), "縦は切");
    bridge.forget_context();
    assert_eq!(bridge.vertical_hint(), None, "欄が替われば測り直す");
    bridge.cfg.symbol_digits = false;
    assert!(!bridge.symbol_digits(), "設定が切なら切");
    // 後処理：縦では漢数字のまま、横では数字に
    assert_eq!(crate::postprocess::apply("ごじゅう%おふ", vec!["五十%オフ".into()], crate::config::SymbolWidth::AsTyped, "", false), ["五十%オフ"]);
    assert_eq!(crate::postprocess::apply("ごじゅう%おふ", vec!["五十%オフ".into()], crate::config::SymbolWidth::AsTyped, "", true), ["50%オフ"]);
}

/// 窓の確かめ：縦書きの原稿エディターは、形でも、アプリの答えでも横書きに見え、「50％オフ」が1番目に出た。
/// エンジンが答えに添えた向き（原稿エディターの知らせ）を、形の見立てより先に、その答えから使う。向きが替われば次の答えから替わる
#[test]
fn the_engines_word_on_the_writing_direction_comes_before_the_shape() {
    let (mut bridge, mock) = bridge_with_mock();
    let first = |bridge: &mut EngineBridge, mock: &MockClient, told: Option<bool>| {
        type_str(bridge, "gojuu");
        bridge.handle_punctuation("％");
        type_str(bridge, "ofu");
        bridge.set_vertical_hint(Some(false)); // 形は横と出る
        let (req_id, _, reading) = mock.state.dispatched.borrow().last().cloned().unwrap();
        *mock.state.next.borrow_mut() = Some(EngineResult {
            req_id,
            reading,
            candidates: vec!["五十％オフ".into(), "ごじゅう％おふ".into()],
            vertical: told,
            ..Default::default()
        });
        bridge.apply_async_result();
        let (list, _) = shown(&bridge.handle_space().actions).unwrap();
        bridge.handle_escape();
        bridge.handle_escape();
        bridge.handle_escape();
        list[0].clone()
    };
    let digits = |s: &str| s.starts_with("50");
    let kanji = |s: &str| s.starts_with("五十");
    let got = first(&mut bridge, &mock, Some(true));
    assert!(kanji(&got), "縦書きと知らされた：{got}");
    let got = first(&mut bridge, &mock, Some(false));
    assert!(digits(&got), "同じ欄で横書きに替わった：{got}");
    let got = first(&mut bridge, &mock, Some(true));
    assert!(kanji(&got), "また縦書きに：{got}");
    let got = first(&mut bridge, &mock, None);
    assert!(digits(&got), "知らせが無くなれば形で：{got}");
    // 欄が替われば、前の知らせは残さない
    first(&mut bridge, &mock, Some(true));
    bridge.forget_context();
    assert!(bridge.symbol_digits());
}

/// 日付になる読みの一覧で、
/// 日付の形は、漢字の候補（昨日・今日・明日…）より上に置かない。答えの1番目がかなのときも同じ
#[test]
fn a_date_never_comes_above_the_word_of_its_reading() {
    for (typed, reading, word, other) in [
        ("kinou", "きのう", "昨日", "機能"),
        ("kyou", "きょう", "今日", "京"),
        ("ashita", "あした", "明日", "朝"),
    ] {
        // 1番目が漢字：漢字、かな、日付の順（前から同じ）
        let (mut bridge, mock) = bridge_with_mock();
        type_str(&mut bridge, typed);
        mock.set_result(reading, &[word, other]);
        bridge.apply_async_result();
        let out = bridge.handle_space();
        let (list, _) = shown(&out.actions).unwrap();
        let date = crate::date_time::candidates(reading, &bridge.comp.date_time_now.unwrap());
        let first_date = list.iter().position(|c| date.contains(c)).unwrap();
        assert_eq!(preedit(&out.actions).as_deref(), Some(word), "{typed}");
        assert!(list.iter().position(|c| c == word).unwrap() < first_date, "{typed} {list:?}");
        // 1番目がかな：前は「かな・日付…・漢字」だった
        let (mut bridge, mock) = bridge_with_mock();
        type_str(&mut bridge, typed);
        mock.set_result(reading, &[reading, word, other]);
        bridge.apply_async_result();
        let out = bridge.handle_space();
        let (list, _) = shown(&out.actions).unwrap();
        let first_date = list.iter().position(|c| date.contains(c)).unwrap();
        assert!(list.iter().position(|c| c == word).unwrap() < first_date, "{typed} {list:?}");
        assert!(date.iter().all(|c| list.contains(c)), "{typed} 日付は消さない");
    }
}

/// 同じ決まり、エンジンの答えが届く前に Space を押したとき：日付の読みは答えを待たずに一覧を開く。
/// 前は「きのう・キノウ・日付…・昨日」で、辞書の語（昨日）が日付の後ろだった
#[test]
fn a_date_listed_before_the_engine_answers_comes_after_the_lexicon_s_word() {
    let table = "昨日\tきのう\t8.0\tnoun\n機能\tきのう\t9.0\tnoun\n";
    let path = std::env::temp_dir().join(format!("rittoku-date-word-{}.lexicon", std::process::id()));
    std::fs::write(&path, crate::lexicon::Lexicon::build(table, None).unwrap()).unwrap();
    let lexicon = crate::config::LexiconCfg { file: Some(path.to_string_lossy().into_owned()) };
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_lexicon(&lexicon);
    type_str(&mut bridge, "kinou");
    let out = bridge.handle_space();
    let (list, _) = shown(&out.actions).unwrap();
    let date = crate::date_time::candidates("きのう", &bridge.comp.date_time_now.unwrap());
    let first_date = list.iter().position(|c| date.contains(c)).unwrap();
    for word in ["昨日", "機能"] {
        assert!(list.iter().position(|c| c == word).unwrap() < first_date, "{word} {list:?}");
    }
    assert!(date.iter().all(|c| list.contains(c)), "日付は消さない");
    // 答えが届いたあとも、漢字が先
    mock.answer_last(&["昨日", "機能", "帰納"]);
    let actions = bridge.apply_async_result();
    let (list, _) = shown(&actions).unwrap();
    let first_date = list.iter().position(|c| date.contains(c)).unwrap();
    assert_eq!(list[0], "昨日", "{list:?}");
    assert!(list.iter().position(|c| c == "機能").unwrap() < first_date, "{list:?}");
    let _ = std::fs::remove_file(&path);
}
/// 下線の「付いた・外れた」を数える：見せた字と確定した字から、
/// 直した下線の区切り・そのままの下線の区切り・下線の外を直したか、を数える
#[test]
fn marks_shown_are_counted_against_what_was_committed() {
    use crate::engine_bridge::rittoku::count_marks;
    let segs = [(0, 2, true), (2, 3, false), (3, 5, false)];
    // そのまま確定：下線はそのまま（正しかったのに付いた）
    assert_eq!(count_marks("今日は晴れ", &segs, "今日は晴れ"), (0, 1, false));
    // 下線の所を直した
    assert_eq!(count_marks("今日は晴れ", &segs, "京は晴れ"), (1, 0, false));
    assert_eq!(count_marks("今日は晴れ", &segs, "教は晴れ"), (1, 0, false));
    // 下線の外を直した（見逃し）
    assert_eq!(count_marks("今日は晴れ", &segs, "今日は腫れ"), (0, 1, true));
    // 両方にまたがって直した
    assert_eq!(count_marks("今日は晴れ", &segs, "京派晴れ"), (1, 0, true));
    // 下線が無い見立て
    let none = [(0, 2, false), (2, 3, false)];
    assert_eq!(count_marks("今日は", &none, "今日は"), (0, 0, false));
    assert_eq!(count_marks("今日は", &none, "京は"), (0, 0, true));
    // 下線が2つ、1つだけ直した
    let two = [(0, 2, true), (2, 3, false), (3, 5, true)];
    assert_eq!(count_marks("今日は晴れ", &two, "今日は腫れ"), (1, 1, false));
    // 後ろに字を足しただけ（足した所に接する区切りを直したと数える）
    assert_eq!(count_marks("今日は晴れ", &two, "今日は晴れだ"), (1, 1, false));
}

/// 同じ数え方、橋を通して：手を止めて下線が付くと見立てを覚え、確定で数えて忘れる
#[test]
fn a_pause_s_marks_are_kept_until_the_commit_counts_them() {
    use crate::engine_bridge::rittoku::count_marks;
    // そのまま確定
    let (mut bridge, _mock) = live_kisha_scored(&[-1.0, -1.5, -9.0]);
    assert!(bridge.shown_marks.is_none());
    bridge.comp.uncertain_due = Some(Instant::now());
    assert_eq!(marks(&bridge.tick()), Some(("記者の記者".to_string(), vec![(3, 5)])));
    let m = bridge.shown_marks.clone().expect("見立てを覚える");
    assert_eq!(m.text, "記者の記者");
    assert_eq!(m.segments.iter().filter(|s| s.2).count(), 1);
    assert_eq!(count_marks(&m.text, &m.segments, "記者の記者"), (0, 1, false));
    assert_eq!(count_marks(&m.text, &m.segments, "記者の汽車"), (1, 0, false));
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["記者の記者"]);
    assert!(bridge.shown_marks.is_none(), "確定で数えて忘れる");
    // 下線の所を Tab で直して確定
    let (mut bridge, _mock) = live_kisha_scored(&[-1.0, -1.5, -9.0]);
    bridge.comp.uncertain_due = Some(Instant::now());
    bridge.tick();
    assert!(bridge.shown_marks.is_some());
    bridge.handle_tab(false);
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["記者の汽車"]);
    assert!(bridge.shown_marks.is_none(), "直して確定しても数えて忘れる");
    // 下線が切なら覚えない
    let (mut bridge, _mock) = live_kisha_scored(&[-1.0, -1.5, -9.0]);
    bridge.cfg.mark_uncertain = false;
    bridge.comp.uncertain_due = Some(Instant::now());
    bridge.tick();
    assert!(bridge.shown_marks.is_none());
}

/// 知らせの中の確定だけ（字・文節の組〔字・読み・選び方〕・番号・つながり）
fn told(mock: &MockClient) -> Vec<(String, Vec<(String, String, &'static str)>, u64, Option<u64>)> {
    mock.state
        .notices
        .borrow()
        .iter()
        .filter_map(|n| match n {
            crate::engine_client::AppNotice::Commit { text, segments, id, follows, .. } => {
                Some((text.clone(), segments.iter().map(|s| (s.surface.clone(), s.reading.clone(), s.picked)).collect(), *id, *follows))
            }
            _ => None,
        })
        .collect()
}

fn retracts(mock: &MockClient) -> Vec<(u64, String)> {
    mock.state
        .notices
        .borrow()
        .iter()
        .filter_map(|n| match n {
            crate::engine_client::AppNotice::Retract { id, left } => Some((*id, left.clone())),
            _ => None,
        })
        .collect()
}

/// アプリ連動の口の案 5.3 の試し1・3：文節ごとの字・読み・選び方を添える。変換を通らない確定には付けない
#[test]
fn a_commit_notice_carries_its_segments() {
    let (mut bridge, mock) = live_kisha_scored(&[-1.0, -1.5, -9.0]);
    bridge.handle_tab(false);
    bridge.handle_enter();
    let t = told(&mock);
    let seg = |s: &str, r: &str, p| (s.to_string(), r.to_string(), p);
    assert_eq!((t[0].0.as_str(), &t[0].1), ("記者の汽車", &vec![seg("記者の", "きしゃの", "first"), seg("汽車", "きしゃ", "candidate")]));
    // 区切らずに候補から選ぶ：1つの組
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の", "笠の"]);
    bridge.apply_async_result();
    bridge.handle_space();
    bridge.handle_down();
    bridge.handle_enter();
    bridge.handle_shifted_alpha('A');
    bridge.handle_shifted_alpha('B');
    bridge.handle_enter();
    let t = told(&mock);
    assert_eq!(t[0].1, vec![seg("笠の", "かさの", "candidate")]);
    assert_eq!((t[1].0.as_str(), t[1].1.len()), ("AB", 0), "変換を通らない確定");
}

/// 試し2：つないだ字か読みが合わない組は付けない
#[test]
fn segments_that_do_not_add_up_are_left_out() {
    use crate::engine_client::NoticeSegment;
    let seg = |s: &str, r: &str| NoticeSegment { surface: s.into(), reading: r.into(), picked: "first" };
    let (mut bridge, mock) = bridge_with_mock();
    bridge.tell_commit_parts("かさの", "傘の", vec![seg("傘", "かさ"), seg("の", "の")]);
    bridge.tell_commit_parts("かさの", "傘の", vec![seg("傘", "かさ")]);
    bridge.tell_commit_parts("かさの", "傘の", vec![seg("傘", "かさの"), seg("の", "")]);
    bridge.tell_commit_parts("かさの", "傘の", vec![seg("傘", "かさ"), seg("が", "の")]);
    assert_eq!(told(&mock).iter().map(|t| t.1.len()).collect::<Vec<_>>(), vec![2, 0, 2, 0]);
}

/// 続けて打った確定だけをつなぐ。番号は確定ごとに違う
#[test]
fn a_commit_follows_the_one_before_until_something_comes_between() {
    let (mut bridge, mock) = bridge_with_mock();
    let commit = |bridge: &mut EngineBridge| {
        type_str(bridge, "kasano");
        mock.set_result("かさの", &["傘の"]);
        bridge.apply_async_result();
        bridge.handle_enter();
    };
    commit(&mut bridge);
    commit(&mut bridge);
    bridge.forget_context(); // キーがアプリへ行った（カーソルの移動・改行など）・欄が替わった
    commit(&mut bridge);
    type_str(&mut bridge, "ka");
    bridge.handle_escape();
    bridge.handle_escape();
    commit(&mut bridge);
    let t = told(&mock);
    assert_eq!(t[0].3, None);
    assert_eq!(t[1].3, Some(t[0].2));
    assert_eq!(t[2].3, None, "間に何かあれば、つながない");
    assert_eq!(t[3].3, None, "取り消したあとも、つながない");
    assert_ne!(t[0].2, t[1].2);
    assert!(t[0].2 < 1 << 53, "JSON の数で正しく書ける");
}

/// 試し4・5・6：確定のすぐあとの Backspace だけを、残った字と一緒に知らせる
#[test]
fn erasing_a_commit_right_after_it_is_told() {
    let (mut bridge, mock) = bridge_with_mock();
    let commit = |bridge: &mut EngineBridge| {
        type_str(bridge, "kasano");
        mock.set_result("かさの", &["傘の"]);
        bridge.apply_async_result();
        bridge.handle_enter();
    };
    // フロントエンドは、カーソルの前の字を確かめてから知らせ、キーをアプリへ通す
    let back = |bridge: &mut EngineBridge| {
        if bridge.committed_before_caret().is_some() {
            bridge.backspace_on_commit();
        }
        bridge.forget_context();
    };
    commit(&mut bridge);
    assert_eq!(bridge.committed_before_caret(), Some("傘の"));
    back(&mut bridge);
    assert_eq!(bridge.committed_before_caret(), Some("傘"));
    back(&mut bridge);
    assert_eq!(bridge.committed_before_caret(), None);
    back(&mut bridge);
    let id = told(&mock)[0].2;
    assert_eq!(retracts(&mock), vec![(id, "傘".to_string()), (id, String::new())]);
    // ほかのキーがアプリへ行ったら追わない
    commit(&mut bridge);
    bridge.forget_context();
    assert_eq!(bridge.committed_before_caret(), None);
    // 打っているあいだ・パスワード欄では追わない
    commit(&mut bridge);
    type_str(&mut bridge, "ka");
    assert_eq!(bridge.committed_before_caret(), None);
    bridge.handle_escape();
    bridge.handle_escape();
    bridge.set_private_field(true);
    assert_eq!(bridge.committed_before_caret(), None);
    assert_eq!(retracts(&mock).len(), 2);
}

/// 語の途中まで消した直後だけ、打ち直しと見る（D0304）。漢字を消した・カーソルが動いた・確定したら見ない
#[test]
fn typing_right_after_erasing_kana_is_a_retype() {
    let (mut bridge, _mock) = bridge_with_mock();
    let erase = |b: &mut EngineBridge, before: &str, n: usize| {
        b.set_app_context(Some(before));
        for _ in 0..n {
            b.passed_edit(true);
            b.forget_context();
        }
        b.after_erase()
    };
    assert!(!bridge.after_erase());
    assert!(erase(&mut bridge, "窓に入れてください", 3), "入れてく｜");
    bridge.passed_edit(false);
    assert!(!bridge.after_erase(), "カーソルが動いた");
    assert!(!erase(&mut bridge, "古い宿に", 2), "語を丸ごと消した");
    assert!(erase(&mut bridge, "古い宿に", 1), "助詞だけ消した");
    bridge.tell_commit("と", "と");
    assert!(!bridge.after_erase(), "確定した");
    // マウスで別の所へ動いた（知らせは来ない）：打ち始めに読んだ字で分かる
    assert!(erase(&mut bridge, "窓に入れてください", 3));
    bridge.set_app_context(Some("窓に入れてく"));
    assert!(bridge.after_erase(), "同じ所");
    bridge.set_app_context(Some("別の所で"));
    assert!(!bridge.after_erase(), "別の所");
    // 別の所で確定したあと、マウスで動いてから消した：消し始めに読んだ字で見る
    bridge.set_app_context(Some("前の所の字"));
    assert!(bridge.wants_erase_text());
    bridge.set_erase_text(Some("窓に入れてください".into()));
    for _ in 0..3 {
        bridge.passed_edit(true);
        bridge.forget_context();
        assert!(!bridge.wants_erase_text(), "押し続けているあいだは読み直さない");
    }
    bridge.set_app_context(Some("窓に入れてく"));
    assert!(bridge.after_erase(), "消した所");
    bridge.backspace_eaten();
    assert!(bridge.after_erase() && bridge.wants_erase_text(), "括弧の対を消したら読み直す");
    bridge.end_erase();
    // 矢印で動いて（前の字を忘れて）から消した：読めた字で、漢字を消したと分かる
    bridge.passed_edit(false);
    bridge.forget_context();
    bridge.set_erase_text(Some("古い宿".into()));
    bridge.passed_edit(true);
    assert!(!bridge.after_erase(), "漢字を消した");
    assert!(erase(&mut bridge, "窓に入れてください", 3));
    bridge.discard();
    assert!(!bridge.after_erase(), "アプリが変換を終わらせた");
    bridge.forget_context();
    bridge.passed_edit(true);
    assert!(bridge.after_erase(), "前の字が分からないときは、打ち直しと見る");
    bridge.set_private_field(true);
    bridge.passed_edit(true);
    assert!(!bridge.after_erase(), "パスワード欄");
}

/// 字を見せないアプリ（LINE など）で消した分は、数だけを知らせる。前の字を確かめて `retract` で知らせた分は重ねない
#[test]
fn what_an_unreadable_app_erased_is_told_by_count() {
    use crate::engine_client::AppNotice;
    let (mut bridge, mock) = bridge_with_mock();
    let erased = |mock: &MockClient| {
        mock.state.notices.borrow().iter().filter_map(|n| if let AppNotice::Erased { chars } = n { Some(*chars) } else { None }).collect::<Vec<_>>()
    };
    bridge.passed_edit(true);
    assert!(erased(&mock).is_empty(), "確定した字が無ければ知らせない");
    bridge.tell_commit("かさの", "傘の");
    for _ in 0..3 {
        bridge.passed_edit(true);
        bridge.forget_context();
    }
    assert_eq!(erased(&mock), vec![Some(1), Some(1)], "確定した字の数まで");
    bridge.tell_commit("かさの", "傘の");
    bridge.passed_edit(false);
    bridge.passed_edit(true);
    assert_eq!(erased(&mock)[2..], [None], "カーソルが動いたら、そのあとは知らせない");
    // 前の字を読めるアプリ
    bridge.tell_commit("かさの", "傘の");
    bridge.backspace_on_commit();
    bridge.passed_edit(true);
    assert_eq!((retracts(&mock).len(), erased(&mock).len()), (1, 3), "重ねない");
    bridge.forget_context();
    bridge.passed_edit(true);
    assert_eq!(erased(&mock).len(), 4);
    // OnKeyDown だけのアプリでは、知らせを控えている。キーを通すときに出す
    bridge.tell_commit("かさの", "傘の");
    bridge.set_hold_notices(true);
    bridge.passed_edit(true);
    assert_eq!(erased(&mock).len(), 5);
    bridge.set_private_field(true);
    bridge.passed_edit(true);
    assert_eq!(erased(&mock).len(), 5, "パスワード欄");
}

/// 絵文字など、いくつかの字で1つに見える字で終わるときは、何字消えるか分からないので知らせない
#[test]
fn erasing_an_emoji_is_not_guessed() {
    let (mut bridge, mock) = bridge_with_mock();
    bridge.tell_commit("ほん", "本📚\u{FE0F}");
    bridge.backspace_on_commit();
    assert!(retracts(&mock).is_empty());
    assert_eq!(bridge.committed_before_caret(), None);
}

/// IME-F-05：知らせは、字が本文に入ってから出す。入れられなかったら捨てる
#[test]
fn held_notices_go_once_the_text_has_landed() {
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_hold_notices(true);
    bridge.tell_commit("かさ", "傘");
    assert!(told(&mock).is_empty(), "本文に入るまで出さない");
    bridge.flush_notices(true);
    assert_eq!(told(&mock).len(), 1);
    bridge.tell_commit("かさ", "笠");
    bridge.flush_notices(false);
    bridge.flush_notices(true);
    assert_eq!(told(&mock).len(), 1, "入らなかった字は知らせない");
    assert_eq!(bridge.committed_before_caret(), None);
}

/// 元の 4187cd5（取り込み）：候補を選んでいる途中・F6〜F10 の形を見せている途中に字のキーを押すと、いまのを確定して次を打ち始める。
/// その確定も、Enter の確定と同じく確定の知らせ（アプリ連動の口）に乗る
#[test]
fn a_commit_by_the_next_key_is_told_as_any_commit() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kisha");
    mock.set_result("きしゃ", &["記者", "汽車"]);
    bridge.apply_async_result();
    bridge.handle_space();
    bridge.handle_down();
    bridge.handle_char('n');
    let t = told(&mock);
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0].0, "汽車");
    assert_eq!(t[0].1, vec![("汽車".to_string(), "きしゃ".to_string(), "candidate")]);
    // F7 のカタカナを見せている途中の数字のキー
    bridge.handle_enter();
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の"]);
    bridge.apply_async_result();
    bridge.handle_convert_to(Form::Katakana);
    bridge.handle_char('5');
    let t = told(&mock);
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0].0, "カサノ");
}

/// 本物の重みの英日混在のブリッジ（英単語かどうかは、試しの小さい重みでは分からない）
fn real_mixed_bridge() -> EngineBridge {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let (mut bridge, _mock) = bridge_with_mock();
    bridge.set_mixed(Some(model), &crate::config::default_symbol_map(), crate::mixed::Casing::default());
    bridge
}

/// 閉じカッコのキーは、まだ閉じていないいちばん内側の開きカッコに合わせる
#[test]
fn the_closing_key_matches_the_open_bracket() {
    for mixed in [false, true] {
        let entered = |app: Option<&str>, typed: &str| {
            let mut bridge = if mixed { real_mixed_bridge() } else { bridge_with_mock().0 };
            bridge.set_app_context(app);
            for c in typed.chars() {
                match c {
                    '[' => bridge.handle_punctuation("「"),
                    ']' => bridge.handle_punctuation("」"),
                    '(' => bridge.handle_punctuation("（"),
                    c => bridge.handle_char(c),
                };
            }
            bridge.handle_enter().actions.iter().filter_map(|a| match a { Action::Commit { text } => Some(text.clone()), _ => None }).collect::<String>()
        };
        let cases: &[(Option<&str>, &str, &str)] = &[
            (Some("彼は『"), "]", "』"),
            (Some("彼は『"), "kasa]", "かさ』"),
            (Some("彼は『"), "kan]", "かん』"),
            (Some("彼は『"), "kasa]no", "かさ』の"),
            (Some("（注"), "]", "）"),
            (Some("【題"), "kasa]", "かさ】"),
            (Some("「今日は『"), "kasa]]", "かさ』」"),
            (Some("「今日は『題』"), "]", "」"),
            // 変換中の字の中の開きカッコ
            (Some("今日は"), "(kasa]", "（かさ）"),
            (Some("『"), "[kasa]]", "「かさ」』"),
            // 前に開きカッコが無い・アプリが前の字を見せない
            (Some("今日は"), "kasa]", "かさ」"),
            (Some(""), "]", "」"),
            (None, "kasa]", "かさ」"),
        ];
        for (app, typed, want) in cases {
            assert_eq!(entered(*app, typed), *want, "mixed={mixed} {app:?} {typed}");
        }
    }
    // 英語のあとでも、英字は英字のまま
    let mut bridge = real_mixed_bridge();
    bridge.set_app_context(Some("名前は『"));
    "GitHub".chars().for_each(|c| { if c.is_ascii_uppercase() { bridge.handle_shifted_alpha(c); } else { bridge.handle_char(c); } });
    let out = bridge.handle_punctuation("」");
    assert_eq!(out.actions, [preedit_action("GitHub』")]);
    // 前に確定した『 を、アプリが見せなくなったら使わない
    let mut bridge = bridge_with_mock().0;
    bridge.set_app_context(Some("彼は『"));
    type_str(&mut bridge, "kasa");
    bridge.handle_enter();
    bridge.set_app_context(None);
    assert_eq!(bridge.handle_punctuation("」").actions, [preedit_action("」")]);
}

/// z のあとの「.」で「……」、「-」で「――」（作者が操作手順を減らす案から選んだ）
#[test]
fn z_and_a_symbol_type_an_ellipsis_or_a_dash() {
    for mixed in [false, true] {
        let entered = |typed: &str| {
            let mut bridge = if mixed { real_mixed_bridge() } else { bridge_with_mock().0 };
            type_str(&mut bridge, typed);
            commits(&bridge.handle_enter().actions).concat()
        };
        for (typed, want) in [
            ("z.", "……"),
            ("z-", "――"),
            ("karez.", "かれ……"),
            ("karez-", "かれ――"),
            ("honz.", "ほん……"),
            ("honnz-", "ほん――"),
            ("z.z.", "…………"),
            ("z-soudesu", "――そうです"),
            ("soudesu.z.", "そうです。……"),
            // 言いよどみ（oz・kaz・demo と同じ綴り）
            ("oz.", "お……"),
            ("kaz.", "か……"),
            ("arez.", "あれ……"),
            ("sorez-", "それ――"),
            ("bakanaz.", "ばかな……"),
        ] {
            assert_eq!(entered(typed), want, "{typed}（混在 {mixed}）");
        }
        // z で始まるふつうの打ち方と、矢印は替えない
        for (typed, want) in [
            ("za", "ざ"),
            ("kazu", "かず"),
            ("zya", "じゃ"),
            ("ze-", "ぜー"),
            ("kaze-", "かぜー"),
            ("kaze.", "かぜ。"),
            ("za-za-", "ざーざー"),
            ("zhzjzkzl", "←↓↑→"),
            ("zzl", "っ→"),
        ] {
            assert_eq!(entered(typed), want, "{typed}（混在 {mixed}）");
        }
    }
}

/// 英日混在：英単語のあとの日本語でも効く
#[test]
fn an_ellipsis_comes_after_japanese_that_follows_english() {
    let mut bridge = real_mixed_bridge();
    type_str(&mut bridge, "Googledez.");
    assert_eq!(commits(&bridge.handle_enter().actions).concat(), "Googleで……");
}

/// 英単語の終わりの z では替えない（英日混在）
#[test]
fn an_english_word_ending_in_z_keeps_its_symbol() {
    for word in ["quiz", "jazz", "blitz", "waltz", "topaz", "buzz", "pizzazz", "Fritz", "Leibniz", "korewaquiz", "GHz"] {
        for sym in ['.', '-'] {
            let mut bridge = real_mixed_bridge();
            type_str(&mut bridge, word);
            bridge.handle_char(sym);
            let got = commits(&bridge.handle_enter().actions).concat();
            assert!(!got.contains(['…', '―']), "{word}{sym} → {got}");
        }
    }
}

/// 英数のモード・z を消したあと・カーソルを動かしたあとは、今までどおり
#[test]
fn only_a_z_being_typed_makes_the_symbol() {
    let (mut bridge, _mock) = bridge_with_mock();
    type_str(&mut bridge, "karez");
    bridge.handle_backspace();
    bridge.handle_punctuation("。");
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["かれ。"]);
    // カーソルが z の前にある
    type_str(&mut bridge, "karez");
    bridge.handle_move_cursor(-1);
    bridge.handle_punctuation("。");
    assert!(!commits(&bridge.handle_enter().actions).concat().contains('…'));
    // Backspace は1字ずつ消す
    type_str(&mut bridge, "karez.");
    bridge.handle_backspace();
    assert_eq!(commits(&bridge.handle_enter().actions), vec!["かれ…"]);
}

/// 「…」は3字の「...」に直さずにエンジンへ送る。ほかの記号は元と同じ NFKC
#[test]
fn an_ellipsis_goes_to_the_engine_as_typed() {
    use crate::postprocess::engine_nfkc;
    assert_eq!(engine_nfkc("それは……ほんとう！（％）"), "それは……ほんとう!(%)");
    assert_eq!(engine_nfkc("…"), "…");
    assert_eq!(engine_nfkc("ｶﾞ１"), "ガ1");
}

/// 作者「「を入力してenterを押したら、カッコが閉じられて改行されました」：縦書きの原稿エディターは、アプリの答えが
/// 横書きなので、確定のあとに ←（縦書きでは次の行。文書の末尾では統合が改行を足す）を送っていた。
/// 改行の Enter がアプリへ流れると向きの知らせは消え（forget_context）、「 の1字ではエンジンの答えも来ないので、前の知らせで決める
#[test]
fn the_pair_arrows_follow_the_engines_word_after_a_line_break() {
    let (mut bridge, mock) = bridge_with_mock();
    let answer = |bridge: &mut EngineBridge, mock: &MockClient, told: Option<bool>| {
        type_str(bridge, "kinou");
        let (req_id, _, reading) = mock.state.dispatched.borrow().last().cloned().unwrap();
        *mock.state.next.borrow_mut() =
            Some(EngineResult { req_id, reading, candidates: vec!["昨日".into()], vertical: told, ..Default::default() });
        bridge.apply_async_result();
        bridge.handle_enter();
        bridge.forget_context(); // 改行の Enter がアプリへ
    };
    let open = |bridge: &mut EngineBridge| {
        bridge.handle_punctuation("「");
        assert!(bridge.is_active());
        bridge.handle_enter();
        assert!(!bridge.is_active());
    };
    // 知らせがまだ無ければ、アプリの答え
    for app in [None, Some(false), Some(true)] {
        assert_eq!(bridge.arrow_vertical(app, None), app);
    }
    answer(&mut bridge, &mock, Some(true));
    open(&mut bridge);
    assert_eq!(bridge.arrow_vertical(Some(false), None), Some(true), "縦書きと知らされた。アプリの答えは横書き");
    assert_eq!(bridge.arrow_vertical(None, None), Some(true));
    // 縦書きの原稿を前に出したまま、横書きの欄（チャットの入力欄など）で打つ：欄の形を先に使う
    assert_eq!(bridge.arrow_vertical(Some(false), Some(false)), Some(false));
    // 横書きに替えた・知らせが無くなった
    answer(&mut bridge, &mock, Some(false));
    open(&mut bridge);
    assert_eq!(bridge.arrow_vertical(Some(false), None), Some(false));
    assert_eq!(bridge.arrow_vertical(Some(true), None), Some(true), "アプリが縦書きと答えたら縦書き");
    // 前の横書きの知らせが残ったまま、縦書きの原稿へ移った
    assert_eq!(bridge.arrow_vertical(Some(false), Some(true)), Some(true));
    answer(&mut bridge, &mock, Some(true));
    answer(&mut bridge, &mock, None);
    open(&mut bridge);
    assert_eq!(bridge.arrow_vertical(Some(false), None), Some(false), "知らせが無くなれば、アプリの答え");
}

/// 縦書きの欄ではカーソルの形が幅0で返り、向きが決まらない（2回目のレビュー）。起動してすぐ「→ Enter → 」 の手前で Enter でも、
/// 「 の確定で測れた字の形で決める
#[test]
fn stepping_out_uses_the_last_vertical_pair_shape() {
    let (mut bridge, _mock) = bridge_with_mock();
    assert_eq!(bridge.step_out_vertical(Some(false), None), Some(false), "何も分からなければアプリの答え");
    bridge.note_pair_shape(Some(true));
    bridge.forget_context();
    assert_eq!(bridge.step_out_vertical(Some(false), None), Some(true));
    bridge.note_pair_shape(None);
    assert_eq!(bridge.step_out_vertical(Some(false), None), Some(true), "測れなかった回では消さない");
    // 横書きの欄へ移った：カーソルの形（行の高さ）で決まる
    assert_eq!(bridge.step_out_vertical(Some(false), Some(false)), Some(false));
    // 横だった覚えは、エンジンの知らせより先に使わない
    bridge.note_pair_shape(Some(false));
    bridge.ctx.last_told_vertical = Some(true);
    assert_eq!(bridge.step_out_vertical(Some(false), None), Some(true));
}

/// 「n」を打って Backspace で消したあとの Enter は、頼んでいない変換を待たない（元の 402cddc6。1秒止まっていた）
#[test]
fn enter_waits_for_no_conversion_that_was_not_asked_for() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の", "笠の"]);
    bridge.apply_async_result();
    type_str(&mut bridge, "n");
    mock.set_result("かさのん", &["傘のん"]);
    bridge.apply_async_result();
    bridge.handle_backspace();
    assert_eq!(bridge.handle_enter().actions, vec![Action::Commit { text: "傘の".into() }]);
    assert_eq!(mock.state.waits.get(), 0);
    // 頼んだ変換が途中のときは、今までどおり待つ
    type_str(&mut bridge, "kasano");
    bridge.handle_enter();
    assert_eq!(mock.state.waits.get(), 1);
}

/// 答えないエンジンを待つのは1回だけ。答えが来たら、また待つ（元の 21d7d9d3）
#[test]
fn an_engine_that_left_one_enter_waiting_is_not_waited_for_until_it_answers() {
    let (mut bridge, mock) = bridge_with_mock();
    for _ in 0..3 {
        type_str(&mut bridge, "kasano");
        assert_eq!(bridge.handle_enter().actions, vec![Action::Commit { text: "かさの".into() }]);
    }
    assert_eq!(mock.state.waits.get(), 1);
    type_str(&mut bridge, "kasano");
    mock.set_result("かさの", &["傘の", "笠の"]);
    bridge.apply_async_result();
    bridge.handle_enter();
    type_str(&mut bridge, "kasano");
    bridge.handle_enter();
    assert_eq!(mock.state.waits.get(), 2);
}

/// 待たなくなっていても、もう届いている答えは受け取って、変換した形で確定する
#[test]
fn an_answer_already_in_is_taken_though_the_engine_is_not_waited_for() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasano");
    bridge.handle_enter();
    assert_eq!(mock.state.waits.get(), 1);
    mock.state.answers.borrow_mut().insert("かさの".into(), vec!["傘の".into()]);
    type_str(&mut bridge, "kasano");
    assert_eq!(bridge.handle_enter().actions, vec![Action::Commit { text: "傘の".into() }]);
    assert_eq!(mock.state.waits.get(), 1);
}

/// ［無変換］：見えているとおりに確定する（D0132・D0139）。Enter は今のまま（D0140）
#[test]
fn the_nonconvert_key_commits_what_is_shown() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let run = |before: Option<&str>, keys: &str, enter: bool| {
        let (mut bridge, _mock) = bridge_with_mock();
        bridge.set_mixed(Some(model.clone()), &crate::config::default_symbol_map(), crate::mixed::Casing::default());
        bridge.cfg.live_conversion = true;
        bridge.set_app_context(before);
        for c in keys.chars() {
            if c.is_ascii_uppercase() { bridge.handle_shifted_alpha(c) } else { bridge.handle_char(c) };
        }
        let shown = bridge.live_preedit();
        assert!(bridge.would_consume(&KeyKind::CommitShown));
        let out = if enter { bridge.handle_enter() } else { bridge.handle_commit_shown() };
        assert!(out.consumed && !bridge.is_active(), "1回で確定して終わる");
        assert_eq!(bridge.input_mode(), InputMode::Hiragana, "入力モードは変えない");
        (shown, commits(&out.actions).concat())
    };
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(run(Some(""), "note", false), s("note", "note"));
    assert_eq!(run(None, "note", false), s("note", "note"), "前の字を読めない欄");
    assert_eq!(run(Some(""), "note", true), s("note", "のて"), "Enter は今のまま");
    assert_eq!(run(Some("彼は"), "note", false), s("のて", "のて"), "のて と見えていれば のて");
    assert_eq!(run(Some(""), "Note", false), s("Note", "Note"), "大文字は大文字のまま");
    assert_eq!(run(Some(""), "kekkon", false), s("けっこn", "けっこん"), "終わりの n は ん");
    // どんな字でも、見えている字と同じ（終わりの n だけは ん）
    for before in [None, Some(""), Some("　"), Some("彼は"), Some("「"), Some("リリース "), Some("明日")] {
        for keys in ["note", "Note", "memo", "test", "mode", "made", "ok", "iphone", "genndaibunnmeiok", "kyouhaok", "kan", "k", "openn", "open", "pen", "admin", "watashi", "tte", "windows"] {
            let (shown, got) = run(before, keys, false);
            // 英字の語（open など）の終わりの n は n のまま
            let as_read = shown.strip_suffix('n').filter(|s| !s.ends_with(|c: char| c.is_ascii_alphabetic())).map_or(shown.clone(), |s| format!("{s}ん"));
            assert!(got == shown || got == as_read, "前 {before:?} {keys}：表示「{shown}」→「{got}」");
        }
    }
}

/// 裏で変換の答えが届いていても、画面にまだ出していない字は入れない（レビュー：「今日はn」で「共犯」、「明日え」で「明日絵」が入った）
#[test]
fn the_nonconvert_key_commits_no_conversion_that_is_not_shown_yet() {
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kyouha");
    mock.set_result("きょうは", &["今日は"]);
    bridge.apply_async_result();
    type_str(&mut bridge, "n");
    mock.set_result("きょうはん", &["共犯"]);
    bridge.apply_async_result();
    assert_eq!(bridge.live_preedit(), "今日はn");
    assert_eq!(commits(&bridge.handle_commit_shown().actions), ["今日はん"]);
    let (mut bridge, _) = live_ashitae(&[-0.1, -4.0, -5.0]);
    assert_eq!(bridge.live_preedit(), "明日え");
    assert_eq!(commits(&bridge.handle_commit_shown().actions), ["明日え"]);
    // 見えている変換は、そのまま入る（学習もふつうどおり）
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kyouha");
    mock.set_result("きょうは", &["今日は"]);
    bridge.apply_async_result();
    assert_eq!(commits(&bridge.handle_commit_shown().actions), ["今日は"]);
    assert!(told(&mock)[0].1.iter().any(|(_, reading, _)| !reading.is_empty()));
}

/// 変換を通らない［無変換］の確定は、読みなしで知らせる（学習・予測に「のて → note」を入れない）。候補を選んでいれば、その候補
#[test]
fn the_nonconvert_key_learns_nothing_from_letters_and_takes_the_candidate_chosen() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let (mut bridge, mock) = bridge_with_mock();
    bridge.set_mixed(Some(std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap())), &crate::config::default_symbol_map(), crate::mixed::Casing::default());
    bridge.set_app_context(Some(""));
    type_str(&mut bridge, "note");
    assert_eq!(commits(&bridge.handle_commit_shown().actions), ["note"]);
    let t = told(&mock);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].0, "note");
    assert!(t[0].1.iter().all(|(_, reading, _)| reading.is_empty()), "{t:?}");
    let (mut bridge, mock) = bridge_with_mock();
    type_str(&mut bridge, "kasa");
    mock.set_result("かさ", &["傘", "笠"]);
    bridge.apply_async_result();
    bridge.handle_space();
    bridge.handle_down();
    let Phase::Converting { candidates, selected, .. } = &bridge.phase else { panic!("変換中") };
    let shown = candidates[*selected].clone();
    let out = bridge.handle_commit_shown();
    assert_eq!(commits(&out.actions), [shown]);
    assert!(out.actions.contains(&Action::HideCandidates));
    // 何も打っていなければ取らない（直前の確定の選び直しか、アプリへ）
    assert!(!bridge.would_consume(&KeyKind::CommitShown));
    // 再変換の途中も、選んでいる候補で確定する（フォーカスが外れたときのように、元の字へは戻さない）
    let out = bridge.start_reconversion("笠", None).expect("再変換に入る");
    assert!(out.consumed);
    let out = bridge.handle_commit_shown();
    assert!(out.consumed && !bridge.is_active() && commits(&out.actions).len() == 1, "{:?}", out.actions);
}

/// 英単語と言い切れる打ち方（D0160）：見える字も Enter も英字のまま。Space は空白を打たずに、カタカナとかなを選べる一覧
#[test]
fn a_clear_english_word_is_committed_in_letters_and_space_lists_its_katakana_and_kana() {
    let table = "の\tの\t3.0\tpart\nて\tて\t3.0\tpart\nを\tを\t3.0\tpart\nこの\tこの\t5.0\tpart\nまで\tまで\t6.0\tpart\n野手\tのて\t19.0\tnoun\n";
    let path = std::env::temp_dir().join(format!("rittoku-clear-space-{}.lexicon", std::process::id()));
    std::fs::write(&path, crate::lexicon::Lexicon::build(table, None).unwrap()).unwrap();
    let lexicon = crate::config::LexiconCfg { file: Some(path.to_string_lossy().into_owned()) };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let bridge = |before: &str| {
        let (mut b, mock) = bridge_with_mock();
        b.set_mixed(Some(model.clone()), &crate::config::default_symbol_map(), crate::mixed::Casing::default());
        b.set_lexicon(&lexicon);
        b.set_app_context(Some(before));
        (b, mock)
    };
    for before in ["", "彼は", "歩いた。", "　", "「"] {
        for (keys, list) in [("note", ["note", "ノート", "のて"]), ("kononote", ["このnote", "このノート", "こののて"])] {
            let (mut b, _mock) = bridge(before);
            type_str(&mut b, keys);
            assert_eq!(b.live_preedit(), list[0], "{before:?}");
            assert_eq!(commits(&b.handle_enter().actions), [list[0]], "{before:?}");
            type_str(&mut b, keys);
            assert_eq!(commits(&b.handle_commit_shown().actions), [list[0]], "［無変換］も同じ {before:?}");
            b.set_app_context(Some(before));
            type_str(&mut b, keys);
            assert_eq!(shown(&b.handle_space().actions).unwrap().0, list, "{before:?}");
            b.handle_space();
            assert_eq!(commits(&b.handle_enter().actions), [list[1]], "{before:?}");
        }
    }
    // 英文の途中では、今までどおり空白を打つ
    let (mut b, _mock) = bridge("This is a ");
    type_str(&mut b, "note");
    assert_eq!(preedit(&b.handle_space().actions).as_deref(), Some("note "));
    // 助詞が続くときは、エンジンの一覧の英字の形の次に、カタカナの形
    let (mut b, mock) = bridge("彼は");
    type_str(&mut b, "notewo");
    mock.set_result("noteを", &["noteを", "の手を"]);
    b.apply_async_result();
    assert_eq!(shown(&b.handle_space().actions).unwrap().0[..2], ["noteを", "ノートを"]);
    drop(b);
    let _ = std::fs::remove_file(&path);
}

/// 分けて打った語をつないでエンジンに知らせる（D0246）。かなの混ざる語・離れた所・数字のあとはつながない
#[test]
fn words_typed_in_pieces_are_told_to_the_engine_as_one() {
    let dir = std::env::temp_dir().join(format!("rittoku-joined-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (mut b, _mock) = bridge_with_mock();
    b.set_learning(Some(Learning::at(dir.join("learning.jsonl"), &crate::config::LearningCfg::default())));
    let put = |b: &mut EngineBridge, r: &str, s: &str| {
        b.record_commit(r, s, vec![]);
        b.append_context(s);
    };
    put(&mut b, "くも", "雲");
    put(&mut b, "ほ", "歩");
    put(&mut b, "じゅつ", "術");
    put(&mut b, "の", "の");
    put(&mut b, "かさ", "傘");
    b.forget_context();
    put(&mut b, "うえ", "上");
    b.forget_context();
    b.append_context("3");
    put(&mut b, "かい", "回");
    put(&mut b, "め", "目");
    let told: Vec<String> = std::fs::read_to_string(dir.join("learning.jsonl")).unwrap().lines().map(|l| {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        assert_eq!(v["for_engine"]["once"], true);
        format!("{} {}", v["for_engine"]["reading"].as_str().unwrap(), v["for_engine"]["text"].as_str().unwrap())
    }).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(told, ["くもほ 雲歩", "ほじゅつ 歩術", "くもほじゅつ 雲歩術"]);
}

/// 打ち間違いを消して打ち直したら、直したあとの字だけを知らせる。改行の向こう・合い言葉を告げる語のあとはつながない（見直しの指摘）
#[test]
fn only_what_stays_in_the_text_is_joined() {
    let dir = std::env::temp_dir().join(format!("rittoku-joined-stays-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("learning.jsonl");
    let (mut b, _mock) = bridge_with_mock();
    b.set_learning(Some(Learning::at(path.clone(), &crate::config::LearningCfg::default())));
    // `before`：打ち始めにアプリが見せる、カーソルの前の字
    let mut typed = |before: &str, r: &str, s: &str| {
        b.set_app_context(Some(before));
        b.record_commit(r, s, vec![]);
        b.append_context(s);
        b.forget_context();
        let told = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        told.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["for_engine"]["text"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let none: [&str; 0] = [];
    assert_eq!(typed("彼は", "くも", "雲"), none);
    assert_eq!(typed("彼は雲", "ほ", "補"), none);
    assert_eq!(typed("彼は雲", "ほ", "歩"), none, "「補」は消した");
    assert_eq!(typed("彼は雲歩", "を", "を"), ["雲歩"]);
    // 改行の向こうとはつながない。改行の前の並びは知らせる
    assert_eq!(typed("名前\n", "くも", "雲"), none);
    assert_eq!(typed("名前\n雲\n", "ほ", "歩"), none);
    assert_eq!(typed("名前\n雲\n歩", "じゅつ", "術"), none);
    assert_eq!(typed("名前\n雲\n歩術\n", "くも", "雲"), ["歩術"]);
    // 秘密の字
    assert_eq!(typed("パスワードは", "くも", "雲"), none);
    assert_eq!(typed("パスワードは雲", "ほ", "歩"), none);
    assert_eq!(typed("パスワードは雲歩", "を", "を"), none);
    assert_eq!(typed("その", "あんしょう", "暗証"), none);
    assert_eq!(typed("その暗証", "ばんごう", "番号"), none);
    assert_eq!(typed("その暗証番号", "を", "を"), none);
    // 字を見せないアプリ：続けて打てば知らせ、キーがアプリへ行ったら知らせない
    for key_went_to_app in [false, true] {
        for (r, s) in [("くも", "雲"), ("ほ", "歩")] {
            b.set_app_context(None);
            b.record_commit(r, s, vec![]);
            b.append_context(s);
        }
        if key_went_to_app {
            b.forget_context();
        }
        b.set_app_context(None);
        assert_eq!(std::fs::read_to_string(&path).is_ok_and(|t| t.contains("雲歩")), !key_went_to_app);
        let _ = std::fs::remove_file(&path);
        b.forget_context();
        b.record_commit("を", "を", vec![]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 「〜もの」＋「の手」は、英単語の note にしない（レビューの指摘）
#[test]
fn a_hand_of_a_beast_is_not_a_note() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
    let model = crate::mixed::MixedModel::load(&dir).unwrap();
    let path = std::env::temp_dir().join(format!("rittoku-beast-{}.lexicon", std::process::id()));
    std::fs::write(&path, crate::lexicon::Lexicon::build("の\tの\t3.0\tpart\nて\tて\t3.0\tpart\n", None).unwrap()).unwrap();
    let lexicon = crate::lexicon::Lexicon::open(&path).unwrap();
    let clear = |typed: &str| model.clear_english(&typed.chars().collect::<Vec<_>>(), true, &lexicon).is_some();
    for typed in ["kemononote", "bakemononotega", "kimononotewo"] {
        assert!(!clear(typed), "{typed}");
    }
    for typed in ["kononote", "kodomononote", "watashinonotewo"] {
        assert!(clear(typed), "{typed}");
    }
    let _ = std::fs::remove_file(&path);
}

/// 日本語のあとで打った英単語が、崩れた日本語（まいlで・jそんが）にならず英字のまま入る（D0209）。日本語の打ち間違いは英字にしない
#[test]
fn an_english_word_after_japanese_is_not_broken_into_kana() {
    for before in ["彼は", "「", "今日の"] {
        for (keys, want) in [("mailde", "mailで"), ("jsonga", "JSONが"), ("macwo", "macを"), ("dragonni", "dragonに"), ("kakuninngsuru", "かくにんgする")] {
            let mut b = real_mixed_bridge();
            b.set_app_context(Some(before));
            type_str(&mut b, keys);
            assert_eq!(commits(&b.handle_enter().actions), [want], "{before} {keys}");
        }
    }
}

/// 英単語の混ぜ打ちの洗い出し（D0209「英単語が苦手な感じですね」）：打つ並びを1行ずつ読み、見える字と Enter で入る字を書く。
/// `EIGO_IN`＝打つ並び（前の字<TAB>キー）・`EIGO_OUT`＝書く先・`EIGO_LEX`＝読み辞書・`EIGO_MIXED`＝見分けの重み（配る重みは試しの重みと違う）。dev の が流す
#[test]
#[ignore]
fn english_words_typed_in_japanese() {
    let var = |k: &str| std::env::var(k).unwrap();
    let lexicon = crate::config::LexiconCfg { file: Some(var("EIGO_LEX")) };
    let dir = std::env::var_os("EIGO_MIXED").map_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed"), std::path::PathBuf::from);
    let model = std::sync::Arc::new(crate::mixed::MixedModel::load(&dir).unwrap());
    let (mut b, _mock) = bridge_with_mock();
    b.set_mixed(Some(model), &crate::config::default_symbol_map(), crate::mixed::Casing::default());
    b.set_lexicon(&lexicon);
    let mut out = String::new();
    for line in std::fs::read_to_string(var("EIGO_IN")).unwrap().lines() {
        let (before, keys) = line.split_once('\t').unwrap();
        b.set_app_context(Some(before));
        type_str(&mut b, keys);
        let live = b.live_preedit();
        let entered = commits(&b.handle_enter().actions).concat();
        out += &format!("{before}\t{keys}\t{live}\t{entered}\n");
    }
    std::fs::write(var("EIGO_OUT"), out).unwrap();
}
