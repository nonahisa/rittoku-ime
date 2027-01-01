//! 置き場（この機械の上の場所）。環境変数で替えられる。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 核の exe の隣の `場所.json`（{"NOVEL_IME_NOVEL": "D:/…", …}）。別の機械（ノートPCなど）で、置き場が下の決まりと違うときに使う。
/// 環境変数のほうが先に効く。無ければ空。
/// exe の隣に無ければ、機械の側の置き場（`%LOCALAPPDATA%\rittoku-ime\場所.json`）を見る。ただし、そこからは作者のデータの置き場（[`USER_PLACE_KEYS`]）だけを使う
/// （ノートPCを 0.7 へ：エンジンが Program Files へ移ると、0.5.x の exe の隣の 場所.json が見えなくなり、学習・単語の道を見失う。
/// 部品〔ONNX Runtime・モデル・解析器・データ〕の道は、入れた版のものを使い、古い置き場を指したままにしない）。試しの環境では見ない
fn place_file() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        let read = |p: PathBuf| -> Option<HashMap<String, String>> {
            let b = std::fs::read(p).ok()?;
            serde_json::from_slice(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok()
        };
        if let Some(m) = std::env::current_exe().ok().and_then(|e| read(e.with_file_name("場所.json"))) {
            return m;
        }
        if in_test_env() {
            return HashMap::new();
        }
        read(local_base().join(NEW_DIR).join("場所.json")).map(user_places).unwrap_or_default()
    })
}

/// 機械の側の置き場の 場所.json から使ってよい項目（作者のデータの置き場）。部品の道は入れた版のものを使う
/// （ZENZ は入れない：作者の PC・ノートPCでも zenz を使わない。ノートPCの 場所.json の ZENZ は読まない）
const USER_PLACE_KEYS: &[&str] = &["NOVEL", "LEARN", "WORDS", "STATE", "MACHINE", "SHELL_LEARN", "REQLOG"];

/// 機械の側の 場所.json から、作者のデータの置き場の項目だけを残す（`NOVEL_IME_X` と `RITTOKU_X` の両方の名前）
fn user_places(m: HashMap<String, String>) -> HashMap<String, String> {
    m.into_iter()
        .filter(|(k, _)| {
            let bare = k.strip_prefix("NOVEL_IME_").or_else(|| k.strip_prefix("RITTOKU_"));
            bare.is_some_and(|b| USER_PLACE_KEYS.contains(&b))
        })
        .collect()
}

/// 六徳 IME への改名：`NOVEL_IME_X` の新しい名前 `RITTOKU_X`
fn alias(key: &str) -> Option<String> {
    key.strip_prefix("NOVEL_IME_").map(|k| format!("RITTOKU_{k}"))
}

/// 環境変数（`RITTOKU_X` を先に、無ければ `NOVEL_IME_X`）
pub fn var_os(key: &str) -> Option<std::ffi::OsString> {
    alias(key).and_then(std::env::var_os).or_else(|| std::env::var_os(key))
}
pub fn var(key: &str) -> Result<String, std::env::VarError> {
    match alias(key).map(std::env::var) {
        Some(Ok(v)) => Ok(v),
        _ => std::env::var(key),
    }
}

fn env_or(key: &str, default: &str) -> PathBuf {
    env_or_with(key, || PathBuf::from(default))
}

/// 環境変数か 場所.json に無いときだけ、既定の道を組み立てる（既定の道を組み立てると、置き場の写しが走ることがあるため）
fn env_or_with(key: &str, default: impl FnOnce() -> PathBuf) -> PathBuf {
    let new = alias(key);
    new.as_deref()
        .and_then(std::env::var_os)
        .or_else(|| std::env::var_os(key))
        .map(PathBuf::from)
        .or_else(|| new.as_deref().and_then(|k| place_file().get(k)).or_else(|| place_file().get(key)).map(PathBuf::from))
        .unwrap_or_else(default)
}

/// 試しの環境（NOVEL_IME_* か RITTOKU_* の環境変数が1つでもある）。本物の置き場の写しはしない
pub fn in_test_env() -> bool {
    // 写しそのものを確かめる試しは、仮の LOCALAPPDATA でこれを付ける
    if std::env::var_os("RITTOKU_ALLOW_MOVE").is_some_and(|v| v == "1") {
        return false;
    }
    std::env::vars_os().any(|(k, _)| {
        let k = k.to_string_lossy();
        k.starts_with("NOVEL_IME_") || k.starts_with("RITTOKU_")
    })
}

/// 機械の側の置き場の名前：新しい名前（六徳 IME）と、移る間に読む古い名前
pub const NEW_DIR: &str = "rittoku-ime";
pub const OLD_DIR: &str = "novel-ime";
/// 古い置き場に置く、写した印（写した時刻と、写したファイルの数）
pub const MOVED_MARK: &str = "移した.json";

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            v.extend(walk(&p));
        } else {
            v.push(p);
        }
    }
    v
}

/// 古い置き場があって新しい置き場が無いとき、初めの1回だけ写す（exe・dll は写さない。古い置き場は消さず、写した印だけ足す）。
/// 戻り：写したファイルの数（写さなかったときは None）
pub fn migrate(old: &Path, new: &Path) -> Option<usize> {
    if !old.is_dir() || new.exists() {
        return None;
    }
    let tmp = new.with_file_name(format!("{}.写しかけ", new.file_name()?.to_string_lossy()));
    let _ = std::fs::remove_dir_all(&tmp);
    let done = copy_and_switch(old, new, &tmp);
    if done.is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    done
}
fn copy_and_switch(old: &Path, new: &Path, tmp: &Path) -> Option<usize> {
    let mut n = 0;
    for p in walk(old) {
        let rel = p.strip_prefix(old).ok()?;
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let theirs = name.starts_with("integration-") || name == "app-dictionaries.json";
        if ext == "exe" || ext == "dll" || theirs || rel == Path::new(MOVED_MARK) {
            continue;
        }
        let to = tmp.join(rel);
        std::fs::create_dir_all(to.parent()?).ok()?;
        copy_patiently(&p, &to).ok()?;
        n += 1;
    }
    std::fs::create_dir_all(tmp).ok()?;
    std::fs::rename(tmp, new).ok()?;
    let at = chrono::Local::now().to_rfc3339();
    let _ = std::fs::write(old.join(MOVED_MARK), serde_json::json!({"to": new.display().to_string(), "at": at, "files": n}).to_string());
    Some(n)
}

/// ほかのプログラムがつかんでいる間だけのことが多いので、少し待って3回まで
fn copy_patiently(from: &Path, to: &Path) -> std::io::Result<u64> {
    let mut last = std::fs::copy(from, to);
    for _ in 0..2 {
        if last.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        last = std::fs::copy(from, to);
    }
    last
}

/// 写したあとに使う置き場。写せなかったときは、古い置き場をそのまま使う（新しい置き場を空で作ると、次に起きたときに写さなくなり、
/// 前の学習が使われないままになる）
fn after_migrate(old: &Path, new: &Path) -> PathBuf {
    let _ = migrate(old, new);
    if !new.exists() && old.is_dir() { old } else { new }.to_path_buf()
}

fn local_base() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// 機械の側の置き場（`%LOCALAPPDATA%/rittoku-ime`）。初めて使うとき、古い `novel-ime` から写す
pub fn local_dir() -> PathBuf {
    let base = local_base();
    let new = base.join(NEW_DIR);
    let old = base.join(OLD_DIR);
    // 試しの環境では写さない。新しい置き場がまだ無ければ古い置き場をそのまま使う（新しい置き場を作ると、あとの本当の写しが走らなくなる。
    // 試しが作者の本物の置き場で写しを走らせた）
    if in_test_env() {
        return if !new.exists() && old.is_dir() { old } else { new };
    }
    static PLACE: OnceLock<PathBuf> = OnceLock::new();
    PLACE.get_or_init(|| after_migrate(&old, &new)).clone()
}

/// 移る間に読む、古い置き場（あれば）
pub fn old_local_dir() -> Option<PathBuf> {
    Some(local_base().join(OLD_DIR)).filter(|p| p.is_dir())
}

pub const BENCH: &str = "";
// リポジトリ（組むときの core の1つ上。フォルダーの名前を替えても組み直せば合う）
const REPO: &str = ".";
/// 作者が触る試しの画面（学習と登録した語は、ここのものを分け合う）
const TRY: &str = "";

/// ONNX Runtime（setsuna-ime 0.2.1 の配布に入っている Microsoft の版、1.28）
pub fn ort_dylib() -> PathBuf {
    env_or("NOVEL_IME_ORT", &format!("{BENCH}/外部/setsuna-ime-0.2.1/展開/setsuna-ime-0.2.1-windows-x64/onnxruntime.dll"))
}
pub fn aster() -> PathBuf {
    // 既定は Diphylleia-v1.0-flash（元の 0.3.0 のエンジンは ONNX の Aster・Cymbidium を読めない。
    // 前の既定は Cymbidium-v1.1-xsmall。NOVEL_IME_ASTER・場所.json・フロントエンドの model_manifest で替えられる）
    env_or("NOVEL_IME_ASTER", &format!("{BENCH}/外部/Diphylleia-v1.0-flash/Diphylleia-v1.0-flash.manifest.json"))
}
pub fn analyzer() -> PathBuf {
    // 詰めた解析器（インストーラーの部品の一覧と同じ版 a211a4a5）
    env_or("NOVEL_IME_ANALYZER", &format!("{BENCH}/外部/setsuna-ime-dict-a211a4a5/nid-ma-v2-600k-tb-packed/analyzer.manifest.json"))
}
/// zenz（作者の作品で学習した版を ONNX へ書き出したもの。配らない）。環境変数 NOVEL_IME_ZENZ（か exe の隣の 場所.json）で道を渡したときだけ使う。
pub fn zenz() -> Option<PathBuf> {
    let p = env_or("NOVEL_IME_ZENZ", "");
    (!p.as_os_str().is_empty()).then_some(p)
}
/// 作品のフォルダー（読むだけ。書き換えない）
pub fn novel() -> PathBuf {
    env_or("NOVEL_IME_NOVEL", "")
}
/// エンジンの exe の隣の `data\<name>`（配る物に入れたデータ。0.7.1 から）。無ければ None
fn beside_exe(name: &str) -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join("data").join(name);
    p.exists().then_some(p)
}
/// （作者の PC のエンジンがリポジトリのフォルダーを読んでいて、リポジトリの名前を替えると黙って無くなるため）
pub fn genre_dir() -> PathBuf {
    env_or_with("NOVEL_IME_GENRE", || beside_exe("ジャンル用語").unwrap_or_else(|| PathBuf::from(format!("{REPO}/bench/ジャンル用語"))))
}
pub fn dialect_dir() -> PathBuf {
    env_or_with("NOVEL_IME_DIALECT", || beside_exe("方言").unwrap_or_else(|| PathBuf::from(format!("{REPO}/bench/方言"))))
}
pub fn homo_tsv() -> PathBuf {
    env_or_with("NOVEL_IME_HOMO", || beside_exe("同音語の組.tsv").unwrap_or_else(|| PathBuf::from(format!("{REPO}/bench/同音語の組.tsv"))))
}
pub fn kata_en() -> PathBuf {
    env_or_with("NOVEL_IME_KATA_EN", || beside_exe("カタカナ英語.json").unwrap_or_else(|| PathBuf::from(format!("{BENCH}/外部/JMdict/カタカナ英語.json"))))
}
/// 試しの印（RITTOKU_TRIAL=1）があるか。あれば、作者の学習と単語の置き場には書かず、この機械の側の置き場の下の `試し` を使う
/// （測りの試しのエンジンが、試しの置き場の learning.jsonl を作者の作品の学習へ取り込んでしまった）
fn trial() -> bool {
    std::env::var_os("RITTOKU_TRIAL").is_some_and(|v| v == "1")
}
/// アプリみんなで使う親（`serve`）は、起こしたアプリの試しの印を受け継がない。試し用のアプリが先に親を起こすと、印が残ったまま
/// 作者のアプリもその親につながり、作者の選びが `試し` の置き場へ入っていた（〜24）。印は頼み1つごとに `trial` で届く。
/// 置き場を一時のフォルダーや決まった所へ向けてある試しでは、そのまま残す
pub fn drop_inherited_trial() {
    let get = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let named = ["NOVEL_IME_LEARN", "RITTOKU_LEARN"].iter().any(|k| std::env::var_os(k).is_some());
    if trial() && !named && real_places(get("APPDATA").as_deref(), get("LOCALAPPDATA").as_deref(), &std::env::temp_dir()) {
        std::env::remove_var("RITTOKU_TRIAL");
    }
}
/// どちらの置き場も、一時のフォルダーの下でない
fn real_places(roaming: Option<&Path>, local: Option<&Path>, temp: &Path) -> bool {
    [roaming, local].iter().all(|p| p.is_some_and(|p| !p.starts_with(temp)))
}
/// 学習・単語の置き場：作者の PC では、いままでどおり試しの画面と分け合う置き場（`TRY`）。それが無い PC（配った先・もう1つの Windows）では、
/// この機械の置き場（`%LOCALAPPDATA%/rittoku-ime\<name>`）。作者の PC の決まった道に新しくフォルダーを作らない（ベータ版の準備で見つけた）
fn try_or_local(name: &str) -> PathBuf {
    let t = PathBuf::from(TRY);
    if t.is_dir() { t.join(name) } else { local_dir().join(name) }
}
pub fn learn_dir() -> PathBuf {
    env_or_with("NOVEL_IME_LEARN", || if trial() { local_dir().join("試し").join("学習") } else { try_or_local("学習") })
}
pub fn words_dir() -> PathBuf {
    env_or_with("NOVEL_IME_WORDS", || if trial() { local_dir().join("試し").join("単語") } else { try_or_local("単語") })
}

/// フロントエンドの設定と記録の置き場の名前（フロントエンドが1回だけ写す）
pub const ROAMING_NEW: &str = "rittoku-ime";
pub const ROAMING_OLD: &str = "setsuna-ime";

/// `base`（%APPDATA%）の下の、フロントエンドの置き場：新しい置き場があればそれ、無ければ前の置き場（エンジンは写さない。写すのはフロントエンド）
pub fn roaming_in(base: &Path) -> PathBuf {
    let new = base.join(ROAMING_NEW);
    if new.is_dir() {
        new
    } else {
        base.join(ROAMING_OLD)
    }
}

/// フロントエンドの設定と記録の置き場（%APPDATA%\rittoku-ime、まだ写していなければ setsuna-ime）
pub fn roaming_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    roaming_in(&base)
}

/// IME の殻（setsuna）が、1位でない候補を選んだときに書く記録（1行ごとの JSON：reading・chosen・rejected）。核はこれを読んで、いまの作品の学習に足す。
/// 置き場が rittoku-ime へ写ったときは、写しはバイトまで同じなので、どこまで読んだかの印（殻の取り込み.json）はそのまま使える
pub fn shell_learning() -> PathBuf {
    env_or("NOVEL_IME_SHELL_LEARN", &roaming_dir().join("learning.jsonl").to_string_lossy())
}

/// 殻の learning.jsonl の置き場の全部：本物の %APPDATA% のものと、Store 版のアプリ（Claude アプリなど）の仮の置き場に逸れたもの
/// （`%LOCALAPPDATA%\Packages\<アプリ>\LocalCache\Roaming\setsuna-ime\learning.jsonl`。そのアプリの中の殻が書くと、そこへ逸れる）。
/// `NOVEL_IME_SHELL_LEARN` を指したとき（試し）は、それだけ
/// 殻の学習のファイルの全部と、そのファイルの学習の鍵：`shell_learnings` の各 learning.jsonl（鍵なし＝共通、そのとき打っていた所へ足す）と、
/// その横の `learning\<鍵>.jsonl`（フロントエンドが作品・アプリごとに分けて書いたもの。鍵はエンジンの学習の鍵）
pub fn shell_learnings_keyed() -> Vec<(PathBuf, Option<String>)> {
    let mut v = vec![];
    for p in shell_learnings() {
        let dir = p.parent().map(|d| d.join("learning"));
        v.push((p, None));
        let mut keyed: Vec<PathBuf> = dir.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|x| x == "jsonl")).collect();
        keyed.sort();
        for f in keyed {
            let k = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if !k.is_empty() {
                v.push((f, Some(k)));
            }
        }
    }
    v
}
pub fn shell_learnings() -> Vec<PathBuf> {
    let main = shell_learning();
    let mut v = vec![main.clone()];
    if std::env::var_os("NOVEL_IME_SHELL_LEARN").is_some() {
        return v;
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        let pk = PathBuf::from(la).join("Packages");
        for e in std::fs::read_dir(&pk).into_iter().flatten().flatten() {
            // 新しい名前の置き場と、前の名前の置き場の両方（開いたままのアプリの前の版は、前の名前へ書く）
            for name in [ROAMING_NEW, ROAMING_OLD] {
                let p = e.path().join("LocalCache").join("Roaming").join(name).join("learning.jsonl");
                if p.is_file() && p != main {
                    v.push(p);
                }
            }
        }
    }
    v
}

/// いまの作品・ジャンル・方言（Windows の IME から使うとき。IME の殻は作品を知らないので、ここに置いたものを読む）
pub fn state() -> PathBuf {
    // 移る間：試しの画面（server.py）が古い置き場に書くことがあるので、あとに書かれた方
    env_or_with("NOVEL_IME_STATE", || {
        let new = local_dir().join("state.json");
        let old = old_local_dir().map(|d| d.join("state.json"));
        let t = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        match old {
            Some(o) if t(&o) > t(&new) => o,
            _ => new,
        }
    })
}

/// 核の頼みごとの記録（時刻・かかった時間・zenz を使ったか・読みと文脈の字数。読みや文脈の中身は書かない）。
pub fn req_log() -> PathBuf {
    env_or_with("NOVEL_IME_REQLOG", || local_dir().join("頼みの記録.tsv"))
}

/// この機械の ID（乱数。機械名やユーザー名は入れない）。学習の置き場ではなく機械の側に置く（学習のフォルダーを別の機械へ写しても ID は写らない）
pub fn machine() -> PathBuf {
    env_or_with("NOVEL_IME_MACHINE", || local_dir().join("機械.json"))
}

/// 核が頼っている物のうち、見つからないもの（名前と場所）。核が起きたときに記録へ書き、試しの画面の /info でも見せる。
/// 見つからなくても核は動くが、その分の働き（zenz の並べ替え・作品辞書・学習など）が黙って抜ける
pub fn missing() -> Vec<(&'static str, PathBuf)> {
    let mut v = vec![];
    // zenz は道を渡したときだけ見る（既定では使わない）
    if let Some(z) = zenz().map(|z| z.join("packed.onnx")).filter(|z| !z.exists()) {
        v.push(("zenz のモデル", z));
    }
    for (name, p) in [
        ("作品のフォルダー", novel()),
        ("学習の置き場", learn_dir()),
        ("ジャンル用語", genre_dir()),
        ("方言", dialect_dir()),
        ("同音語の組", homo_tsv()),
        ("カタカナ英語の表", kata_en()),
    ] {
        if !p.exists() {
            v.push((name, p));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_shared_engine_keeps_the_trial_mark_only_in_temporary_places() {
        let (r, l, t) = (Path::new("C:/u/AppData/Roaming"), Path::new("C:/u/AppData/Local"), Path::new("C:/u/AppData/Local/Temp"));
        assert!(real_places(Some(r), Some(l), t), "本物の置き場なら、印を外す");
        assert!(!real_places(Some(&t.join("x/roaming")), Some(l), t) && !real_places(Some(r), Some(&t.join("x/local")), t), "試しの置き場なら残す");
        assert!(!real_places(None, Some(l), t), "分からなければ残す");
    }

    #[test]
    fn user_places_keep_only_the_authors_data() {
        let m: HashMap<String, String> = [
            ("NOVEL_IME_LEARN", "D:/学習"), ("NOVEL_IME_WORDS", "D:/単語"), ("NOVEL_IME_STATE", "D:/state.json"), ("NOVEL_IME_MACHINE", "D:/機械.json"),
            ("NOVEL_IME_ZENZ", "D:/zenz"), ("RITTOKU_NOVEL", "D:/作品"), ("NOVEL_IME_ORT", "C:/old/onnxruntime.dll"), ("NOVEL_IME_ASTER", "C:/old/a.json"),
            ("NOVEL_IME_ANALYZER", "C:/old/b.json"), ("NOVEL_IME_GENRE", "C:/old/ジャンル用語"), ("NOVEL_IME_HOMO", "C:/old/同音語の組.tsv"), ("OTHER", "x"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let mut kept: Vec<String> = user_places(m).into_keys().collect();
        kept.sort();
        assert_eq!(kept, ["NOVEL_IME_LEARN", "NOVEL_IME_MACHINE", "NOVEL_IME_STATE", "NOVEL_IME_WORDS", "RITTOKU_NOVEL"]);
    }

    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rittoku-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 六徳 IME への改名：古い置き場は初めの1回だけ新しい置き場へ写し、古い方は1字も変えない
    #[test]
    fn the_old_place_is_copied_once_and_kept() {
        let base = tmp("move");
        let old = base.join(OLD_DIR);
        std::fs::create_dir_all(old.join("中")).unwrap();
        std::fs::write(old.join("機械.json"), r#"{"id":"0123456789abcdef"}"#).unwrap();
        std::fs::write(old.join("state.json"), "{}").unwrap();
        std::fs::write(old.join("中").join("作品.json"), "{\"v\":1}").unwrap();
        // 統合と設定のアプリが書く物は写さない（移る間は古い置き場から読む。試しの前後の台本が古い置き場で戻し・消しをするため）
        std::fs::write(old.join("integration-works.json"), "{\"v\":1}").unwrap();
        std::fs::write(old.join("app-dictionaries.json"), "{\"v\":1}").unwrap();
        std::fs::write(old.join("novel-ime-core.exe"), b"MZ").unwrap();
        let before: Vec<_> = walk(&old).into_iter().map(|p| (p.clone(), std::fs::read(&p).unwrap())).collect();
        let n = migrate(&old, &base.join(NEW_DIR)).expect("写した");
        assert_eq!(n, 3, "exe・dll は写さない");
        let new = base.join(NEW_DIR);
        assert_eq!(std::fs::read_to_string(new.join("機械.json")).unwrap(), r#"{"id":"0123456789abcdef"}"#, "機械 ID は同じ");
        assert!(new.join("中").join("作品.json").is_file());
        assert!(!new.join("integration-works.json").exists() && !new.join("app-dictionaries.json").exists());
        assert!(!new.join("novel-ime-core.exe").exists());
        for (p, b) in &before {
            assert_eq!(&std::fs::read(p).unwrap(), b, "古い置き場は変えない {p:?}");
        }
        assert!(old.join(MOVED_MARK).is_file(), "古い置き場に、移した印");
        // 2回目は写さない（新しい置き場で書いたものを古い物で上書きしない）
        std::fs::write(new.join("state.json"), "{\"work\":\"新\"}").unwrap();
        assert_eq!(migrate(&old, &new), None);
        assert_eq!(std::fs::read_to_string(new.join("state.json")).unwrap(), "{\"work\":\"新\"}");
        // 古い置き場が無ければ何もしない
        assert_eq!(migrate(&base.join("無い"), &base.join("無い新")), None);
        assert!(!base.join("無い新").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 1つでも写せなければ、古い置き場のまま使い、次に起きたときに写し直す
    #[cfg(windows)]
    #[test]
    fn a_failed_move_keeps_the_old_place_and_is_tried_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = tmp("move-fail");
        let (old, new) = (base.join(OLD_DIR), base.join(NEW_DIR));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("state.json"), "{}").unwrap();
        std::fs::write(old.join("機械.json"), "{}").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(old.join("機械.json")).unwrap();
        assert_eq!(after_migrate(&old, &new), old);
        assert!(!new.exists() && !old.join(MOVED_MARK).exists());
        assert!(!base.join(format!("{NEW_DIR}.写しかけ")).exists(), "写しかけを残さない");
        drop(held);
        assert_eq!(after_migrate(&old, &new), new);
        assert!(new.join("機械.json").is_file() && old.join(MOVED_MARK).is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 環境変数があるときは、既定の道を組み立てない（本物の置き場に触れない）。試しの環境では写さない
    #[test]
    fn a_set_variable_never_touches_the_real_place() {
        let mut built = false;
        std::env::set_var("NOVEL_IME_PATHS_LAZY", "C:/仮");
        assert_eq!(env_or_with("NOVEL_IME_PATHS_LAZY", || { built = true; PathBuf::from("既定") }), PathBuf::from("C:/仮"));
        assert!(!built, "既定の道は組み立てない");
        assert!(in_test_env(), "試しの環境と分かる");
    }

    /// 環境変数は RITTOKU_* を先に、無ければ NOVEL_IME_*
    #[test]
    fn the_new_variable_comes_first() {
        assert_eq!(alias("NOVEL_IME_LEARN").as_deref(), Some("RITTOKU_LEARN"));
        assert_eq!(alias("PATH"), None);
        std::env::set_var("NOVEL_IME_PATHS_TEST", "古");
        assert_eq!(env_or("NOVEL_IME_PATHS_TEST", "既定"), PathBuf::from("古"));
        std::env::set_var("RITTOKU_PATHS_TEST", "新");
        assert_eq!(env_or("NOVEL_IME_PATHS_TEST", "既定"), PathBuf::from("新"));
    }

    /// フロントエンドの置き場：rittoku-ime へ写ってからはそちら、写す前は前の setsuna-ime
    #[test]
    fn the_front_ends_place_is_the_new_one_once_it_was_copied() {
        let base = std::env::temp_dir().join(format!("rittoku-roaming-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(ROAMING_OLD)).unwrap();
        assert_eq!(roaming_in(&base), base.join(ROAMING_OLD), "写す前");
        std::fs::create_dir_all(base.join(ROAMING_NEW)).unwrap();
        assert_eq!(roaming_in(&base), base.join(ROAMING_NEW), "写したあと");
        let _ = std::fs::remove_dir_all(&base);
    }
}
