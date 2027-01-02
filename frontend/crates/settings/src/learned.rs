//! オリジナルIME：設定の「最近の学習」（D0221「消す仕組みを製品にも入れましょう」）。
//! 一覧はエンジンの `learned-list`（日時・アプリや作品・回数）に、フロントエンドだけが覚えている分を足して作る。
//! ［削除］は変換中の Ctrl+Delete と同じ分に、同じ読みと書き方の予測の履歴を加えて消す。フロントエンドのファイルへ1行ずつ足すだけで、
//! エンジンの側の分も、動いているエンジンがその行を次に打ったときに読んで消す（書くのは1つのプロセスだけにする）。
//! 戻すための行は、このアプリを閉じるまで持つ

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};
use setsuna_core::config::{Config, LearningCfg};
use setsuna_core::learning::{keyed_path, keyed_paths, put_back, tell_engine, Learning};
use setsuna_core::predict::Predictor;

/// 共通の学習の鍵（エンジンの `safe_name("")`）
const COMMON: &str = "共通";

#[derive(Clone)]
pub struct Places {
    pub learning: PathBuf,
    pub prediction: PathBuf,
}
impl Places {
    pub fn real() -> Option<Self> {
        Some(Self { learning: Config::learning_path()?, prediction: Config::prediction_path()? })
    }
    fn at(&self, path: PathBuf) -> Learning {
        Learning::at(path, // `picks` は選んだときの書き方だけに効く。ここで書くのは試しだけ
        &LearningCfg { enabled: true, picks: 1, ..Default::default() })
    }
}

type Id = (String, String, String);
/// 消した1件を戻すのに要る物：足す行（ファイルごと）と、エンジンの回数
struct Undo {
    lines: Vec<(PathBuf, Vec<Vec<u8>>)>,
    /// エンジンが覚えていなければ None
    times: Option<u32>,
    /// 分けて打った語をつないで、丸ごと1語として覚えていた
    joined: bool,
}
static UNDO: Mutex<Option<HashMap<Id, Undo>>> = Mutex::new(None);

/// エンジンの一覧（`learned-list` の items）に、フロントエンドだけが覚えている分（日時は分からない）を足す
pub fn list(places: &Places, engine: &Value) -> Value {
    let mut items: Vec<Value> = engine.as_array().cloned().unwrap_or_default();
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let known: std::collections::HashSet<Id> = items.iter().map(|v| (s(v, "key"), s(v, "reading"), s(v, "text"))).collect();
    // 共通のファイルの分は、どこかのアプリ・作品の行にあれば、そちらの［削除］で一緒に消える
    let anywhere: std::collections::HashSet<(String, String)> = known.iter().map(|(_, r, t)| (r.clone(), t.clone())).collect();
    let mut add = |key: String, path: PathBuf| {
        for (reading, text, times) in places.at(path).choices() {
            let there = if key == COMMON { anywhere.contains(&(reading.clone(), text.clone())) } else { known.contains(&(key.clone(), reading.clone(), text.clone())) };
            if !there {
                // `engine: false`：エンジンは覚えていない（戻すときに、無かった回数を足さない）
                items.push(json!({"key": key, "work": "", "reading": reading, "text": text, "times": times, "t": 0, "engine": false}));
            }
        }
    };
    for p in keyed_paths(&places.learning) {
        let key = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if !key.starts_with("test-") {
            add(key, p);
        }
    }
    add(COMMON.into(), places.learning.clone());
    Value::Array(items)
}

fn id_of(m: &Value) -> Option<Id> {
    let s = |k: &str| m[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    Some((s("key")?, s("reading")?, s("text")?))
}

/// 1件を消す。途中で書けなければ、消した分を戻して Err
pub fn forget(places: &Places, m: &Value) -> Result<(), String> {
    let id = id_of(m).ok_or("対象の学習を特定できません")?;
    let (key, reading, text) = &id;
    let mut undo = Undo { lines: vec![], times: (m["engine"] != false).then(|| m["times"].as_u64().unwrap_or(1).clamp(1, 1000) as u32), joined: m["joined"] == true };
    let done = (|| -> std::io::Result<()> {
        for p in keyed_path(&places.learning, key).into_iter().chain([places.learning.clone()]) {
            let kept = places.at(p.clone()).forget_kept(reading, text)?;
            undo.lines.push((p, kept));
        }
        let kept = Predictor::at(places.prediction.clone()).forget_kept(reading, text)?;
        undo.lines.push((places.prediction.clone(), kept.into_iter().collect()));
        // エンジンが覚えていない行でも頼む（まだ読んでいない選びを、あとで覚えないように）
        tell_engine(&places.learning, key, reading, text, None, Some("exact"))
    })();
    if let Err(e) = done {
        let stuck = undo.lines.iter().filter(|(p, l)| put_back(p, l).is_err()).count();
        return Err(if stuck == 0 { format!("学習を削除できませんでした（変更はありません）: {e}") } else { format!("学習の一部を削除できませんでした。もう一度［削除］を押してください: {e}") });
    }
    UNDO.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(id, undo);
    Ok(())
}

/// このアプリで消した1件を、消す前の回数で戻す。途中で書けなければ、まだの分だけを残して Err（もう一度押せる）
pub fn restore(places: &Places, m: &Value) -> Result<(), String> {
    let id = id_of(m).ok_or("対象の学習を特定できません")?;
    let mut all = UNDO.lock().unwrap_or_else(|e| e.into_inner());
    let undo = all.get_or_insert_default().get_mut(&id).ok_or("元に戻せる学習がありません")?;
    let why = |e: std::io::Error| format!("学習を元に戻せませんでした。もう一度［元に戻す］を押してください: {e}");
    while let Some((p, l)) = undo.lines.last() {
        put_back(p, l).map_err(why)?;
        undo.lines.pop();
    }
    if undo.times.is_some() {
        tell_engine(&places.learning, &id.0, &id.1, &id.2, undo.times, undo.joined.then_some("joined")).map_err(why)?;
    }
    all.get_or_insert_default().remove(&id);
    Ok(())
}

/// 画面への答え：どの行を、どうしたか
pub fn answer(places: Option<Places>, action: &str, m: &Value) -> Value {
    let restoring = action == "text_learned_restore";
    let r = places.ok_or_else(|| "学習履歴の保存先が見つかりません。".to_string()).and_then(|p| if restoring { restore(&p, m) } else { forget(&p, m) });
    json!({
        "type": "learned_done", "key": m["key"], "reading": m["reading"], "text": m["text"],
        "forgot": restoring != r.is_ok(), "failed": r.is_err(),
        "status": match r {
            Ok(()) if restoring => "元に戻しました。次の入力から反映されます。".to_string(),
            Ok(()) => "削除しました。次の入力から反映されます。".to_string(),
            Err(e) => e,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(tag: &str) -> Places {
        let d = std::env::temp_dir().join(format!("rittoku-learned-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("learning")).unwrap();
        Places { learning: d.join("learning.jsonl"), prediction: d.join("prediction.jsonl") }
    }
    fn top(p: &Places, path: &std::path::Path, reading: &str) -> String {
        p.at(path.to_path_buf()).rerank(reading, vec!["傘".into(), "笠".into()])[0].clone()
    }

    #[test]
    fn one_choice_is_forgotten_everywhere_and_put_back_as_it_was() {
        let p = places("undo");
        let keyed = keyed_path(&p.learning, "app-a.exe").unwrap();
        for path in [&keyed, &keyed, &p.learning] {
            p.at(path.clone()).record("かさ", "笠", "傘").unwrap();
        }
        p.at(keyed.clone()).record("ほし", "欲し", "星").unwrap();
        let mut pr = Predictor::at(p.prediction.clone());
        pr.record("かさのゆき", "笠の雪", "").unwrap();
        pr.record("かさのゆき", "笠の雪", "前").unwrap();
        let before = (p.at(keyed.clone()).choices(), p.at(p.learning.clone()).choices());

        let m = json!({"key": "app-a.exe", "reading": "かさ", "text": "笠", "times": 3, "joined": true});
        let r = answer(Some(p.clone()), "text_learned_forget", &m);
        assert_eq!((&r["failed"], &r["forgot"]), (&json!(false), &json!(true)), "{r}");
        assert_eq!((top(&p, &keyed, "かさ"), top(&p, &p.learning, "かさ")), ("傘".into(), "傘".into()));
        assert_eq!(p.at(keyed.clone()).choices(), [("ほし".to_string(), "欲し".to_string(), 1)], "ほかの学習は残る");

        let r = answer(Some(p.clone()), "text_learned_restore", &m);
        assert_eq!((&r["failed"], &r["forgot"]), (&json!(false), &json!(false)), "{r}");
        assert_eq!((p.at(keyed.clone()).choices(), p.at(p.learning.clone()).choices()), before);
        assert_eq!(top(&p, &keyed, "かさ"), "笠");
        // エンジンへの頼みは、消す・3回に戻す、の2行だけ。ほかの足した行には、エンジンが数えない印がある
        // 頼みは鍵のファイルへ（選んだ行と順が前後しない）。消去しても残せる
        let log = std::fs::read_to_string(&keyed).unwrap();
        let mut told: Vec<Value> = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|v| v["for_engine"].is_object()).map(|v| v["for_engine"].clone()).collect();
        assert!(told[0]["t"].as_u64() < told[1]["t"].as_u64(), "{told:?}");
        assert_eq!(p.at(keyed.clone()).requests().len(), 2);
        for v in told.iter_mut() {
            v.as_object_mut().unwrap().remove("t");
        }
        assert_eq!(told, [json!({"key": "app-a.exe", "reading": "かさ", "text": "笠", "forget": true, "exact": true}), json!({"key": "app-a.exe", "reading": "かさ", "text": "笠", "times": 3, "joined": true})]);
        let plain = log.lines().skip(3).filter(|l| !l.contains("for_engine")).count();
        assert_eq!(plain, 0, "{log}");
        assert!(!std::fs::read_to_string(&p.learning).unwrap().contains("\"for_engine\""));
        assert_eq!(answer(Some(p.clone()), "text_learned_restore", &m)["failed"], json!(true), "2回は戻さない");

        // 予測の履歴も、同じ読みと書き方なら一緒に消えて、回数ごと戻る
        let m = json!({"key": "app-a.exe", "reading": "かさのゆき", "text": "笠の雪", "times": 1});
        let was = Predictor::at(p.prediction.clone()).forget_kept("かさのゆき", "笠の雪").unwrap().unwrap();
        put_back(&p.prediction, std::slice::from_ref(&was)).unwrap();
        forget(&p, &m).unwrap();
        assert_eq!(Predictor::at(p.prediction.clone()).forget_kept("かさのゆき", "笠の雪").unwrap(), None);
        restore(&p, &m).unwrap();
        let again = Predictor::at(p.prediction.clone()).forget_kept("かさのゆき", "笠の雪").unwrap().unwrap();
        let v = |b: &[u8]| serde_json::from_slice::<Value>(b).unwrap();
        assert_eq!(v(&again), v(&was));
        let _ = std::fs::remove_dir_all(p.learning.parent().unwrap());
    }

    #[test]
    fn the_list_adds_only_what_the_engine_does_not_have() {
        let p = places("list");
        let a = keyed_path(&p.learning, "app-a.exe").unwrap();
        p.at(a.clone()).record("かさ", "笠", "傘").unwrap();
        p.at(a).record("ほし", "欲し", "星").unwrap();
        p.at(keyed_path(&p.learning, "test-1").unwrap()).record("はし", "橋", "箸").unwrap();
        p.at(p.learning.clone()).record("かさ", "笠", "傘").unwrap();
        p.at(p.learning.clone()).record("あめ", "飴", "雨").unwrap();
        let engine = json!([{"key": "app-a.exe", "work": "", "reading": "かさ", "text": "笠", "times": 2, "t": 5}]);
        let got: Vec<(String, String)> = list(&p, &engine).as_array().unwrap().iter().map(|v| (v["key"].as_str().unwrap().into(), v["reading"].as_str().unwrap().into())).collect();
        let want = [("app-a.exe", "かさ"), ("app-a.exe", "ほし"), ("共通", "あめ")].map(|(k, r)| (k.to_string(), r.to_string()));
        assert_eq!(got, want);
        // エンジンに無い行は、戻しても、エンジンへ回数を足させない
        let m = json!({"key": "共通", "reading": "あめ", "text": "飴", "times": 1, "engine": false});
        forget(&p, &m).unwrap();
        restore(&p, &m).unwrap();
        let asked = p.at(p.learning.clone()).requests();
        assert!(asked.len() == 1 && String::from_utf8_lossy(&asked[0]).contains("\"forget\""), "{asked:?}");
        assert!(p.at(p.learning.clone()).choices().iter().any(|(r, _, _)| r == "あめ"));
        let _ = std::fs::remove_dir_all(p.learning.parent().unwrap());
    }

    #[test]
    fn a_choice_that_cannot_be_told_from_others_is_refused() {
        let p = places("bad");
        assert!(forget(&p, &json!({"key": "", "reading": "かさ", "text": "笠"})).is_err());
        assert!(!p.learning.exists());
        assert_eq!(answer(None, "text_learned_forget", &json!({}))["failed"], json!(true));
        let _ = std::fs::remove_dir_all(p.learning.parent().unwrap());
    }
}
