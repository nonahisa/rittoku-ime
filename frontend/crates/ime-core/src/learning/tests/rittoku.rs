// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

// Store 版のアプリ（crate::shared_file）

#[test]
fn a_store_app_does_not_compact_the_log() {
    let t = TempFile::new("packaged-compact");
    std::fs::create_dir_all(t.0.parent().unwrap()).unwrap();
    std::fs::write(&t.0, long_log()).unwrap();
    let before = Learning::load(t.0.clone(), &cfg());
    // 元の 1714792 で学習は最初に要るとき（sync）に読み、詰め直すようになった。読むところまで Store 版の中で
    let l = crate::shared_file::as_packaged(true, || {
        let mut l = Learning::at(t.0.clone(), &cfg());
        l.len();
        l
    });
    assert_eq!(std::fs::read_to_string(&t.0).unwrap(), long_log());
    assert_eq!(in_effect(&l), in_effect(&before));
}

#[test]
fn a_store_apps_copy_is_merged_once_without_counting_twice() {
    let t = TempFile::new("absorb");
    let dir = t.0.parent().unwrap();
    std::fs::create_dir_all(dir).unwrap();
    let shared = line("かみをきる", "紙を切る", "髪を切る");
    // the real log: the shared choice once
    std::fs::write(&t.0, &shared).unwrap();
    // the app's copy began as the real log, then had its own choices
    let copy = dir.join("copy").join("learning.jsonl");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(
        &copy,
        [shared.clone(), shared.clone(), line("きしゃがくる", "記者が来る", "汽車が来る")].concat(),
    )
    .unwrap();
    let mut l = Learning::at(t.0.clone(), &cfg());
    assert_eq!(l.absorb(&copy, &cfg()).unwrap(), Some(2));
    let mut want = Learning::load(copy.with_file_name("x"), &cfg());
    for r in [shared.clone(), shared.clone(), line("きしゃがくる", "記者が来る", "汽車が来る")] {
        want.apply(serde_json::from_str(r.trim()).unwrap());
    }
    assert_eq!(in_effect(&l), in_effect(&want));
    // read again from the file, the same
    assert_eq!(in_effect(&Learning::load(t.0.clone(), &cfg())), in_effect(&want));
    // the copy is renamed, not left to be merged again
    assert!(!copy.exists());
    let left: Vec<String> = std::fs::read_dir(copy.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.len() == 1 && left[0].starts_with("learning.jsonl.merged-"), "{left:?}");
    assert_eq!(l.absorb(&copy, &cfg()).unwrap(), None);
    let cands = list(&["汽車が来る", "記者が来る"]);
    assert_eq!(l.rerank("きしゃがくる", cands)[0], "記者が来る");
}

/// 合わせる途中で失敗した写しは、名前を戻して、次に拾う
#[test]
fn a_copy_that_could_not_be_merged_is_found_again() {
    let t = TempFile::new("absorb-again");
    let dir = t.0.parent().unwrap();
    std::fs::create_dir_all(dir.join("pkg")).unwrap();
    let copy = dir.join("pkg").join("learning.jsonl");
    std::fs::write(&copy, line("きしゃがくる", "記者が来る", "汽車が来る")).unwrap();
    // 本物の側がフォルダーになっていて、書けない
    let blocked = dir.join("blocked.jsonl");
    std::fs::create_dir_all(&blocked).unwrap();
    assert!(Learning::at(blocked, &cfg()).absorb(&copy, &cfg()).is_err());
    assert!(copy.exists(), "名前が戻っている");
    let mut l = Learning::at(t.0.clone(), &cfg());
    assert_eq!(l.absorb(&copy, &cfg()).unwrap(), Some(1));
    assert_eq!(l.absorb(&copy, &cfg()).unwrap(), None);
}

#[test]
fn outside_a_store_app_the_log_is_made_and_the_copies_merged() {
    let t = TempFile::new("take");
    let dir = t.0.parent().unwrap();
    let local = dir.join("Local");
    let copy = local.join(r"Packages\Claude_x\LocalCache\Roaming")
        .join(dir.file_name().unwrap())
        .join("learning.jsonl");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, line("きしゃがくる", "記者が来る", "汽車が来る")).unwrap();
    let mut l = Learning::at(t.0.clone(), &cfg());
    assert!(!t.0.exists());
    crate::shared_file::as_packaged(false, || l.take_package_copies(&local, &cfg()));
    assert!(t.0.exists() && !copy.exists());
    let cands = list(&["汽車が来る", "記者が来る"]);
    assert_eq!(l.rerank("きしゃがくる", cands)[0], "記者が来る");
    // a Store app's choice then reaches the real log
    crate::shared_file::as_packaged(true, || l.record("かみをきる", "紙を切る", "髪を切る")).unwrap();
    assert!(std::fs::read_to_string(&t.0).unwrap().contains("紙を切る"));
    assert!(!copy.exists());
}

// 作品・アプリごとの学習（Learnings）

#[test]
fn a_choice_is_written_for_its_place_and_does_not_leak_to_another() {
    let t = TempFile::new("keyed");
    std::fs::create_dir_all(t.0.parent().unwrap()).unwrap();
    let mut l: Learnings = Learning::at(t.0.clone(), &cfg()).into();
    let list = || vec!["灯り".to_string(), "燈".to_string()];
    l.set_key("c-work-a");
    l.record("あかり", "燈", "灯り").unwrap();
    assert_eq!(l.rerank("あかり", list())[0], "燈", "覚えた作品では上がる");
    l.set_key("app-chrome.exe");
    assert_eq!(l.rerank("あかり", list())[0], "灯り", "ほかのアプリへ漏れない");
    l.set_key("");
    assert_eq!(l.rerank("あかり", list())[0], "灯り", "共通へも漏れない");
    assert_eq!(std::fs::read_to_string(&t.0).unwrap_or_default(), "", "共通のファイルには書かない");
    assert!(keyed_dir(&t.0).join("c-work-a.jsonl").is_file());
    assert_eq!(keyed_paths(&t.0).len(), 1);
    l.set_key("c-work-a");
    assert_eq!(l.rerank("あかり", list())[0], "燈", "戻れば効く");
}

#[test]
fn the_common_learning_is_read_under_every_place_and_the_place_wins() {
    let t = TempFile::new("keyed-common");
    std::fs::create_dir_all(t.0.parent().unwrap()).unwrap();
    // 前のフロントエンドが共通に覚えた分
    std::fs::write(&t.0, line("あかり", "明かり", "灯り")).unwrap();
    let mut l: Learnings = Learning::at(t.0.clone(), &cfg()).into();
    let list = || vec!["灯り".to_string(), "燈".to_string(), "明かり".to_string()];
    l.set_key("c-work-a");
    assert_eq!(l.rerank("あかり", list())[0], "明かり", "共通の分はどこでも効く");
    l.record("あかり", "燈", "明かり").unwrap();
    assert_eq!(l.rerank("あかり", list())[0], "燈", "作品の分が共通より勝つ");
    assert_eq!(l.len(), 2);
    assert!(l.forget("あかり", "燈").unwrap());
    assert_eq!(l.rerank("あかり", list())[0], "明かり");
}

#[test]
fn a_key_that_is_no_file_name_falls_back_to_the_common_learning() {
    let t = TempFile::new("keyed-bad");
    std::fs::create_dir_all(t.0.parent().unwrap()).unwrap();
    let mut l: Learnings = Learning::at(t.0.clone(), &cfg()).into();
    for k in ["", "共通", "..", "a/b", r"a\b", "c:x"] {
        l.set_key(k);
        assert_eq!(l.key(), None, "{k}");
    }
    l.record("あかり", "燈", "灯り").unwrap();
    assert!(std::fs::read_to_string(&t.0).unwrap().contains("燈"));
    assert!(keyed_paths(&t.0).is_empty());
}

/// 詰め直しても、エンジンへの頼みは残る（学習には数えない）。古い頼みは捨てる
#[test]
fn requests_to_the_engine_survive_a_compaction() {
    let t = TempFile::new("requests");
    std::fs::create_dir_all(t.0.parent().unwrap()).unwrap();
    std::fs::write(&t.0, [long_log(), "{\"for_engine\":{\"t\":1,\"key\":\"a\"}}\n".to_string()].concat()).unwrap();
    tell_engine(&t.0, "共通", "かさ", "笠", None, None).unwrap();
    let mut l = Learning::at(t.0.clone(), &cfg());
    let n = l.len();
    let text = std::fs::read_to_string(&t.0).unwrap();
    assert!(text.starts_with("{\"compacted\""), "詰め直した");
    assert_eq!(text.matches("for_engine").count(), 1, "{text}");
    let mut l = Learning::at(t.0.clone(), &cfg());
    assert_eq!((l.len(), l.requests().len()), (n, 1));
}

/// Ctrl+Delete：共通にだけ覚えがあるとき、エンジンには鍵を添えて頼む（鍵の無い行だと、次に打った別のアプリの分まで消す）
#[test]
fn forgetting_a_common_choice_tells_the_engine_where() {
    let t = TempFile::new("forget-key");
    let mut common = Learning::at(t.0.clone(), &cfg());
    common.record("かさ", "笠", "傘").unwrap();
    let mut l = Learnings::from(common);
    l.set_key("app-a.exe");
    assert!(l.forget("かさ", "笠").unwrap());
    let lines = |p: &Path| -> Vec<serde_json::Value> { std::fs::read_to_string(p).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect() };
    assert_eq!(lines(&t.0)[1]["not_for_engine"], true);
    let keyed = lines(&keyed_path(&t.0, "app-a.exe").unwrap());
    assert_eq!((keyed.len(), &keyed[0]["for_engine"]["key"], &keyed[0]["for_engine"]["forget"]), (1, &serde_json::json!("app-a.exe"), &serde_json::json!(true)));
    assert!(!l.forget("かさ", "笠").unwrap(), "もう無い");
    // 鍵の側に覚えがあれば、その行だけで足りる
    l.record("かさ", "笠", "傘").unwrap();
    assert!(l.forget("かさ", "笠").unwrap());
    let keyed = lines(&keyed_path(&t.0, "app-a.exe").unwrap());
    assert_eq!((keyed.len(), &keyed[2]["forget"]), (3, &serde_json::json!(true)));
}

/// どの変換も2回で覚える（D0233）。1回目は順を替えず、覚えた数にも入らない。前のバージョンで1回で覚えた分は、そのまま効く
#[test]
fn a_choice_takes_effect_when_made_twice() {
    let t = TempFile::new("twice");
    let two = LearningCfg::default();
    assert_eq!(two.picks, 2);
    let mut l = Learning::at(t.0.clone(), &two);
    let top = |l: &mut Learning| l.rerank("かみをきる", list(&["髪を切る", "紙を切る", "神を切る"]))[0].clone();
    l.record("かみをきる", "紙を切る", "髪を切る").unwrap();
    assert_eq!((top(&mut l).as_str(), l.len()), ("髪を切る", 0));
    assert_eq!(l.rerank("かみをきっておく", list(&["髪を切っておく", "紙を切っておく"]))[0], "髪を切っておく", "語だけの覚えも、まだ");
    // 比べた相手が違っても、同じ書き方なら2回
    l.record("かみをきる", "紙を切る", "神を切る").unwrap();
    assert_eq!((top(&mut l).as_str(), l.len()), ("紙を切る", 2));
    // 選び違いの1回では、前の学習を失わない。2回で入れ替わる
    l.record("かみをきる", "髪を切る", "紙を切る").unwrap();
    assert_eq!(top(&mut l), "紙を切る");
    l.record("かみをきる", "髪を切る", "紙を切る").unwrap();
    assert_eq!(top(&mut l), "髪を切る");
    // 読み直しても同じ
    assert_eq!(in_effect(&Learning::load(t.0.clone(), &two)), in_effect(&l));

    // 前のバージョンの行（once が無い）は、1回で効く
    std::fs::write(&t.0, line("かみをきる", "紙を切る", "髪を切る")).unwrap();
    let mut l = Learning::at(t.0.clone(), &two);
    assert_eq!(top(&mut l), "紙を切る");
}

/// 1回目のあとで Ctrl+Delete：学習していないので候補を隠す側になる。忘れた行が来れば、1回目から数え直す
#[test]
fn a_choice_made_once_is_not_learned_and_survives_a_compaction_as_such() {
    let t = TempFile::new("once");
    let two = LearningCfg::default();
    let mut l = Learning::at(t.0.clone(), &two);
    l.record("かさ", "笠", "傘").unwrap();
    let one = std::fs::read_to_string(&t.0).unwrap();
    assert!(!l.forget("かさ", "笠").unwrap(), "覚えていたとは言わない");
    l.record("かさ", "笠", "傘").unwrap();
    assert!(l.is_empty(), "取り消したら、1回目から数え直す");
    assert!(one.contains("\"once\":true"));
    std::fs::write(&t.0, [long_log(), one.clone()].concat()).unwrap();
    let mut l = Learning::at(t.0.clone(), &two);
    let n = l.len();
    assert!(std::fs::read_to_string(&t.0).unwrap().starts_with("{\"compacted\""));
    assert_eq!(l.rerank("かさ", list(&["傘", "笠"]))[0], "傘", "詰め直しても、1回目のまま");
    l.record("かさ", "笠", "傘").unwrap();
    assert_eq!((l.rerank("かさ", list(&["傘", "笠"]))[0].as_str(), l.len()), ("笠", n + 1));
    std::fs::write(&t.0, [one.clone(), "{\"reading\":\"かさ\",\"chosen\":\"笠\",\"forget\":true}\n".into(), one].concat()).unwrap();
    assert!(Learning::at(t.0.clone(), &two).is_empty());
}

/// 小説の長い文では、読み全体が2回同じになることは少ない。文が違っても、同じ語を2回選べば、その語を覚える
#[test]
fn a_word_chosen_in_two_sentences_is_learned() {
    let t = TempFile::new("word-twice");
    let mut l = Learning::at(t.0.clone(), &LearningCfg::default());
    l.record("きしゃのかお", "貴社の顔", "記者の顔").unwrap();
    let ask = |l: &mut Learning| l.rerank("きしゃのかばん", list(&["記者のかばん", "貴社のかばん"]))[0].clone();
    assert_eq!(ask(&mut l), "記者のかばん");
    l.record("あのきしゃがきた", "あの貴社が来た", "あの記者が来た").unwrap();
    assert_eq!(ask(&mut l), "貴社のかばん");
}

/// 前の文に合わない同音語（エンジンが知らせる。D0301）は、覚えていても1番目へ上げない。ほかの候補の学習は働く
#[test]
fn a_homonym_that_does_not_fit_the_context_stays_below() {
    let t = TempFile::new("unfit");
    let mut l: Learnings = Learning::at(t.0.clone(), &cfg()).into();
    l.set_key("app-a.exe");
    l.record("かんじに", "漢字に", "感じに").unwrap();
    let cands = list(&["感じに", "漢字に", "かんじに"]);
    assert_eq!(l.rerank("かんじに", cands.clone())[0], "漢字に");
    l.set_engine_unfit("かんじに", vec!["漢字に".into()]);
    assert_eq!(l.rerank("かんじに", cands.clone()), cands, "元の並びのまま");
    // 前の文が替わって合うようになったら、また上がる
    l.set_engine_unfit("かんじに", vec![]);
    assert_eq!(l.rerank("かんじに", cands.clone())[0], "漢字に");
    // 合わない物がほかの候補の学習を止めない・1番目の物は動かさない
    l.record("かみをきる", "紙を切る", "髪を切る").unwrap();
    l.set_engine_unfit("かみをきる", vec!["神を切る".into(), "髪を切る".into()]);
    assert_eq!(l.rerank("かみをきる", list(&["髪を切る", "神を切る", "紙を切る"])), list(&["紙を切る", "髪を切る", "神を切る"]));
}

/// 「学」の印：読み全体の覚え・エンジンだけの覚え・語の覚えで1番目に来た候補。Ctrl+Delete は、エンジンだけの覚えにも効く
#[test]
fn learned_candidates_are_marked_and_the_engines_own_are_forgotten_too() {
    let t = TempFile::new("marks");
    let mut l: Learnings = Learning::at(t.0.clone(), &cfg()).into();
    l.set_key("app-a.exe");
    l.record("かみをきる", "紙を切る", "髪を切る").unwrap();
    assert_eq!(l.learned_among("かみをきる", &list(&["髪を切る", "紙を切る"])), [1]);
    assert_eq!(l.learned_among("かみをきって", &list(&["紙を切って", "髪を切って", "紙をきって"])), [0]);
    l.set_engine_learned("かさ", vec!["笠".into()]);
    let cands = list(&["笠", "傘"]);
    assert_eq!(l.learned_among("かさ", &cands), [0]);
    l.set_key("app-b.exe");
    assert!(l.learned_among("かさ", &cands).is_empty(), "別のアプリ");
    l.set_key("app-a.exe");
    assert!(l.forget("かさ", "笠").unwrap());
    assert!(l.learned_among("かさ", &cands).is_empty());
    let keyed = std::fs::read_to_string(keyed_path(&t.0, "app-a.exe").unwrap()).unwrap();
    assert!(keyed.lines().last().unwrap().contains("for_engine"), "{keyed}");
}
