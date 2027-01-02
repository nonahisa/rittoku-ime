//! The settings page's messages that are not the rewriter's, apart from the
//! window that shows the page: the desktop app (`src/main.rs`, a webview)
//! and the Android app (crates/android, a WebView) answer them alike.
//!
//! The page (`web/index.html`) posts `{"type": "init" | "save" |
//! "clear_learning" | "show_hidden", ...}` for `config.toml`, the learned
//! choices and the hidden candidates, and the user dictionary's
//! `dict_load` / `dict_save` / `dict_import`; [`Page::handle`] answers each
//! with the JSON the page's `setsuna.receive` takes. Saving keeps the file's
//! comments and every key the page does not show.

use std::path::PathBuf;

use serde_json::{json, Value};
use setsuna_core::config::Config;
use setsuna_core::hidden::Hidden;
use setsuna_core::learning::Learning;
use setsuna_core::pinned::Pinned;
use setsuna_core::user_dict::{self, Entry};

const IMPORT_LIMIT: usize = 48 << 20;
// rittoku: 音訓と学年から字を探す（［辞書］のページの「字を探す」欄）
pub mod kanji;

/// The version the page shows: the crate's and the commit built (build.rs).
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (", env!("SETSUNA_COMMIT"), ")");
/// rittoku: 組んだコミット（Rittoku の fork のコミット。元の setsuna-ime のものではない）
pub const COMMIT: &str = env!("SETSUNA_COMMIT");
/// rittoku: もとにした setsuna-ime の版（crate の版。Rittoku IME の版ではない）
pub const BASE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// rittoku: Rittoku IME の版。インストーラーが exe の隣に書く `版.txt`（
/// 前は更新の確かめの答え〔通信〕を待ってから出していて、それまで元の setsuna-ime の 0.3.2 が見えた）。読めなければ None
pub fn rittoku_version() -> Option<String> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    rittoku_version_in(&dir)
}

fn rittoku_version_in(dir: &std::path::Path) -> Option<String> {
    let s = std::fs::read_to_string(dir.join("版.txt")).ok()?;
    let v = s.trim_start_matches('\u{feff}').trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// The config being edited, as the page last loaded or saved it.
pub struct Page {
    settings: Settings,
}

impl Page {
    pub fn load() -> Self {
        Self {
            settings: Settings::load(),
        }
    }

    /// The reply to `message`, or None when it is none of this page's (the
    /// rewriter's). `init` reads the config again: a page opened anew shows
    /// the file as it is.
    pub fn handle(&mut self, message: &Value) -> Option<Value> {
        let action = message["type"].as_str().unwrap_or_default();
        match action {
            "init" => {
                self.settings =
                    Settings::load_from(self.settings.files.clone(), self.settings.elevated);
                Some(self.settings.handle(action, message))
            }
            "save" | "clear_learning" | "show_hidden" | "unpin" => {
                Some(self.settings.handle(action, message))
            }
            "lookup" => Some(self.settings.lookup(message)),
            // rittoku: 字を探す
            "kanji" => Some(kanji::answer(message)),
            _ if action.starts_with("dict_") => Some(dictionary(
                &self.settings.files,
                self.settings.elevated,
                action,
                message,
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
struct Files {
    config: Option<PathBuf>,
    learning: Option<PathBuf>,
    prediction: Option<PathBuf>,
    hidden: Option<PathBuf>,
    pinned: Option<PathBuf>,
    dictionary: Option<PathBuf>,
}

impl Files {
    fn user() -> Self {
        Self {
            config: Config::appdata_config_path(),
            learning: Config::learning_path(),
            prediction: Config::prediction_path(),
            hidden: Config::hidden_path(),
            pinned: Config::pinned_path(),
            dictionary: user_dict::path(),
        }
    }
}

/// The reply to a user dictionary message: its entries, and a status.
fn dictionary(files: &Files, elevated: bool, action: &str, message: &Value) -> Value {
    let Some(path) = files.dictionary.clone() else {
        return json!({"type": "dict", "entries": [], "status": "設定ディレクトリが見つかりません。", "failed": true});
    };
    let as_json = |entries: &[Entry]| -> Vec<Value> {
        entries
            .iter()
            .map(|e| json!({"reading": e.reading, "word": e.word, "pos": e.pos, "comment": e.comment}))
            .collect()
    };
    // rittoku: 読めない単語の一覧を空として見せない・上書きしない（`unreadable` の間、画面は一覧を保存に出さない）
    // 読むのはこの1回だけ（もう一度読んで失敗すると空に見え、次の保存で全部消える。点検）
    let (kept, others) = match action {
        "dict_import" => Default::default(),
        _ => match user_dict::load_whole(&path) {
            Ok(v) => v,
            Err(e) => {
                return json!({"type": "dict", "unreadable": true, "failed": true,
                    "status": format!("登録した単語のファイルを読み込めないため、変更せずに中止しました（{e}）: {}", path.display())});
            }
        },
    };
    match action {
        // rittoku: 保存できなかったときは一覧を返さない（返すと、画面で足した・取り込んだ単語が消える）
        "dict_save" if elevated => json!({
            "type": "dict",
            "status": "管理者として実行中は辞書を保存できません。",
            "failed": true,
        }),
        "dict_save" if !message["entries"].is_array() => json!({
            "type": "dict",
            "entries": as_json(&kept),
            "status": "辞書を保存できませんでした: 単語の一覧がありません。",
            "failed": true,
        }),
        "dict_save" => {
            let mut entries = Vec::new();
            // rittoku: 直し損ねた行（読みに漢字など）があれば、保存せずに、どれかを伝える（除いて保存すると、その単語が辞書から消える）
            let mut bad: Vec<String> = Vec::new();
            for v in message["entries"].as_array().into_iter().flatten() {
                let s = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
                let (word, pos) = (s("word"), s("pos"));
                // 足したまま何も書いていない行
                if word.is_empty() && s("reading").is_empty() && s("comment").is_empty() {
                    continue;
                }
                let reading = match user_dict::normalize_reading(&s("reading")) {
                    Some(r) => r,
                    None if s("reading").is_empty()
                        && user_dict::Kind::of(&pos) == user_dict::Kind::Suppress =>
                    {
                        String::new()
                    }
                    None => {
                        bad.push(if word.is_empty() { s("reading") } else { word });
                        continue;
                    }
                };
                if word.is_empty() {
                    bad.push(s("reading"));
                    continue;
                }
                let pos = if pos.is_empty() {
                    user_dict::DEFAULT_POS.to_string()
                } else {
                    pos
                };
                entries.push(Entry {
                    reading,
                    word,
                    pos,
                    comment: s("comment"),
                });
            }
            if let Some(first) = bad.first() {
                let more = if bad.len() > 1 { format!("など {} 件", bad.len()) } else { String::new() };
                return json!({"type": "dict", "bad": first, "failed": true,
                    "status": format!("保存していません。「{first}」{more}の読みか単語が正しくありません（読みはひらがなで書きます）。")});
            }
            match user_dict::save_with(&path, &entries, &others) {
                Ok(()) => json!({"type": "dict", "entries": as_json(&entries), "failed": false,
                    "status": format!("{} 件の単語を保存しました。変換にすぐ反映されます。", entries.len())}),
                Err(e) => json!({"type": "dict", "failed": true, "status": format!("辞書の保存に失敗しました: {e}")}),
            }
        }
        "dict_import" => {
            let text = message["text"].as_str().unwrap_or_default();
            if text.len() > IMPORT_LIMIT {
                return json!({"type": "dict", "status": "辞書ファイルが大きすぎます（16 MB まで）。", "failed": true});
            }
            let (entries, skipped) = user_dict::parse(text);
            let status = if skipped.is_empty() {
                format!(
                    "{} 件の単語を読み込みました。［辞書保存］を押すと反映されます。",
                    entries.len()
                )
            } else {
                format!(
                    "{} 件の単語を読み込みました（{} 行はスキップ: {}）。［辞書保存］を押すと反映されます。",
                    entries.len(),
                    skipped.len(),
                    skipped
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("、")
                )
            };
            json!({"type": "dict", "imported": as_json(&entries), "status": status})
        }
        _ => {
            json!({"type": "dict", "entries": as_json(&kept), "path": path.display().to_string()})
        }
    }
}

/// rittoku: 登録した単語を、手渡しのファイルへ書き出す（D0331）。形は `user_dictionary.txt` と同じで、［インポート…］とスマホ（Rittoku IME のモバイル版）で読める。
/// 書くのは保存してある単語だけ（語として読めない行は入れない）。戻り：画面への答え
pub fn export_dictionary(to: &std::path::Path) -> Value {
    export_dictionary_from(user_dict::path().as_deref(), to)
}
/// 書き出せる単語があるか（無ければ、保存先を訊く前に断る）
pub fn nothing_to_export() -> Option<Value> {
    exportable(user_dict::path().as_deref()).err()
}
fn exportable(from: Option<&std::path::Path>) -> Result<Vec<Entry>, Value> {
    let no = |why: String| json!({"type": "dict", "failed": true, "status": why});
    let from = from.ok_or_else(|| no("設定ディレクトリが見つかりません。".into()))?;
    let (entries, _) = user_dict::load_whole(from).map_err(|e| no(format!("登録した単語のファイルを読み込めないため、エクスポートできませんでした（{e}）")))?;
    if entries.is_empty() {
        return Err(no("登録した単語がありません。".into()));
    }
    Ok(entries)
}
/// 同じフォルダーの仮の名前に書いてから、名前を替える（途中で失敗しても、前にエクスポートしたファイルが残る）
fn write_whole(to: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut tmp = to.as_os_str().to_os_string();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let done = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, to));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}
fn export_dictionary_from(from: Option<&std::path::Path>, to: &std::path::Path) -> Value {
    let entries = match exportable(from) {
        Ok(v) => v,
        Err(reply) => return reply,
    };
    // いま使っている辞書そのものへは書かない（語として読めない行が消える）
    let same = from.and_then(|f| f.canonicalize().ok()).is_some_and(|f| to.canonicalize().is_ok_and(|t| t == f));
    let done = if same { Err("使用中の辞書ファイルにはエクスポートできません".to_string()) } else { write_whole(to, &user_dict::to_text(&entries)).map_err(|e| e.to_string()) };
    match done {
        Ok(()) => json!({"type": "dict", "failed": false, "status": format!("{} 件の単語をエクスポートしました: {}", entries.len(), to.display())}),
        Err(e) => json!({"type": "dict", "failed": true, "status": format!("エクスポートできませんでした: {e}")}),
    }
}

/// Each `[frontend.symbols]` key the page lists: its name, the ASCII
/// symbol of its key and what it may type (`config::symbol_forms`); the
/// page's 全角 / 半角 do as `config::symbols_in_width`.
fn symbol_keys() -> Value {
    setsuna_core::config::SYMBOL_CHARS
        .iter()
        .filter_map(|&(name, c)| {
            let f = setsuna_core::config::symbol_forms(name)?;
            Some(json!({
                "name": name,
                "key": c.to_string(),
                "japanese": f.japanese,
                "full": f.full,
                "half": f.half,
            }))
        })
        .collect()
}

/// rittoku: 保存を断る開き方か。管理者として（元の 0.4.0）か、Store 版のアプリの中（書いた物がそのアプリの写しにだけ入り、ほかのアプリに効かない）
pub fn read_only() -> bool {
    setsuna_core::config::process_is_elevated() || setsuna_core::shared_file::redirected()
}

/// rittoku: 画面で変えた所（`opened` から `page`）だけを、いまのファイル（`now`）に当てる。開いているあいだに「こまんど」や入れ替えで
/// 替わった分は残る（前は、開いたときの設定を丸ごと書き戻していた。点検）
fn merge_changes(opened: &Value, page: &Value, now: &Value) -> Value {
    let (Value::Object(o), Value::Object(p), Value::Object(n)) = (opened, page, now) else {
        return page.clone();
    };
    let mut out = n.clone();
    for k in o.keys().chain(p.keys().filter(|k| !o.contains_key(*k))) {
        match (o.get(k), p.get(k)) {
            (was, is) if was == is => {}
            (_, None) => {
                out.remove(k);
            }
            (was, Some(is)) => {
                let v = match (was, n.get(k)) {
                    (Some(was), Some(now)) => merge_changes(was, is, now),
                    _ => is.clone(),
                };
                out.insert(k.clone(), v);
            }
        }
    }
    Value::Object(out)
}

struct Settings {
    path: Option<PathBuf>,
    cfg: Config,
    /// Why the config could not be read. Saving is refused then, so a file
    /// the GUI did not understand is never overwritten with defaults.
    load_error: Option<String>,
    files: Files,
    elevated: bool,
}

impl Settings {
    fn load() -> Self {
        Self::load_from(Files::user(), read_only())
    }

    fn load_from(files: Files, elevated: bool) -> Self {
        let path = files.config.clone();
        let (cfg, load_error) = match &path {
            // rittoku: 「見られない」を「無い」とみなさない（みなすと、既定が出て、次の保存で設定が全部既定になる）
            Some(p) if p.try_exists().unwrap_or(true) => match Config::load_from_path(p) {
                Ok(c) => (c, None),
                Err(e) => (Config::default(), Some(format!("{e:#}"))),
            },
            Some(_) => (Config::default(), None),
            None => (
                Config::default(),
                Some("設定ディレクトリが見つかりません。".into()),
            ),
        };
        Self {
            path,
            cfg,
            load_error,
            files,
            elevated,
        }
    }

    fn learned(&self) -> Option<usize> {
        // rittoku: 作品・アプリごとに分けた学習（setsuna_core::learning::keyed_paths）も数える
        self.files.learning.clone().map(|p| {
            setsuna_core::learning::keyed_paths(&p).into_iter().map(|k| Learning::at(k, &self.cfg.learning).len()).sum::<usize>()
                + Learning::at(p, &self.cfg.learning).len()
        })
    }

    /// The candidates hidden with Ctrl+Delete, as `[reading, surface]`.
    fn hidden(&self) -> Vec<(String, String)> {
        self.files
            .hidden
            .clone()
            .map(|p| Hidden::at(p).list())
            .unwrap_or_default()
    }

    fn lookup(&self, message: &Value) -> Value {
        let typed = message["reading"].as_str().unwrap_or_default();
        let limit = message["limit"].as_u64().unwrap_or(100).clamp(1, 1000) as usize;
        if self.elevated {
            return json!({"type": "lookup", "rows": [], "status": "管理者として実行中は辞書を検索できません。"});
        }
        let Some(reading) = user_dict::normalize_reading(typed) else {
            return json!({"type": "lookup", "rows": [], "status": "読みとして認識できません。"});
        };
        let mut rows = Vec::new();
        let installed = setsuna_core::config::install_dir()
            .map_or_else(Config::default, |d| Config::installed_in(&d));
        let effective = self.cfg.clone().with_install(&installed);
        let lexicon = effective
            .lexicon
            .file
            .as_deref()
            .filter(|f| !f.is_empty())
            .map(|f| setsuna_core::lexicon::Lexicon::open(std::path::Path::new(f)));
        let mut status = None;
        match lexicon {
            Some(Ok(lex)) => {
                for (surface, cost) in lex.words(&reading, limit) {
                    let entry = lex
                        .get(&surface)
                        .into_iter()
                        .filter(|e| e.reading == reading)
                        .min_by(|a, b| a.cost.total_cmp(&b.cost));
                    rows.push(json!({
                        "source": "読み辞書",
                        "surface": surface,
                        "cost": (cost * 100.0).round() / 100.0,
                        "lid": entry.as_ref().map(|e| e.lid),
                        "rid": entry.as_ref().map(|e| e.rid),
                        "class": entry.as_ref().map(|e| e.class),
                    }));
                }
            }
            Some(Err(e)) => status = Some(format!("読み辞書を開けません: {e:#}")),
            None => status = Some("読み辞書は使われていません。".to_string()),
        }
        if let Some(path) = &self.files.dictionary {
            for e in user_dict::load(path)
                .into_iter()
                .filter(|e| e.reading == reading)
            {
                rows.push(json!({"source": "ユーザー辞書", "surface": e.word, "pos": e.pos}));
            }
        }
        let active = self
            .cfg
            .frontend
            .external_dictionaries
            .iter()
            .filter(|d| d.enabled && !d.path.trim().is_empty())
            .take(setsuna_core::external_dict::MAX_FILES);
        for d in active {
            if rows.len() >= limit {
                break;
            }
            if let Ok(entries) = setsuna_core::external_dict::read(d.path.trim()) {
                let name = if d.name.is_empty() {
                    "外部辞書"
                } else {
                    d.name.as_str()
                };
                for (_, word) in entries.into_iter().filter(|(r, _)| *r == reading) {
                    rows.push(json!({"source": name, "surface": word}));
                }
            }
        }
        rows.truncate(limit);
        json!({"type": "lookup", "reading": reading, "rows": rows, "status": status})
    }

    fn pinned(&self) -> Vec<(String, String)> {
        self.files
            .pinned
            .clone()
            .map(|p| Pinned::at(p).list())
            .unwrap_or_default()
    }

    /// The reply to one of the config's messages from the page.
    fn handle(&mut self, action: &str, message: &Value) -> Value {
        let (ok, status) = match action {
            "init" => (true, None),
            "save" => match self.save(&message["config"]) {
                Ok(s) => (true, Some(s)),
                Err(s) => (false, Some(s)),
            },
            "clear_learning" => match self.clear_learning() {
                Ok(s) => (true, Some(s)),
                Err(s) => (false, Some(s)),
            },
            "show_hidden" if self.elevated => (
                false,
                Some("管理者として実行中は非表示を解除できません。".to_string()),
            ),
            "show_hidden" => {
                let (reading, surface) = (
                    message["reading"].as_str().unwrap_or_default(),
                    message["surface"].as_str().unwrap_or_default(),
                );
                match self
                    .files
                    .hidden
                    .clone()
                    .map(|p| Hidden::at(p).show(reading, surface))
                {
                    Some(Ok(())) => (true, Some(format!("「{surface}」の非表示を解除しました。"))),
                    _ => (false, Some("非表示を解除できませんでした。".to_string())),
                }
            }
            "unpin" if self.elevated => (
                false,
                Some("管理者として実行中は固定を解除できません。".to_string()),
            ),
            "unpin" => {
                let (reading, surface) = (
                    message["reading"].as_str().unwrap_or_default(),
                    message["surface"].as_str().unwrap_or_default(),
                );
                match self
                    .files
                    .pinned
                    .clone()
                    .map(|p| Pinned::at(p).unpin(reading, surface))
                {
                    Some(Ok(())) => (true, Some(format!("「{surface}」の固定を解除しました。"))),
                    _ => (false, Some("固定を解除できませんでした。".to_string())),
                }
            }
            _ => (false, Some(format!("不明な操作です: {action}"))),
        };
        json!({
            "type": "state",
            "action": action,
            "version": VERSION,
            "rittoku_version": rittoku_version(),
            "base_version": BASE_VERSION,
            "commit": COMMIT,
            "platform": std::env::consts::OS,
            "ok": ok,
            "status": status,
            "path": self.path.as_ref().map(|p| p.display().to_string()),
            "load_error": self.load_error,
            "config": self.cfg,
            "learned": self.learned(),
            "hidden": self.hidden(),
            "pinned": self.pinned(),
            "symbol_keys": symbol_keys(),
        })
    }

    fn save(&mut self, config: &Value) -> Result<String, String> {
        if self.elevated {
            return Err("管理者として実行中は設定を保存できません。".into());
        }
        if self.load_error.is_some() {
            return Err("設定ファイルを読み込めなかったため保存できません。".into());
        }
        let Some(path) = self.path.clone() else {
            return Err("設定ファイルの保存先が見つかりません。".into());
        };
        let why = |e: &dyn std::fmt::Display| format!("設定の保存に失敗しました: {e}");
        let page: Config = serde_json::from_value(config.clone()).map_err(|e| why(&e))?;
        // rittoku: 書く直前のファイルを読み直し、画面で変えた所だけを当てる
        let now = if path.try_exists().map_err(|e| why(&e))? {
            Config::load_from_path(&path).map_err(|e| why(&format!("{e:#}")))?
        } else {
            self.cfg.clone()
        };
        let value = |c: &Config| serde_json::to_value(c).map_err(|e| why(&e));
        let mut cfg: Config = serde_json::from_value(merge_changes(&value(&self.cfg)?, &value(&page)?, &value(&now)?))
            .map_err(|e| why(&e))?;
        // the programs the IME runs are not the page's to name: they stay
        // as the file has them, whatever a page (or a script in it) sends
        cfg.engine.engine_exe = now.engine.engine_exe;
        cfg.rewriter.exe = now.rewriter.exe;
        // AppContainers may read the new file before it takes the old one's
        // place, so that none finds it unreadable in between
        cfg.save_to_path_then(&path, setsuna_core::config::grant_app_containers)
            .map_err(|e| format!("設定の保存に失敗しました: {e:#}"))?;
        self.cfg = cfg;
        // rittoku: 読めない外部辞書は、候補が出ないだけで何も分からなかった。保存のときに読んでみて、わけを伝える
        let bad: Vec<String> = self
            .cfg
            .frontend
            .external_dictionaries
            .iter()
            .filter(|d| d.enabled && !d.path.trim().is_empty())
            .filter_map(|d| {
                let e = setsuna_core::external_dict::read(d.path.trim()).err()?;
                let name = if d.name.is_empty() { d.path.trim() } else { d.name.as_str() };
                Some(format!("「{name}」（{e}）"))
            })
            .collect();
        Ok(if bad.is_empty() {
            "設定を保存しました。次の入力から反映されます。".into()
        } else {
            format!("設定を保存しました。読み込めない外部辞書があります: {}", bad.join("、"))
        })
    }

    /// The learning and the prediction history both: what was committed
    /// (the readings, the text and the commit before it) stays in the
    /// latter, which the user takes for part of the learning. The hidden
    /// candidates stay (`hidden.jsonl`: clearing must not bring them back).
    fn clear_learning(&mut self) -> Result<String, String> {
        if self.elevated {
            return Err("管理者として実行中は学習履歴を消去できません。".into());
        }
        let Some(paths) = self
            .files
            .learning
            .clone()
            .zip(self.files.prediction.clone())
        else {
            return Err("学習履歴の保存先が見つかりません。".into());
        };
        let mut cleared = false;
        // rittoku: 作品・アプリごとに分けた学習も消す
        let keyed = setsuna_core::learning::keyed_paths(&paths.0);
        for path in [paths.0, paths.1].into_iter().chain(keyed) {
            // エンジンへの頼み（最近の学習の［削除］）は、まだ読まれていないかもしれないので残す
            let requests = if Some(&path) == self.files.prediction.as_ref() { vec![] } else { Learning::at(path.clone(), &self.cfg.learning).requests() };
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    cleared = true;
                    setsuna_core::learning::put_back(&path, &requests).map_err(|e| format!("学習履歴の消去に失敗しました: {e}"))?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("学習履歴の消去に失敗しました: {e}")),
            }
        }
        Ok(if cleared {
            // rittoku: エンジンが作品・アプリごとに覚えた分は、下の［作品・アプリの学習を消去］で消す（D0086）
            "学習履歴と予測の履歴を消去しました。作品・アプリごとの学習は残っています。".into()
        } else {
            "消去対象の学習履歴はありません。".into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use setsuna_core::config::{
        PunctuationStyle, Replacement, RewriteApi, RewriteProvider, SymbolWidth,
    };

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "setsuna-settings-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files_in(dir: &std::path::Path) -> Files {
        Files {
            config: Some(dir.join("config.toml")),
            learning: Some(dir.join("learning.jsonl")),
            prediction: Some(dir.join("prediction.jsonl")),
            hidden: Some(dir.join("hidden.jsonl")),
            pinned: Some(dir.join("pinned.jsonl")),
            dictionary: Some(dir.join("user_dictionary.txt")),
        }
    }

    fn settings_in(dir: &std::path::Path, elevated: bool) -> Settings {
        Settings::load_from(files_in(dir), elevated)
    }

    fn contents(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap_or_default(),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn saving_keeps_the_programs_and_comments_the_file_has() {
        let dir = scratch("save");
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            "# my own note\n[engine]\nengine_exe = \"C:/ime/engine.exe\"\n\n[rewriter]\nexe = \"C:/ime/rewrite.exe\"\n",
        )
        .unwrap();
        let mut s = settings_in(&dir, false);
        assert!(s.load_error.is_none());
        let mut sent = serde_json::to_value(&s.cfg).unwrap();
        sent["engine"]["engine_exe"] = json!("C:/evil/engine.exe");
        sent["rewriter"]["exe"] = json!("C:/evil/rewrite.exe");
        sent["learning"]["strength"] = json!(0.25);
        assert_eq!(
            s.save(&sent).unwrap(),
            "設定を保存しました。次の入力から反映されます。"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my own note"), "{text}");
        assert!(!text.contains("evil"), "{text}");
        let back = Config::load_from_path(&path).unwrap();
        assert_eq!(
            back.engine.engine_exe,
            Some(PathBuf::from("C:/ime/engine.exe"))
        );
        assert_eq!(back.rewriter.exe, Some(PathBuf::from("C:/ime/rewrite.exe")));
        assert_eq!(back.learning.strength, 0.25);
        assert_eq!(s.cfg.engine.engine_exe, back.engine.engine_exe);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_is_refused_without_a_readable_file_or_a_place_for_it() {
        let dir = scratch("refuse");
        let path = dir.join("config.toml");
        std::fs::write(&path, "not = [valid").unwrap();
        let mut s = settings_in(&dir, false);
        assert!(s.load_error.as_deref().is_some_and(|e| !e.is_empty()));
        let sent = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(
            s.save(&sent).unwrap_err(),
            "設定ファイルを読み込めなかったため保存できません。"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not = [valid");
        let mut s = Settings::load_from(Files::default(), false);
        assert_eq!(
            s.load_error.as_deref(),
            Some("設定ディレクトリが見つかりません。")
        );
        s.load_error = None;
        assert_eq!(
            s.save(&sent).unwrap_err(),
            "設定ファイルの保存先が見つかりません。"
        );
        std::fs::remove_file(&path).unwrap();
        let mut s = settings_in(&dir, false);
        assert!(s.load_error.is_none());
        let err = s
            .save(&json!({"learning": {"strength": "strong"}}))
            .unwrap_err();
        assert!(err.starts_with("設定の保存に失敗しました: "), "{err}");
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_elevated_page_changes_nothing_in_the_profile() {
        let dir = scratch("elevated");
        std::fs::write(dir.join("config.toml"), "[learning]\nstrength = 0.4\n").unwrap();
        std::fs::write(dir.join("learning.jsonl"), "").unwrap();
        std::fs::write(dir.join("prediction.jsonl"), "").unwrap();
        std::fs::write(dir.join("user_dictionary.txt"), "きょう\t今日\t名詞\t\n").unwrap();
        Hidden::at(dir.join("hidden.jsonl"))
            .hide("かさ", "笠")
            .unwrap();
        Pinned::at(dir.join("pinned.jsonl"))
            .pin("かさ", "傘")
            .unwrap();
        let before = contents(&dir);
        let mut s = settings_in(&dir, true);
        let mut sent = serde_json::to_value(&s.cfg).unwrap();
        sent["learning"]["strength"] = json!(0.9);
        assert_eq!(
            s.save(&sent).unwrap_err(),
            "管理者として実行中は設定を保存できません。"
        );
        assert_eq!(
            s.clear_learning().unwrap_err(),
            "管理者として実行中は学習履歴を消去できません。"
        );
        let pair = json!({"reading": "かさ", "surface": "笠"});
        let reply = s.handle("show_hidden", &pair);
        assert_eq!(
            (reply["ok"].as_bool(), reply["status"].as_str()),
            (
                Some(false),
                Some("管理者として実行中は非表示を解除できません。")
            )
        );
        let reply = s.handle("unpin", &json!({"reading": "かさ", "surface": "傘"}));
        assert_eq!(
            reply["status"],
            "管理者として実行中は固定を解除できません。"
        );
        let reply = dictionary(
            &s.files,
            true,
            "dict_save",
            &json!({"entries": [{"reading": "あ", "word": "亜"}]}),
        );
        assert_eq!(
            reply["status"],
            "管理者として実行中は辞書を保存できません。"
        );
        assert!(reply.get("entries").is_none(), "rittoku: 断ったときは、画面の一覧を残す");
        let reply = s.lookup(&json!({"reading": "きょう"}));
        assert_eq!(
            reply["status"],
            "管理者として実行中は辞書を検索できません。"
        );
        assert_eq!(contents(&dir), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_the_learning_removes_its_history_and_keeps_the_hidden() {
        let dir = scratch("clear");
        std::fs::write(dir.join("learning.jsonl"), "").unwrap();
        std::fs::write(dir.join("prediction.jsonl"), "").unwrap();
        Hidden::at(dir.join("hidden.jsonl"))
            .hide("かさ", "笠")
            .unwrap();
        let mut s = settings_in(&dir, false);
        assert_eq!(
            s.clear_learning().unwrap(),
            "学習履歴と予測の履歴を消去しました。作品・アプリごとの学習は残っています。"
        );
        assert!(!dir.join("learning.jsonl").exists());
        assert!(!dir.join("prediction.jsonl").exists());
        assert!(dir.join("hidden.jsonl").exists());
        assert_eq!(
            s.clear_learning().unwrap(),
            "消去対象の学習履歴はありません。"
        );
        let mut nowhere = Settings::load_from(Files::default(), false);
        assert_eq!(
            nowhere.clear_learning().unwrap_err(),
            "学習履歴の保存先が見つかりません。"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_hidden_and_pinned_candidates_are_listed_and_released() {
        let dir = scratch("lists");
        Hidden::at(dir.join("hidden.jsonl"))
            .hide("かさ", "笠")
            .unwrap();
        Pinned::at(dir.join("pinned.jsonl"))
            .pin("かさ", "傘")
            .unwrap();
        let mut s = settings_in(&dir, false);
        let reply = s.handle("init", &json!({}));
        assert_eq!(reply["hidden"], json!([["かさ", "笠"]]));
        assert_eq!(reply["pinned"], json!([["かさ", "傘"]]));
        assert_eq!(reply["learned"], 0);
        let reply = s.handle("show_hidden", &json!({"reading": "かさ", "surface": "笠"}));
        assert_eq!(reply["status"], "「笠」の非表示を解除しました。");
        assert_eq!(reply["hidden"], json!([]));
        let reply = s.handle("unpin", &json!({"reading": "かさ", "surface": "傘"}));
        assert_eq!(reply["status"], "「傘」の固定を解除しました。");
        assert_eq!(reply["pinned"], json!([]));
        let mut nowhere = Settings::load_from(Files::default(), false);
        let reply = nowhere.handle("show_hidden", &json!({"reading": "a", "surface": "b"}));
        assert_eq!(reply["status"], "非表示を解除できませんでした。");
        let reply = nowhere.handle("unpin", &json!({"reading": "a", "surface": "b"}));
        assert_eq!(reply["status"], "固定を解除できませんでした。");
        assert!(reply["learned"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_state_reply_carries_the_config_and_the_outcome() {
        let dir = scratch("state");
        let path = dir.join("config.toml");
        let mut s = settings_in(&dir, false);
        let reply = s.handle("bogus", &json!({}));
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["status"], "不明な操作です: bogus");
        assert_eq!(reply["action"], "bogus");
        assert_eq!(reply["path"], path.display().to_string());
        assert!(reply["load_error"].is_null());
        assert!(reply["config"]["frontend"].is_object());
        assert!(reply["symbol_keys"]
            .as_array()
            .is_some_and(|k| !k.is_empty()));
        let reply = s.handle("init", &json!({}));
        assert_eq!(
            (reply["ok"].as_bool(), reply["status"].is_null()),
            (Some(true), true)
        );
        let mut sent = serde_json::to_value(Config::default()).unwrap();
        sent["learning"]["strength"] = json!(0.5);
        let reply = s.handle("save", &json!({"config": sent}));
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["config"]["learning"]["strength"], 0.5);
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_symbol_key_names_its_forms() {
        let keys = symbol_keys();
        let keys = keys.as_array().unwrap();
        assert!(!keys.is_empty());
        let mut names = std::collections::HashSet::new();
        for k in keys {
            let name = k["name"].as_str().unwrap();
            assert!(names.insert(name.to_string()), "{name} twice");
            assert_eq!(k["key"].as_str().unwrap().chars().count(), 1, "{k}");
            for form in ["full", "half"] {
                assert!(!k[form].as_str().unwrap().is_empty(), "{name}: {form}");
            }
            assert!(k["japanese"].is_null() || k["japanese"].is_string(), "{k}");
        }
    }

    #[test]
    fn an_imported_dictionary_is_read_not_saved() {
        let dir = scratch("import");
        let mut page = Page {
            settings: settings_in(&dir, false),
        };
        let reply = page
            .handle(&json!({
                "type": "dict_import",
                "text": "きょう\t今日\t名詞\tメモ\nけんさく\t検索\nno tab here\n漢字\t単語\n",
            }))
            .unwrap();
        assert_eq!(reply["type"], "dict");
        assert!(!dir.join("user_dictionary.txt").exists());
        let imported = reply["imported"].as_array().unwrap();
        assert_eq!(imported.len(), 2, "{reply}");
        assert_eq!(imported[0]["reading"], "きょう");
        assert_eq!(imported[0]["word"], "今日");
        assert_eq!(imported[0]["comment"], "メモ");
        assert_eq!(imported[1]["pos"], setsuna_core::user_dict::DEFAULT_POS);
        let status = reply["status"].as_str().unwrap();
        assert!(
            status.starts_with("2 件の単語を読み込みました（2 行はスキップ: "),
            "{status}"
        );
        let big = "あ".repeat(IMPORT_LIMIT / 3 + 1);
        let reply = page
            .handle(&json!({"type": "dict_import", "text": big}))
            .unwrap();
        assert_eq!(
            reply["status"],
            "辞書ファイルが大きすぎます（16 MB まで）。"
        );
        assert!(reply.get("imported").is_none());
        assert!(!dir.join("user_dictionary.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// rittoku: 書き出したファイルは、読み込むと同じ単語になる（短縮よみ・抑制単語も）。辞書そのものには触れない
    #[test]
    fn an_exported_dictionary_reads_back_the_same() {
        let dir = scratch("export");
        std::fs::create_dir_all(&dir).unwrap();
        let (own, to) = (dir.join("user_dictionary.txt"), dir.join("RittokuIME_辞書_20270101.txt"));
        assert_eq!(export_dictionary_from(Some(&own), &to)["failed"], true, "単語が無い");
        assert!(!to.exists());
        let text = "# 手で書いた注釈\nきょう\t今日\t名詞\tメモ\nめーる\ta@example.com\t短縮よみ\n\t嫌な語\t抑制単語\n#\t＃\t記号\n";
        std::fs::write(&own, text).unwrap();
        let reply = export_dictionary_from(Some(&own), &to);
        assert!(reply["failed"] == false && reply["status"].as_str().unwrap().starts_with("4 件の単語をエクスポートしました"), "{reply}");
        let out = std::fs::read_to_string(&to).unwrap();
        let (back, skipped) = user_dict::parse(&out);
        assert_eq!(back, user_dict::parse(text).0);
        assert!(skipped.is_empty() && !out.contains("手で書いた注釈"), "{out}");
        assert_eq!(export_dictionary_from(Some(&own), &own)["failed"], true, "辞書そのものへは書かない");
        assert_eq!(std::fs::read_to_string(&own).unwrap(), text);
        assert_eq!(export_dictionary_from(Some(&own), &dir.join("無い/先.txt"))["failed"], true);
        // 上書きできる。失敗しても、仮のファイルを残さない
        std::fs::write(&to, "前のエクスポート").unwrap();
        assert_eq!(export_dictionary_from(Some(&own), &to)["failed"], false);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), out);
        std::fs::create_dir(dir.join("フォルダー")).unwrap();
        assert_eq!(export_dictionary_from(Some(&own), &dir.join("フォルダー"))["failed"], true);
        assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// rittoku: UTF-8 でない単語のファイルは、空に見せず、保存でも上書きしない
    #[test]
    fn a_user_dictionary_that_cannot_be_read_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("rittoku-dict-unreadable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("user_dictionary.txt");
        let sjis = b"\x82\xa9\x82\xb3\t\x8eP\t\x96\xbc\x8e\x8c\n";
        std::fs::write(&path, sjis).unwrap();
        let files = Files { dictionary: Some(path.clone()), ..Files::default() };
        let load = dictionary(&files, false, "dict_load", &json!({}));
        assert!(load["unreadable"] == true && load.get("entries").is_none(), "{load}");
        let save = dictionary(&files, false, "dict_save", &json!({"entries": [{"reading": "あ", "word": "亜"}]}));
        assert_eq!(save["failed"], true);
        assert_eq!(std::fs::read(&path).unwrap(), sjis);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_dictionary_is_saved_from_a_list_of_words_and_only_from_one() {
        let dir = scratch("dict");
        let mut page = Page {
            settings: settings_in(&dir, false),
        };
        let reply = page
            .handle(&json!({"type": "dict_save", "entries": [
                {"reading": "きょう", "word": "今日", "pos": "", "comment": "c"},
                {"reading": "漢字", "word": "単語"},
                {"reading": "かな", "word": "  "},
            ]}))
            .unwrap();
        assert_eq!(
            reply["status"],
            "保存していません。「単語」など 2 件の読みか単語が正しくありません（読みはひらがなで書きます）。"
        );
        // rittoku: 1つでも正しくなければ書かない。一覧も返さない（画面の直しを残す）
        assert!(reply.get("entries").is_none() && reply["bad"] == "単語" && reply["failed"] == true);
        assert!(!dir.join("user_dictionary.txt").exists());
        let reply = page
            .handle(&json!({"type": "dict_save", "entries": [
                {"reading": "きょう", "word": "今日", "pos": "", "comment": "c"},
                {"reading": "", "word": " ", "pos": "名詞", "comment": ""},
            ]}))
            .unwrap();
        assert_eq!(reply["status"], "1 件の単語を保存しました。変換にすぐ反映されます。");
        assert_eq!(
            reply["entries"],
            json!([{"reading": "きょう", "word": "今日", "pos": "名詞", "comment": "c"}])
        );
        let saved = std::fs::read(dir.join("user_dictionary.txt")).unwrap();
        for broken in [
            json!({"type": "dict_save"}),
            json!({"type": "dict_save", "entries": {}}),
        ] {
            let reply = page.handle(&broken).unwrap();
            assert_eq!(
                reply["status"],
                "辞書を保存できませんでした: 単語の一覧がありません。"
            );
            assert_eq!(reply["entries"][0]["word"], "今日");
        }
        assert_eq!(
            std::fs::read(dir.join("user_dictionary.txt")).unwrap(),
            saved
        );
        let reply = page.handle(&json!({"type": "dict_load"})).unwrap();
        assert_eq!(reply["entries"][0]["reading"], "きょう");
        assert_eq!(
            reply["path"],
            dir.join("user_dictionary.txt").display().to_string()
        );
        let reply = page
            .handle(&json!({"type": "dict_save", "entries": []}))
            .unwrap();
        assert_eq!(reply["entries"], json!([]));
        let mut nowhere = Page {
            settings: Settings::load_from(Files::default(), false),
        };
        let reply = nowhere.handle(&json!({"type": "dict_load"})).unwrap();
        assert_eq!(reply["status"], "設定ディレクトリが見つかりません。");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 手で書いた注釈と、語として読めない行は、保存しても残る（2回保存しても増えない）
    #[test]
    fn lines_that_are_no_words_stay_in_the_file() {
        let dir = scratch("dict-others");
        let path = dir.join("user_dictionary.txt");
        std::fs::write(&path, "# 人の名前\nせつな\t刹那語\t名詞\n漢字の読み\t直すつもり\t名詞\n").unwrap();
        let mut page = Page { settings: settings_in(&dir, false) };
        for _ in 0..2 {
            let entries = page.handle(&json!({"type": "dict_load"})).unwrap()["entries"].clone();
            assert_eq!(entries.as_array().unwrap().len(), 1);
            page.handle(&json!({"type": "dict_save", "entries": entries})).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for line in ["# 人の名前", "漢字の読み\t直すつもり\t名詞", "せつな\t刹那語\t名詞"] {
            assert_eq!(text.matches(line).count(), 1, "{line}：{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 画面で変えた所だけを書く：開いているあいだに外で替わった分は残り、画面で変えた分が勝つ
    #[test]
    fn only_what_the_page_changed_is_written() {
        let dir = scratch("merge");
        let path = dir.join("config.toml");
        std::fs::write(&path, "[frontend]\nlive_conversion = true\nprediction = true\n[learning]\nstrength = 0.5\n").unwrap();
        let mut page = Page { settings: settings_in(&dir, false) };
        let mut cfg = page.handle(&json!({"type": "init"})).unwrap()["config"].clone();
        // 開いているあいだに「こまんど」でライブ変換を切り、入れ替えがモデルの道を替えた
        std::fs::write(&path, "[frontend]\nlive_conversion = false\nprediction = true\n[engine]\nmodel_manifest = \"C:/new.json\"\n[learning]\nstrength = 0.5\n").unwrap();
        cfg["learning"]["strength"] = json!(1.5);
        let reply = page.handle(&json!({"type": "save", "config": cfg})).unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        let now = Config::load_from_path(&path).unwrap();
        assert_eq!(now.frontend.live_conversion, Some(false), "外で替わった分は残る");
        assert_eq!(now.learning.strength, 1.5, "画面で変えた分は書く");
        assert!(std::fs::read_to_string(&path).unwrap().contains("C:/new.json"));
        assert_eq!(reply["config"]["frontend"]["live_conversion"], false, "画面も、いまの形になる");
        // 読めない設定には書かない
        std::fs::write(&path, "壊れた = = ").unwrap();
        let reply = page.handle(&json!({"type": "save", "config": reply["config"]})).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "壊れた = = ");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dictionary_that_cannot_be_read_is_told_with_the_save() {
        let dir = scratch("external");
        let mut page = Page { settings: settings_in(&dir, false) };
        let mut cfg = page.handle(&json!({"type": "init"})).unwrap()["config"].clone();
        cfg["frontend"]["external_dictionaries"] = json!([{"name": "医学", "path": dir.join("無い.txt").display().to_string(), "enabled": true}]);
        let reply = page.handle(&json!({"type": "save", "config": cfg})).unwrap();
        assert!(reply["ok"] == true && reply["status"].as_str().unwrap().contains("読み込めない外部辞書があります: 「医学」"), "{reply}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 画面だけの試し（dev の）に渡す、本物の最初の答え
    /// `RITTOKU_UI_STATE=<書く先> cargo test -p setsuna-settings --lib -- --ignored the_first_state`
    #[test]
    #[ignore]
    fn the_first_state_for_the_page_test() {
        let dir = scratch("ui-state");
        let reply = Page { settings: settings_in(&dir, false) }.handle(&json!({"type": "init"})).unwrap();
        std::fs::write(std::env::var_os("RITTOKU_UI_STATE").unwrap(), reply.to_string()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lookup_reads_the_reading_and_finds_the_users_words() {
        let dir = scratch("lookup");
        std::fs::write(dir.join("user_dictionary.txt"), "せつな\t刹那語\t名詞\t\n").unwrap();
        let mut page = Page {
            settings: settings_in(&dir, false),
        };
        let reply = page
            .handle(&json!({"type": "lookup", "reading": "   "}))
            .unwrap();
        assert_eq!(reply["type"], "lookup");
        assert_eq!(reply["rows"], json!([]));
        assert_eq!(reply["status"], "読みとして認識できません。");
        let reply = page
            .handle(&json!({"type": "lookup", "reading": "セツナ"}))
            .unwrap();
        assert_eq!(reply["reading"], "せつな");
        let rows = reply["rows"].as_array().unwrap();
        assert!(
            rows.contains(&json!({"source": "ユーザー辞書", "surface": "刹那語", "pos": "名詞"})),
            "{reply}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The page edits the config as JSON: the round trip must not change it.
    #[test]
    fn config_survives_the_json_round_trip() {
        let mut cfg = Config::default();
        cfg.frontend.symbol_width = SymbolWidth::Auto;
        cfg.frontend.punctuation = PunctuationStyle::CommaKuten;
        cfg.frontend.replacements.push(Replacement {
            from: "～".into(),
            to: "〜".into(),
            enabled: false,
        });
        cfg.learning.strength = 0.7;
        cfg.learning.similarity_threshold = 0.65;
        cfg.engine.corrector_threshold = Some(4.5);
        cfg.rewriter.enabled = true;
        cfg.rewriter.provider = RewriteProvider::Compatible;
        cfg.rewriter.base_url = Some("http://127.0.0.1:8080/v1".into());
        cfg.rewriter.api = Some(RewriteApi::ChatCompletions);
        cfg.rewriter.model = "local".into();
        let json = serde_json::to_value(&cfg).unwrap();
        let back: Config = serde_json::from_value(json).unwrap();
        assert_eq!(
            toml::to_string(&back).unwrap(),
            toml::to_string(&cfg).unwrap()
        );
    }

    /// The page sends `null` for an unset optional key.
    #[test]
    fn nulls_from_the_page_are_unset_keys() {
        let mut json = serde_json::to_value(Config::default()).unwrap();
        json["rewriter"]["base_url"] = Value::Null;
        json["rewriter"]["instructions"] = Value::Null;
        let back: Config = serde_json::from_value(json).unwrap();
        assert_eq!(back.rewriter.base_url, None);
    }

    /// The rewriter's messages are not the page's: the window hands them on.
    #[test]
    fn only_the_page_s_messages_are_answered() {
        let mut page = Page {
            settings: Settings::load_from(Files::default(), false),
        };
        assert!(page.handle(&json!({"type": "sign_in"})).is_none());
        assert!(page.handle(&json!({"type": "list_models"})).is_none());
        let reply = page.handle(&json!({"type": "save", "config": {}})).unwrap();
        assert_eq!(reply["type"], "state");
        assert_eq!(reply["platform"], std::env::consts::OS);
        assert_eq!(reply["ok"], false);
        assert!(reply["version"]
            .as_str()
            .unwrap()
            .starts_with(concat!(env!("CARGO_PKG_VERSION"), " (")));
        assert_eq!(reply["base_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(reply["commit"], env!("SETSUNA_COMMIT"));
    }

    // rittoku: 版の行は exe の隣の 版.txt から（BOM と改行を外す）。無い・空なら None（画面は更新の確かめの答えを待つ）
    #[test]
    fn the_rittoku_version_is_read_beside_the_exe() {
        let dir = std::env::temp_dir().join(format!("rittoku-version-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(rittoku_version_in(&dir), None);
        std::fs::write(dir.join("版.txt"), "\u{feff}0.9.1\r\n").unwrap();
        assert_eq!(rittoku_version_in(&dir).as_deref(), Some("0.9.1"));
        std::fs::write(dir.join("版.txt"), "\u{feff}\r\n").unwrap();
        assert_eq!(rittoku_version_in(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
