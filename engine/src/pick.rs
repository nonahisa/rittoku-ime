//! どの作品（またはアプリ）の辞書と学習で変換するか。
//!
//! 読むもの（どれも `stateDir`＝`state.json` と同じフォルダー。無ければ無いものとして動く）：
//! - `integration-current-work.json`：統合が書く、いまの作品（3.2）
//! - `integration-works.json`：統合が書く、作品の一覧（3.3）
//! - `app-dictionaries.json`：Setsuna の設定のアプリが書く、アプリごとの決まり（4.2）
//!
//! 書くもの：`last-integration-work.json`（最後に統合が知らせた作品。統合が null を書いたあとも「最後の作品」に使う）・
//! `typed-apps.json`（最近 IME で打ったアプリの名前と日付。設定のアプリが並べる）。窓の題名はどこにも書かない。

use crate::paths;
use chrono::{DateTime, FixedOffset, Local};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 知らせがこれより古ければ「VS Code は閉じた」とみる（統合は焦点のある窓が5分ごとに書き直す）
const STALE_SECS: i64 = 15 * 60;

/// 作品の手がかり
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WorkRef {
    pub uid: String,
    pub title: String,
    pub dir: Option<PathBuf>,
    pub dict: Option<PathBuf>,
    pub hash: String,
}

/// 決まった辞書と学習
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    /// 学習・登録した語の鍵（ファイルの名前と、記録の作品の欄）。作品なら workUid（統合の無い作品はフォルダーの名前）、
    /// 作品の決まっていないアプリなら `app-<プロセス名>`、どれも分からなければ空（共通）
    pub key: String,
    /// 作品の語を読む所（作品のときだけ）
    pub work: Option<WorkRef>,
    /// 何で決まったか（記録に書く。名前は書かない）
    pub why: &'static str,
    /// 前に出ている原稿エディターが縦書きか（統合の新しい知らせの `vertical`。VS Code で打つときだけ）
    pub vertical: Option<bool>,
}

impl Pick {
    fn common(why: &'static str) -> Self {
        Pick { key: String::new(), work: None, why, vertical: None }
    }
    fn app(app: &str) -> Self {
        Pick { key: app_key(app), work: None, why: "アプリ", vertical: None }
    }
    fn of(w: WorkRef, why: &'static str) -> Self {
        let key = if w.uid.is_empty() { w.title.clone() } else { w.uid.clone() };
        Pick { key, work: Some(w), why, vertical: None }
    }
}

pub fn app_key(app: &str) -> String {
    format!("app-{}", app.to_lowercase())
}

/// 置き場（計画 3.1 の stateDir）：統合の知らせ・作品の一覧・アプリの決まり・最後の作品・最近打ったアプリ。
/// 統合と Setsuna の設定のアプリは `%LOCALAPPDATA%\novel-ime` へ書くので、ここは 場所.json では替えない
/// （ノートPCの 場所.json は state.json を「ドキュメント\オリジナルIME」に置くので、state.json の隣を見ると統合の知らせが読めなかった）。
/// 試しのために、環境変数の NOVEL_IME_STATE だけは効かせる（その隣）
/// アプリ連動の口の置き場（`stateDir\連携\<アプリID>\`）と、統合のアプリID
pub const LINK_DIR: &str = "連携";
pub const INTEGRATION_APP: &str = "novel-ai-assistant";
/// 最後の作品の控え
const LAST_WORK: &str = "last-work.json";
/// 作者が手で選んだ作品の、アプリごとの覚え（`{"v":1,"seen":選んだ時刻,"apps":{"notepad.exe":{"work":名前,"at":選んだ時刻,"notice":そのときアプリが知らせていた作品}}}`）
const MANUAL: &str = "手で選んだ作品.json";
/// 覚えのファイルがまだ無いとき（このバージョンにした直後）、これより前に選んだ物はどのアプリにも結びつけない（秒）
const MANUAL_FRESH: i64 = 600;

/// アプリID：英小文字・数字・`-`・`.` で 3〜64字（`.` で始まり・終わらない、`..` を含まない）
pub fn valid_app_id(s: &str) -> bool {
    (3..=64).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
}

pub fn state_dir() -> PathBuf {
    let env = std::env::var_os("RITTOKU_STATE").or_else(|| std::env::var_os("NOVEL_IME_STATE")).map(PathBuf::from);
    if env.is_none() && std::env::var_os("LOCALAPPDATA").is_some() {
        // 初めの1回の写しと、試しの環境では古い置き場のまま（paths::local_dir の決まり。落ち）
        return crate::paths::local_dir();
    }
    pick_dir(env, std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
}

/// 改名の移る間に読む古い置き場（試しの環境変数のときは無し）
fn old_state_dir() -> Option<PathBuf> {
    if std::env::var_os("RITTOKU_STATE").or_else(|| std::env::var_os("NOVEL_IME_STATE")).is_some() {
        return None;
    }
    crate::paths::old_local_dir()
}

/// 同じ名前のファイルが新しい置き場と古い置き場にあれば、あとに書かれた方（片方だけならそれ。どちらにも無ければ新しい置き場の道）
fn newer_of(new: &Path, old: Option<&Path>, name: &str) -> PathBuf {
    let n = new.join(name);
    let Some(o) = old.map(|d| d.join(name)) else { return n };
    let t = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    match (t(&n), t(&o)) {
        (None, Some(_)) => o,
        (Some(a), Some(b)) if b > a => o,
        _ => n,
    }
}
fn pick_dir(env_state: Option<PathBuf>, local: Option<PathBuf>) -> PathBuf {
    match (env_state.as_deref().and_then(Path::parent), local) {
        (Some(d), _) => d.to_path_buf(),
        (None, Some(l)) => l.join(crate::paths::NEW_DIR),
        (None, None) => PathBuf::from("."),
    }
}

#[derive(Default)]
pub struct Picker {
    cache: HashMap<PathBuf, (Option<SystemTime>, u64, Option<Value>)>,
    last: Option<WorkRef>,
    last_loaded: bool,
    typed: HashMap<String, String>,
    typed_loaded: bool,
    /// 本物の IME の試しの頼み：手で選んだ作品の覚えを読むだけにする（作者の選びを、試しの窓に結びつけない・消さない）
    pub trial: bool,
}

fn str_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}
fn path_of(v: &Value, k: &str) -> Option<PathBuf> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from)
}
/// 欄の一般の名前（`id`・`folder`）を正に、小説の言葉の前の名前（`workUid`・`workDir`）も同じ意味で読む（疎結合。案 6章の3）
fn uid_of(v: &Value) -> String {
    let id = str_of(v, "id");
    if id.is_empty() { str_of(v, "workUid") } else { id }
}
fn work_of(v: &Value) -> Option<WorkRef> {
    let uid = uid_of(v);
    if uid.is_empty() {
        return None;
    }
    Some(WorkRef { uid, title: str_of(v, "title"), dir: path_of(v, "folder").or_else(|| path_of(v, "workDir")), dict: path_of(v, "dictionary"), hash: str_of(v, "dictionaryHash") })
}
fn at_of(v: &Value) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(v.get("at")?.as_str()?).ok()
}
/// 比べるための形：英字は小文字に、全角の英数字・記号は半角に
/// 決まりの `title`：無い・空なら、どの題名でも合う。1つの字なら、それが題名に入っているとき。字の並び（["カクヨム", "編集"]）なら、全部が入っているとき
/// （投稿サイトの本文のページと感想のページを、サイトの名前と言葉の両方で見分けるため）
fn title_matches(rule: Option<&Value>, folded_title: &str) -> bool {
    let has = |t: &str| {
        let t = fold(t);
        t.is_empty() || folded_title.contains(&t)
    };
    match rule {
        None | Some(Value::Null) => true,
        Some(Value::String(t)) => has(t),
        Some(Value::Array(ts)) => ts.iter().all(|t| t.as_str().is_some_and(has)),
        Some(_) => false,
    }
}

pub fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xFF01 + 0x21).unwrap_or(c),
            '　' => ' ',
            _ => c,
        })
        .collect::<String>()
        .to_lowercase()
}

impl Picker {
    /// ファイルを読む（大きさと時刻が変わったときだけ読み直す）。v が 1 でない・壊れた物は None
    fn read(&mut self, name: &str) -> Option<Value> {
        let p = newer_of(&state_dir(), old_state_dir().as_deref(), name);
        let meta = fs::metadata(&p).ok();
        let stamp = (meta.as_ref().and_then(|m| m.modified().ok()), meta.as_ref().map_or(0, |m| m.len()));
        if let Some((t, n, v)) = self.cache.get(&p) {
            if (*t, *n) == stamp {
                return v.clone();
            }
        }
        let v = meta
            .and_then(|_| fs::read(&p).ok())
            .and_then(|b| serde_json::from_slice::<Value>(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok())
            .filter(|v| v.get("v").and_then(Value::as_i64) == Some(1));
        self.cache.insert(p, (stamp.0, stamp.1, v.clone()));
        v
    }

    /// 統合の知らせ：（新しいか, 作品）。知らせが無ければ None
    /// 統合の知らせの、前に出ている原稿エディターの向き（true 縦・false 横・null や無しは分からない）
    /// 名乗ったアプリの口（アプリ連動の口の案 2.1・2.3）：（アプリID, 効くプロセス〔比べる形〕, いまの作品のファイル）。
    /// 統合の前の形の知らせ（`integration-current-work.json`）は、`novel-ai-assistant`・`Code.exe` の名乗りとして読む
    fn links(&mut self) -> Vec<(String, Vec<String>, String)> {
        let mut v = vec![(INTEGRATION_APP.to_string(), vec!["code.exe".to_string()], "integration-current-work.json".to_string())];
        let mut names: Vec<String> = [Some(state_dir()), old_state_dir()]
            .into_iter()
            .flatten()
            .flat_map(|d| fs::read_dir(d.join(LINK_DIR)).into_iter().flatten().flatten())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| valid_app_id(n))
            .collect();
        names.sort();
        names.dedup();
        for id in names {
            let Some(a) = self.read(&format!("{LINK_DIR}/{id}/app.json")) else { continue };
            if a.get("appId").and_then(Value::as_str) != Some(id.as_str()) {
                continue;
            }
            let procs: Vec<String> = a.get("processes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(fold).filter(|p| !p.is_empty()).collect();
            v.push((id.clone(), procs, format!("{LINK_DIR}/{id}/context.json")));
        }
        v
    }

    /// いまの作品の知らせ（新しいか, 作品, 時刻, 縦書きの印, 何で決まったか）。`app` のプロセスを名乗った口のうち、あとに書かれたもの。
    /// `app` が無い（前の形の頼み）ときは統合の口だけ
    fn notice_for(&mut self, app: Option<&str>) -> Option<(bool, Option<WorkRef>, Option<DateTime<FixedOffset>>, Option<bool>, &'static str)> {
        let fa = app.filter(|a| !a.is_empty()).map(fold);
        let mut best: Option<(Option<DateTime<FixedOffset>>, Value)> = None;
        for (id, procs, file) in self.links() {
            let hit = match &fa {
                Some(a) => procs.iter().any(|p| p == a),
                None => id == INTEGRATION_APP,
            };
            if !hit {
                continue;
            }
            let Some(v) = self.read(&file) else { continue };
            let at = at_of(&v);
            if best.as_ref().is_none_or(|b| at >= b.0) { // 同じ時刻なら、新しい形の口（あとに並ぶ）
                best = Some((at, v));
            }
        }
        let (at, v) = best?;
        let fresh = at.is_some_and(|t| (Local::now().fixed_offset() - t).num_seconds() <= STALE_SECS);
        let w = work_of(&v);
        if let Some(w) = &w {
            self.remember_last(w);
        }
        let vertical = v.get("vertical").and_then(Value::as_bool);
        Some((fresh, w, at, vertical, "連携"))
    }

    /// `link-check <アプリID>`：その口のファイルが読めたか（アプリの作り手の確かめ用。作品の番号・題・時刻だけを出し、本文は出さない）
    pub fn link_report(&mut self, id: &str) -> Value {
        let mut problems: Vec<String> = vec![];
        if !valid_app_id(id) {
            problems.push("アプリID が決まりに合わない（英小文字・数字・- . で3〜64字）".into());
            return json!({"appId": id, "ok": false, "problems": problems});
        }
        let found = self.links().into_iter().find(|(i, _, _)| i == id);
        let app = self.read(&format!("{LINK_DIR}/{id}/app.json"));
        if app.is_none() && id != INTEGRATION_APP {
            problems.push(format!("{LINK_DIR}/{id}/app.json が無いか、v が 1 でない"));
        } else if let Some(a) = &app {
            if a.get("appId").and_then(Value::as_str) != Some(id) {
                problems.push("app.json の appId がフォルダーの名前と違う".into());
            }
        }
        let procs = found.as_ref().map(|f| f.1.clone()).unwrap_or_default();
        if procs.is_empty() {
            problems.push("processes が空（どのアプリで打つときにも効かない）".into());
        }
        let ctx_file = found.as_ref().map(|f| f.2.clone()).unwrap_or_else(|| format!("{LINK_DIR}/{id}/context.json"));
        let ctx = self.read(&ctx_file).map(|v| {
            let at = at_of(&v);
            let fresh = at.is_some_and(|t| (Local::now().fixed_offset() - t).num_seconds() <= STALE_SECS);
            json!({"id": uid_of(&v), "title": str_of(&v, "title"), "at": v.get("at"), "fresh": fresh, "vertical": v.get("vertical")})
        });
        if ctx.is_none() {
            problems.push(format!("{ctx_file} が無いか、v が 1 でない"));
        }
        let works = self.read(&format!("{LINK_DIR}/{id}/works.json")).and_then(|v| v.get("works").and_then(Value::as_array).map(|a| a.len()));
        json!({"appId": id, "ok": problems.is_empty(), "processes": procs, "context": ctx, "works": works, "problems": problems})
    }

    /// 名乗った口 `id` に、作者が `kind`（いまは `commit` だけ）を許したか（`連携\許す.json`。書くのは設定のアプリだけ。案 5.1）。
    /// 名乗り（app.json、統合は前の形の知らせでも可）の無い口は、許されていても false
    pub fn granted(&mut self, id: &str, kind: &str) -> bool {
        if !self.links().iter().any(|(i, _, _)| i == id) {
            return false;
        }
        self.read(&format!("{LINK_DIR}/許す.json"))
            .and_then(|v| v.get("grants")?.get(id)?.as_array().map(|a| a.iter().any(|k| k.as_str() == Some(kind))))
            .unwrap_or(false)
    }

    /// 確定の知らせを送る口：`app`（打ったときの前面のプロセス。道つきでもよい）を名乗り、`commit` を許された口のアプリID
    pub fn commit_targets(&mut self, app: &str) -> Vec<String> {
        let leaf = fold(app.rsplit(['\\', '/']).next().unwrap_or(""));
        if leaf.is_empty() {
            return vec![];
        }
        let ids: Vec<String> = self.links().into_iter().filter(|(_, procs, _)| procs.iter().any(|p| *p == leaf)).map(|(id, _, _)| id).collect();
        let mut out: Vec<String> = ids.into_iter().filter(|id| self.granted(id, "commit")).collect();
        out.dedup();
        out
    }

    /// あるプロセスを名乗った口があるか
    fn linked(&mut self, app: &str) -> bool {
        let fa = fold(app);
        self.links().iter().any(|(_, procs, _)| procs.iter().any(|p| *p == fa))
    }

    fn remember_last(&mut self, w: &WorkRef) {
        self.load_last();
        if self.last.as_ref() != Some(w) {
            self.last = Some(w.clone());
            let v = json!({"v": 1, "workUid": w.uid, "title": w.title, "workDir": w.dir, "dictionary": w.dict, "dictionaryHash": w.hash});
            let _ = write_atomic(&state_dir().join(LAST_WORK), &v.to_string());
        }
    }
    /// 最後の作品はファイルから読む（変わったときだけ読み直す。試しのあとで控えから戻したときも、戻した作品になる）
    fn load_last(&mut self) {
        self.last_loaded = true;
        // 前の名前は、新しい名前のファイルがまだ無いあいだだけ読む
        self.last = self.read(LAST_WORK).or_else(|| self.read("last-integration-work.json")).as_ref().and_then(work_of);
    }

    /// 作品の一覧から、番号か名前（題・フォルダーの名前）で引く
    pub fn find_work(&mut self, uid: Option<&str>, name: Option<&str>) -> Option<WorkRef> {
        self.works().into_iter().find(|w| {
            uid.is_some_and(|u| w.uid == u)
                || name.is_some_and(|n| w.title == n || w.dir.as_ref().and_then(|d| d.file_name()).is_some_and(|f| f.to_string_lossy() == n))
        })
    }

    /// 名乗ったアプリの作品の一覧（`連携\\<アプリID>\\works.json`）を全部並べる。統合の前の形の一覧（`integration-works.json`）は、
    /// 同じ番号の作品が新しい方に無いときだけ足す（疎結合。案 6章の1）
    pub fn works(&mut self) -> Vec<WorkRef> {
        let mut files: Vec<String> = self.links().into_iter().skip(1).map(|(id, _, _)| format!("{LINK_DIR}/{id}/works.json")).collect();
        files.push("integration-works.json".to_string());
        let mut out: Vec<WorkRef> = vec![];
        for f in files {
            let Some(v) = self.read(&f) else { continue };
            for w in v.get("works").and_then(Value::as_array).into_iter().flatten().filter_map(work_of) {
                if !out.iter().any(|o| o.uid == w.uid) {
                    out.push(w);
                }
            }
        }
        out
    }

    /// 窓の題名（そろえた形）に名前（題・フォルダーの名前）が入っている作品。いくつも入っていれば、長い名前のもの。名前は2字から
    fn find_work_in_title(&mut self, folded_title: &str) -> Option<WorkRef> {
        if folded_title.is_empty() {
            return None;
        }
        let mut best: Option<(usize, WorkRef)> = None;
        for w in self.works() {
            let names = [Some(w.title.clone()), w.dir.as_ref().and_then(|d| d.file_name()).map(|f| f.to_string_lossy().to_string())];
            for n in names.into_iter().flatten().map(|n| fold(&n)) {
                let len = n.chars().count();
                if len >= 2 && folded_title.contains(&n) && best.as_ref().is_none_or(|b| len > b.0) {
                    best = Some((len, w.clone()));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// 最近 IME で打ったアプリ（名前と日付だけ）。日付が替わったか新しいアプリのときだけ書く
    fn note_app(&mut self, app: &str) {
        if !self.typed_loaded {
            self.typed_loaded = true;
            if let Some(Value::Object(m)) = self.read("typed-apps.json").and_then(|v| v.get("apps").cloned()) {
                self.typed = m.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect();
            }
        }
        let today = Local::now().format("%Y-%m-%d").to_string();
        let name = app.to_string();
        if self.typed.get(&name) == Some(&today) {
            return;
        }
        self.typed.insert(name, today);
        let mut m = Map::new();
        for (k, d) in &self.typed {
            m.insert(k.clone(), Value::from(d.clone()));
        }
        let _ = write_atomic(&state_dir().join("typed-apps.json"), &json!({"v": 1, "apps": m}).to_string());
    }

    /// 決める（計画の 4.2）。`manual`：state.json の作品（作者の手で選んだ名前）、`manual_at`：選んだ時刻（無ければ前の形の選び方）
    /// 作品（`decide_work`）と、縦書きの印。縦書きの印は、作品をどう決めたか（作者の手・決まり）にかかわらず、
    /// VS Code で打っていて統合の知らせが新しいときだけ使う（向きは前に出ている原稿エディターのもの）
    pub fn decide(&mut self, app: Option<&str>, title: Option<&str>, manual: &str, manual_at: &str) -> Pick {
        let mut p = self.decide_work(app, title, manual, manual_at);
        let n = app.filter(|a| !a.is_empty()).and_then(|a| self.notice_for(Some(a)));
        p.vertical = n.filter(|n| n.0).and_then(|n| n.3);
        p
    }

    /// このアプリ（比べる形の名前）で、作者が手で選んである作品の名前。`manual`・`manual_at` は最後に選んだ物（`set-work`）。
    /// - まだどのアプリにも結びつけていない選びなら、いま打っているこのアプリの物にする（作品なしを選んだなら、このアプリの覚えを消す）
    /// - アプリが、選んだときと違う作品を知らせたら、作者がそちらへ移ったと見て覚えを消す。知らせが無い・閉じただけでは消さない
    fn manual_for(&mut self, app: &str, manual: &str, manual_at: &str, notice: Option<&str>) -> Option<String> {
        let p = state_dir().join(MANUAL);
        // いま読めないときは、覚えを書き替えない
        let file = crate::data::read_strict(&p).ok()?;
        let fresh = |at: &str| DateTime::parse_from_rfc3339(at).is_ok_and(|t| (Local::now().fixed_offset() - t).num_seconds() <= MANUAL_FRESH);
        let first = file.is_none();
        if first && manual_at.is_empty() {
            return None;
        }
        let mut m = file.filter(|v| v["v"] == 1).unwrap_or_else(|| json!({"v": 1, "seen": "", "apps": {}}));
        if !m["apps"].is_object() {
            m["apps"] = json!({});
        }
        let mut changed = false;
        if !self.trial && !manual_at.is_empty() && m["seen"] != manual_at {
            m["seen"] = manual_at.into();
            changed = true;
            if !first || fresh(manual_at) {
                let apps = m["apps"].as_object_mut()?;
                if manual.is_empty() {
                    apps.shift_remove(app);
                } else {
                    apps.insert(app.into(), json!({"work": manual, "at": manual_at, "notice": notice.unwrap_or("")}));
                }
            }
        }
        let e = m["apps"][app].clone();
        let moved = e.is_object() && notice.is_some_and(|n| !n.is_empty() && n != str_of(&e, "notice"));
        if moved {
            m["apps"].as_object_mut()?.shift_remove(app);
            changed = !self.trial;
        }
        if changed {
            let _ = crate::data::write_atomic(&p, &m.to_string());
        }
        (e.is_object() && !moved).then(|| str_of(&e, "work")).filter(|w| !w.is_empty())
    }

    fn decide_work(&mut self, app: Option<&str>, title: Option<&str>, manual: &str, manual_at: &str) -> Pick {
        let notice = self.notice_for(app);
        self.load_last();
        let manual_ref = |me: &mut Self| -> WorkRef {
            me.find_work(None, Some(manual)).unwrap_or_else(|| WorkRef {
                title: manual.to_string(),
                dir: Some(paths::novel().join(manual)),
                ..Default::default()
            })
        };
        // 作者の手：選んだあとに初めて打ったアプリに結びつけて覚え、そのアプリへ戻れば、また効く（Q-15）
        if let Some(a) = app.filter(|a| !a.is_empty()) {
            if let Some(name) = self.manual_for(&fold(a), manual, manual_at, notice.as_ref().and_then(|n| n.1.as_ref()).map(|w| w.uid.as_str())) {
                let w = self.find_work(None, Some(&name)).unwrap_or_else(|| WorkRef { dir: Some(paths::novel().join(&name)), title: name, ..Default::default() });
                return Pick::of(w, "手");
            }
        }
        let fresh_work = notice.as_ref().filter(|n| n.0).and_then(|n| n.1.clone());
        let why = notice.as_ref().map_or("連携", |n| n.4);
        let last = self.last.clone();
        // 前の形の頼み（殻がアプリを知らせない）：統合の知らせ、無ければいまの作品の選び方のまま
        let Some(app) = app.filter(|a| !a.is_empty()) else {
            return match (fresh_work, manual.is_empty()) {
                (Some(w), _) => Pick::of(w, why),
                (None, false) => Pick::of(manual_ref(self), "手"),
                (None, true) => Pick::common("共通"),
            };
        };
        self.note_app(app);
        let rules = self.read("app-dictionaries.json");
        let fa = fold(app);
        let ft = title.map(fold).unwrap_or_default();
        let rule = rules.as_ref().and_then(|r| r.get("rules")?.as_array().cloned()).unwrap_or_default().into_iter().find(|r| {
            fold(&str_of(r, "app")) == fa && title_matches(r.get("title"), &ft)
        });
        let default = rules.as_ref().map(|r| str_of(r, "default")).filter(|d| !d.is_empty()).unwrap_or_else(|| "app".into());
        let use_ = match &rule {
            Some(r) => str_of(r, "use"),
            None if self.linked(app) => "follow".into(),
            None => default,
        };
        // 統合が一度も知らせていなければ、作者が手で選んだ作品（前の形の state.json）を「最後の作品」にする
        let manual_last = if manual.is_empty() { None } else { Some(manual_ref(self)) };
        let last_or_app = |last: Option<WorkRef>| match last.or(manual_last) {
            Some(w) => Pick::of(w, "最後の作品"),
            None => Pick::app(app),
        };
        match use_.as_str() {
            "follow" => match fresh_work {
                Some(w) => Pick::of(w, why),
                None => last_or_app(last),
            },
            "last" => last_or_app(last),
            // 窓の題名に入っている作品の名前で当てる（投稿サイトの本文のページ。作者の頼み、母艦経由）。当たらなければ最後の作品
            "titled" => match self.find_work_in_title(&ft) {
                Some(w) => Pick::of(w, "題名の作品"),
                None => last_or_app(last),
            },
            "work" => {
                let uid = rule.as_ref().map(|r| str_of(r, "workUid")).unwrap_or_default();
                match self.find_work(Some(&uid), None) {
                    Some(w) => Pick::of(w, "決まり"),
                    None => Pick::app(app),
                }
            }
            _ => Pick::app(app),
        }
    }
}

fn write_atomic(p: &Path, s: &str) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, s)?;
    fs::rename(&tmp, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folding() {
        assert_eq!(fold("ＫａｋｕＹｏｍｕ　編集"), "kakuyomu 編集");
        assert_eq!(app_key("Notepad.exe"), "app-notepad.exe");
    }

    /// 改名の移る間：統合と設定のアプリは古い置き場（novel-ime）に書いていることがある。同じ名前のファイルは、新しく書かれた方を読む
    #[test]
    fn the_newer_of_the_old_and_new_place_is_read() {
        let base = std::env::temp_dir().join(format!("rittoku-pick-{}", std::process::id()));
        let (new, old) = (base.join("rittoku-ime"), base.join("novel-ime"));
        fs::create_dir_all(&new).unwrap();
        fs::create_dir_all(&old).unwrap();
        fs::write(new.join("integration-works.json"), r#"{"v":1,"works":[{"workUid":"新"}]}"#).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::write(old.join("integration-works.json"), r#"{"v":1,"works":[{"workUid":"古で新しい"}]}"#).unwrap();
        assert_eq!(newer_of(&new, Some(&old), "integration-works.json"), old.join("integration-works.json"));
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::write(new.join("integration-works.json"), r#"{"v":1}"#).unwrap();
        assert_eq!(newer_of(&new, Some(&old), "integration-works.json"), new.join("integration-works.json"));
        // 片方だけにある
        fs::write(old.join("integration-current-work.json"), "{}").unwrap();
        assert_eq!(newer_of(&new, Some(&old), "integration-current-work.json"), old.join("integration-current-work.json"));
        assert_eq!(newer_of(&new, Some(&old), "無い.json"), new.join("無い.json"));
        assert_eq!(newer_of(&new, None, "integration-works.json"), new.join("integration-works.json"));
        let _ = fs::remove_dir_all(&base);
    }

    /// 統合の知らせの置き場は、場所.json の state.json の置き場に引きずられない（ノートPCで縦書きの印が効かなかった）
    #[test]
    fn the_notice_is_read_where_the_integration_writes_it() {
        let local = PathBuf::from("C:/Users/u/AppData/Local");
        assert_eq!(pick_dir(None, Some(local.clone())), local.join("rittoku-ime"), "六徳 IME の置き場（改名のあと）");
        assert_eq!(pick_dir(Some(PathBuf::from("C:/t/state/state.json")), Some(local)), PathBuf::from("C:/t/state"), "試しの環境変数は効く");
    }

    /// 縦書きの印：VS Code で打っていて、統合の新しい知らせがあるときだけ `vertical` を使う
    /// NOVEL_IME_STATE を替える試しは1つずつ
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_vertical_mark_is_used_only_in_vs_code() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("novel-ime-test-vertical-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("NOVEL_IME_STATE", dir.join("state.json"));
        let write = |v: Value| fs::write(dir.join("integration-current-work.json"), v.to_string()).unwrap();
        let now = Local::now().fixed_offset().to_rfc3339();
        write(json!({"v": 1, "workUid": "u1", "title": "t", "vertical": true, "at": now}));
        let mut p = Picker::default();
        assert_eq!(p.decide(Some("Code.exe"), None, "", "").vertical, Some(true));
        assert_eq!(p.decide(Some("notepad.exe"), None, "", "").vertical, None, "ほかのアプリでは使わない");
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(json!({"v": 1, "workUid": "u1", "title": "t", "vertical": null, "at": now, "pad": 1}));
        assert_eq!(p.decide(Some("Code.exe"), None, "", "").vertical, None, "null は分からない");
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(json!({"v": 1, "workUid": "u1", "title": "t", "vertical": false, "at": "2020-01-01T00:00:00+09:00"}));
        assert_eq!(p.decide(Some("Code.exe"), None, "", "").vertical, None, "古い知らせ（VS Code は閉じた）では使わない");
        let _ = fs::remove_dir_all(&dir);
    }

    /// アプリ連動の口（案 2.1・3 の段1）：`連携\<アプリID>\` の名乗りと
    /// いまの作品は、名乗った `processes` で打つときだけ効く。統合の前の形の知らせは `novel-ai-assistant`・`Code.exe` の名乗りとして読み続ける
    #[test]
    fn a_named_app_link_works_only_in_its_processes() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("novel-ime-test-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("NOVEL_IME_STATE", dir.join("state.json"));
        let now = Local::now().fixed_offset().to_rfc3339();
        let app = |id: &str, procs: Value, ctx: Value| {
            let d = dir.join("連携").join(id);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("app.json"), json!({"v": 1, "appId": id, "name": "名", "processes": procs, "at": now}).to_string()).unwrap();
            fs::write(d.join("context.json"), ctx.to_string()).unwrap();
        };
        app("com.example.editor", json!(["Editor.exe"]), json!({"v": 1, "appId": "com.example.editor", "workUid": "e1", "title": "エディターの作品", "vertical": true, "at": now}));
        // 前の形の統合の知らせ
        fs::write(dir.join("integration-current-work.json"), json!({"v": 1, "workUid": "u1", "title": "統合の作品", "vertical": false, "at": now}).to_string()).unwrap();
        let mut p = Picker::default();
        let e = p.decide(Some("Editor.exe"), None, "", "");
        assert_eq!(e.work.as_ref().map(|w| w.uid.as_str()), Some("e1"), "名乗ったアプリで打つと、そのアプリの作品");
        assert_eq!(e.why, "連携");
        assert_eq!(e.vertical, Some(true));
        let c = p.decide(Some("Code.exe"), None, "", "");
        assert_eq!(c.work.as_ref().map(|w| w.uid.as_str()), Some("u1"), "VS Code は前の形の統合の知らせのまま");
        assert_eq!((c.why, c.vertical), ("連携", Some(false)));
        let n = p.decide(Some("notepad.exe"), None, "", "");
        assert_ne!(n.work.as_ref().map(|w| w.uid.as_str()), Some("e1"), "ほかのアプリでは使わない");
        assert_eq!(n.vertical, None);
        // 統合が新しい置き場にも書いたら、あとに書かれた方
        std::thread::sleep(std::time::Duration::from_millis(30));
        app("novel-ai-assistant", json!(["Code.exe"]), json!({"v": 1, "appId": "novel-ai-assistant", "workUid": "u2", "title": "新しい口の作品", "at": now}));
        let c2 = p.decide(Some("Code.exe"), None, "", "");
        assert_eq!(c2.work.as_ref().map(|w| w.uid.as_str()), Some("u2"));
        // 名乗りがフォルダーの名前と違う・名前が決まりに合わない口は読まない
        app("bad id", json!(["Bad.exe"]), json!({"v": 1, "workUid": "b1", "at": now}));
        app("com.other", json!(["Other.exe"]), json!({"v": 1, "workUid": "o1", "at": now}));
        fs::write(dir.join("連携").join("com.other").join("app.json"), json!({"v": 1, "appId": "com.someone", "processes": ["Other.exe"], "at": now}).to_string()).unwrap();
        assert_ne!(p.decide(Some("Bad.exe"), None, "", "").work.as_ref().map(|w| w.uid.as_str()), Some("b1"));
        assert_ne!(p.decide(Some("Other.exe"), None, "", "").work.as_ref().map(|w| w.uid.as_str()), Some("o1"));
        // 古い知らせ（15分より前）では、そのアプリの作品は「最後の作品」
        app("com.example.editor", json!(["Editor.exe"]), json!({"v": 1, "workUid": "e1", "title": "エディターの作品", "at": "2020-01-01T00:00:00+09:00"}));
        let old = p.decide(Some("Editor.exe"), None, "", "");
        assert_ne!(old.why, "連携");
        assert_eq!(old.vertical, None);
        fs::write(dir.join("連携").join("com.example.editor").join("works.json"), json!({"v": 1, "works": [{"workUid": "e9", "title": "一覧の作品"}]}).to_string()).unwrap();
        assert_eq!(p.find_work(Some("e9"), None).map(|w| w.title), Some("一覧の作品".to_string()), "名乗ったアプリの作品の一覧からも引ける");
        let r = p.link_report("com.example.editor");
        assert_eq!(r["ok"], json!(true), "{r}");
        assert_eq!(r["processes"], json!(["editor.exe"]));
        assert_eq!(r["works"], json!(1));
        let bad = p.link_report("com.other");
        assert_eq!(bad["ok"], json!(false));
        assert!(bad["problems"].to_string().contains("appId"), "{bad}");
        assert_eq!(p.link_report("Bad ID")["ok"], json!(false));
        assert_eq!(p.link_report("novel-ai-assistant")["ok"], json!(true), "統合の前の形の知らせも確かめられる");
        assert!(valid_app_id("novel-ai-assistant") && valid_app_id("com.example.editor") && !valid_app_id("ab") && !valid_app_id("Bad ID") && !valid_app_id("..x"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// 手で選んだ作品は、アプリごとに覚える（Q-15。 ・12-24）
    #[test]
    fn a_work_chosen_by_hand_belongs_to_one_app_and_comes_back_with_it() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rittoku-test-manual-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let d = dir.join(LINK_DIR).join("com.example.editor");
        fs::create_dir_all(&d).unwrap();
        std::env::set_var("NOVEL_IME_STATE", dir.join("state.json"));
        let at = |back: i64| (Local::now().fixed_offset() - chrono::Duration::seconds(back)).to_rfc3339();
        let notice = |uid: &str, back: i64| {
            fs::write(d.join("context.json"), json!({"v": 1, "id": uid, "title": uid, "at": at(back)}).to_string()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        fs::write(d.join("app.json"), json!({"v": 1, "appId": "com.example.editor", "processes": ["Editor.exe"], "at": at(0)}).to_string()).unwrap();
        let why = |p: &mut Picker, app: &str, m: &str, t: &str| { let k = p.decide(Some(app), None, m, t); (k.why, k.work.map(|w| w.title).unwrap_or_default()) };
        let hand = |t: &str| ("手", t.to_string());
        let mut p = Picker::default();
        // このバージョンにする前に選んだ物は、どのアプリにも結びつけない
        let old = at(86400);
        assert_ne!(why(&mut p, "notepad.exe", "前の", &old).0, "手");
        // 選んだあとに初めて打ったアプリの物。ほかのアプリでは効かず、戻れば効く（エンジンが起き直しても）
        let t1 = at(5);
        assert_eq!(why(&mut p, "notepad.exe", "甲", &t1), hand("甲"));
        assert_ne!(why(&mut p, "chrome.exe", "甲", &t1).0, "手");
        assert_eq!(why(&mut Picker::default(), "Notepad.exe", "甲", &t1), hand("甲"));
        // 別のアプリで別の作品を選んでも、前のアプリの覚えは残る
        let t2 = at(4);
        assert_eq!(why(&mut p, "chrome.exe", "乙", &t2), hand("乙"));
        assert_eq!(why(&mut p, "notepad.exe", "乙", &t2), hand("甲"));
        // 作品なしを選ぶと、そのあとに打ったアプリの覚えだけが消える
        let t3 = at(3);
        assert_ne!(why(&mut p, "notepad.exe", "", &t3).0, "手");
        assert_eq!(why(&mut p, "chrome.exe", "", &t3), hand("乙"));
        // 名乗ったアプリ：同じ作品の知らせが時刻だけ新しくなっても、手が勝つ。違う作品を知らせたら、そちらへ
        notice("e1", 2);
        let t4 = at(2);
        assert_eq!(why(&mut p, "Editor.exe", "丙", &t4), hand("丙"));
        notice("e1", 0);
        assert_eq!(why(&mut p, "Editor.exe", "丙", &t4), hand("丙"));
        notice("e2", 0);
        assert_eq!(why(&mut p, "Editor.exe", "丙", &t4), ("連携", "e2".to_string()));
        notice("e1", 0);
        assert_eq!(why(&mut p, "Editor.exe", "丙", &t4), ("連携", "e1".to_string()), "消えた覚えは戻らない");
        std::env::remove_var("NOVEL_IME_STATE");
        let _ = fs::remove_dir_all(&dir);
    }

    /// 疎結合（案 6章）：統合の名前を1つも使わないアプリだけで、作品の一覧・いまの作品・最後の作品が動く。両方あれば新しい方が勝つ
    #[test]
    fn an_app_with_plain_field_names_works_alone_and_wins_over_the_old_list() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rittoku-test-plain-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let d = dir.join(LINK_DIR).join("com.example.editor");
        fs::create_dir_all(&d).unwrap();
        std::env::set_var("NOVEL_IME_STATE", dir.join("state.json"));
        let now = Local::now().to_rfc3339();
        fs::write(d.join("app.json"), json!({"v": 1, "appId": "com.example.editor", "processes": ["Editor.exe"], "at": now}).to_string()).unwrap();
        fs::write(d.join("context.json"), json!({"v": 1, "id": "e1", "title": "書類", "folder": "C:/d/書類", "at": now}).to_string()).unwrap();
        fs::write(d.join("works.json"), json!({"v": 1, "works": [{"id": "e1", "title": "書類"}, {"id": "e2", "workUid": "前", "title": "二つ目"}]}).to_string()).unwrap();
        let mut p = Picker::default();
        let k = p.decide(Some("Editor.exe"), None, "", "");
        assert_eq!((k.why, k.work.as_ref().map(|w| (w.uid.as_str(), w.dir.clone()))), ("連携", Some(("e1", Some(PathBuf::from("C:/d/書類"))))));
        assert!(dir.join(LAST_WORK).is_file() && !dir.join("last-integration-work.json").exists());
        assert_eq!(p.works().iter().map(|w| w.uid.as_str()).collect::<Vec<_>>(), ["e1", "e2"], "id があれば workUid より先");
        // 前の形の一覧は、新しい方に無い作品だけを足す
        fs::write(dir.join("integration-works.json"), json!({"v": 1, "works": [{"workUid": "e1", "title": "前の題"}, {"workUid": "o1", "title": "前だけ"}]}).to_string()).unwrap();
        let mut p = Picker::default();
        assert_eq!(p.works().iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["書類", "二つ目", "前だけ"]);
        std::env::remove_var("NOVEL_IME_STATE");
        let _ = fs::remove_dir_all(&dir);
    }

    /// アプリ連動の口の段2（案 5.1）：確定の知らせは、`連携\許す.json` で `commit` を許された口のうち、
    /// 打ったときの前面のプロセスを名乗った口にだけ送る。許す.json が無ければどこにも送らない
    #[test]
    fn commit_notices_go_only_to_granted_links_of_the_typing_process() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rittoku-test-grant-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("NOVEL_IME_STATE", dir.join("state.json"));
        let app = |id: &str, procs: Value| {
            let d = dir.join("連携").join(id);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("app.json"), json!({"v": 1, "appId": id, "processes": procs}).to_string()).unwrap();
        };
        app("com.example.editor", json!(["Editor.exe"]));
        app("com.example.other", json!(["Editor.exe", "Other.exe"]));
        let mut p = Picker::default();
        assert!(p.commit_targets("Editor.exe").is_empty(), "許す.json が無ければ送らない");
        let grants = |g: Value| fs::write(dir.join("連携").join("許す.json"), json!({"v": 1, "grants": g}).to_string()).unwrap();
        grants(json!({"com.example.editor": ["commit"], "com.example.other": ["context"]}));
        assert_eq!(p.commit_targets("Editor.exe"), vec!["com.example.editor".to_string()], "commit を許された口だけ");
        assert_eq!(p.commit_targets(r"C:\Program Files\Editor\EDITOR.EXE"), vec!["com.example.editor".to_string()], "道と大文字小文字によらない");
        assert!(p.commit_targets("Other.exe").is_empty(), "許されていない口");
        assert!(p.commit_targets("notepad.exe").is_empty(), "どの口も名乗らないプロセス");
        assert!(p.commit_targets("").is_empty());
        std::thread::sleep(std::time::Duration::from_millis(30));
        grants(json!({"com.example.editor": ["commit"], "novel-ai-assistant": ["commit"], "com.example.missing": ["commit"]}));
        assert_eq!(p.commit_targets("Code.exe"), vec!["novel-ai-assistant".to_string()], "統合の前の形の名乗り（Code.exe）も許せる");
        assert!(p.commit_targets("Missing.exe").is_empty(), "名乗りの無い口は許されていても送らない");
        assert!(p.granted("com.example.editor", "commit") && !p.granted("com.example.other", "commit") && !p.granted("com.example.missing", "commit"));
        fs::write(dir.join("連携").join("許す.json"), r#"{"v":2,"grants":{"com.example.editor":["commit"]}}"#).unwrap();
        assert!(p.commit_targets("Editor.exe").is_empty(), "v が 1 でない許す.json は読まない");
        let _ = fs::remove_dir_all(&dir);
    }

    /// 投稿サイト：題名の言葉をいくつも求める決まりと、
    /// 題名に入っている作品の名前で当てる `titled`。題名の字はどこにも書かない
    #[test]
    fn a_posting_site_page_picks_by_its_title() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("novel-ime-test-titled-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("NOVEL_IME_STATE", dir.join("state.json"));
        fs::write(dir.join("integration-works.json"), json!({"v": 1, "works": [
            {"workUid": "u1", "title": "星の海", "workDir": "C:/n/星の海"},
            {"workUid": "u2", "title": "星の海の果て", "workDir": "C:/n/hate"},
            {"workUid": "u3", "title": "灯", "workDir": "C:/n/akari-dir"}]}).to_string()).unwrap();
        fs::write(dir.join("last-integration-work.json"), json!({"v": 1, "workUid": "u3", "title": "灯", "workDir": "C:/n/akari-dir"}).to_string()).unwrap();
        fs::write(dir.join("app-dictionaries.json"), json!({"v": 1, "default": "app", "rules": [
            {"app": "chrome.exe", "title": ["カクヨム", "感想"], "use": "app"},
            {"app": "chrome.exe", "title": ["カクヨム", "編集"], "use": "titled"},
            {"app": "chrome.exe", "title": "小説家になろう", "use": "titled"}]}).to_string()).unwrap();
        let mut p = Picker::default();
        let uid = |p: &mut Picker, t: &str| {
            let k = p.decide(Some("chrome.exe"), Some(t), "", "");
            (k.work.map(|w| w.uid), k.why)
        };
        assert_eq!(uid(&mut p, "星の海の果て - 第3話を編集 - カクヨム"), (Some("u2".into()), "題名の作品"), "長い名前を先に");
        assert_eq!(uid(&mut p, "星の海 - エピソードを編集 - カクヨム"), (Some("u1".into()), "題名の作品"));
        // 感想のページ：作品の語は出さない（そのアプリの学習）
        assert_eq!(uid(&mut p, "星の海への感想 - カクヨム").0, None);
        // 言葉が片方だけ（サイトの名前だけ）：決まりに合わない、既定の app
        assert_eq!(uid(&mut p, "星の海 - カクヨム").0, None);
        // 題名に作品の名前が無い：最後の作品
        assert_eq!(uid(&mut p, "新しいエピソード - 編集 - カクヨム"), (Some("u3".into()), "最後の作品"));
        // 1字の名前（灯）は題名から当てない
        assert_eq!(uid(&mut p, "灯 - 小説家になろう"), (Some("u3".into()), "最後の作品"));
        // フォルダーの名前でも当たる
        assert_eq!(uid(&mut p, "akari-dir 小説家になろう").0, Some("u3".into()));
        let _ = fs::remove_dir_all(&dir);
    }
}
