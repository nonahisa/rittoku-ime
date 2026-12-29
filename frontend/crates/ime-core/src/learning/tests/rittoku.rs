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
