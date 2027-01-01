//! 六徳 IME（同じ日の決定「名前は rittoku-ime」）：設定と記録の置き場の名前。
//!
//! `%APPDATA%\rittoku-ime`（新しい置き場。エンジンの `%LOCALAPPDATA%\rittoku-ime` と同じ名前）を使う。前の名前の `%APPDATA%\setsuna-ime` しか無ければ、
//! 最初の1回だけ、中身を新しい置き場へ写し（記録の `*.log` は写さない。新しい所で書き始める）、
//! 古い置き場に印 `移した.json`（写した時刻と、そのときの追記のファイルの大きさ）を置く。古い置き場は消さない。
//! 写したあとも、開いたままのアプリの中の前の版のフロントエンドは、しばらく古い置き場へ書き続ける。
//! そこで、追記のファイル（学習・予測・隠した候補）が印の大きさより伸びていたら、伸びた分を新しい置き場へ足す
//! （プロセスごとに1回。詰め直しで小さくなったものは足さずに、印の大きさだけ合わせる）。
//! Store 版のアプリの中では写さない（書き込みがアプリの仮の置き場へ回され、ほかのアプリから見えない）。
//! モデルと IME の部品（`%LOCALAPPDATA%\setsuna-ime`）は動かさない（登録の道が変わると入れ直しが要るため）

use std::path::{Path, PathBuf};

pub const NEW_DIR: &str = "rittoku-ime";
pub const OLD_DIR: &str = "setsuna-ime";
pub const MOVED_MARK: &str = "移した.json";
/// 写したあとも伸びた分を足す、追記のファイル
const APPENDED: &[&str] = &["learning.jsonl", "prediction.jsonl", "hidden.jsonl", PINNED];
/// あとから足したもの。前の印には大きさが無いので、そのときは足さずに、いまの大きさを覚える（全部を足し直すと、外した固定が戻る）
const PINNED: &str = "pinned.jsonl";

/// `base`（%APPDATA% など）の下の、使う置き場
pub fn app_dir(base: &Path) -> PathBuf {
    let new = base.join(NEW_DIR);
    let old = base.join(OLD_DIR);
    // 試しのなかでは、%TEMP% の下でない置き場（作者の本物の %APPDATA%）を写さない・足さない
    // （試しを流しただけで本物の置き場が写された。すぐに元へ戻した）
    // 管理者のアプリの中でも、写さない・足さない（利用者の置き場がリンクに替えられていると、管理者の権限でその先へ書くため）
    if !may_move(base) || crate::config::process_is_elevated() {
        return if new.is_dir() || !old.is_dir() { new } else { old };
    }
    if new.is_dir() {
        catch_up_once(&old, &new);
        return new;
    }
    if !old.is_dir() {
        return new;
    }
    if crate::shared_file::packaged() {
        return old;
    }
    match migrate(&old, &new) {
        Ok(()) => new,
        // 写せなかったら古い置き場のまま（打つのを止めない）
        Err(_) if !new.is_dir() => old,
        Err(_) => new,
    }
}

#[cfg(test)]
fn may_move(base: &Path) -> bool {
    base.starts_with(std::env::temp_dir())
}
#[cfg(not(test))]
fn may_move(_: &Path) -> bool {
    true
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n == MOVED_MARK || n.ends_with(".log") {
            continue;
        }
        if p.is_dir() {
            copy_tree(&p, &to.join(&name))?;
        } else {
            std::fs::copy(&p, to.join(&name))?;
        }
    }
    Ok(())
}

fn sizes(dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    APPENDED
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok().map(|m| (f.to_string(), serde_json::Value::from(m.len()))))
        .collect()
}

/// 古い置き場を、仮の名前へ写してから新しい名前へ替える（ほかのプロセスと同時でも、半分だけ写った置き場を使わない）
fn migrate(old: &Path, new: &Path) -> std::io::Result<()> {
    let sz = sizes(old);
    let tmp = new.with_file_name(format!("{NEW_DIR}.moving-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_tree(old, &tmp)?;
    // 印は、置き場を替える前に書き終えておく（替えたあとに書けないと、伸びた分を二度と足さなくなる。点検）
    let at = chrono::Local::now().to_rfc3339();
    let mark = serde_json::json!({"to": new.display().to_string(), "at": at, "pinned": true, "sizes": sz});
    let mark_tmp = old.join(format!("{MOVED_MARK}.{}", std::process::id()));
    let undo = || {
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_file(&mark_tmp);
    };
    crate::private_file::write(&mark_tmp, mark.to_string().as_bytes()).inspect_err(|_| undo())?;
    if let Err(e) = std::fs::rename(&tmp, new) {
        undo();
        // ほかのプロセスが先に写した
        return if new.is_dir() { Ok(()) } else { Err(e) };
    }
    std::fs::rename(&mark_tmp, old.join(MOVED_MARK))
}

fn catch_up_once(old: &Path, new: &Path) {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let _ = catch_up(old, new);
    });
}

/// 前の回の「これから足す」の印（`adding`：古いファイルの `from` から `len` バイトを、新しいファイルの `at` へ）が残っているとき、
/// `tail`（古いファイルの `from` から先）のうち、もう新しいファイルに入っているバイト数
fn already_added(dst: &Path, adding: &serde_json::Value, from: u64, tail: &[u8]) -> usize {
    let (Some(at), Some(len)) = (adding["at"].as_u64(), adding["len"].as_u64()) else { return 0 };
    if adding["from"].as_u64() != Some(from) {
        return 0;
    }
    let Ok(now) = std::fs::read(dst) else { return 0 };
    let Some(rest) = now.get(at as usize..) else { return 0 };
    let same = rest.iter().zip(tail).take_while(|(a, b)| a == b).count();
    // 全部入っている（そのあとに、ほかの行が続いていてもよい）か、書いている途中で止まった
    if same >= len as usize {
        (len as usize).min(tail.len())
    } else if same == rest.len() {
        same
    } else {
        0
    }
}

/// 写したあとに古い置き場の追記のファイルが伸びた分を、新しい置き場へ足す
pub fn catch_up(old: &Path, new: &Path) -> std::io::Result<usize> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mark_path = old.join(MOVED_MARK);
    let Ok(text) = std::fs::read_to_string(&mark_path) else {
        return Ok(0);
    };
    let Ok(mut mark) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(0);
    };
    // 同時に2つのプロセスが足さないように、短い札を取る（古い札は 30 秒で外す）
    let lock = old.join("移した.lock");
    let stale = std::fs::metadata(&lock).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 30);
    if stale {
        let _ = std::fs::remove_file(&lock);
    }
    if std::fs::OpenOptions::new().write(true).create_new(true).open(&lock).is_err() {
        return Ok(0);
    }
    let mut added = 0;
    let r = (|| -> std::io::Result<()> {
        for f in APPENDED {
            let meta = match std::fs::metadata(old.join(f)) {
                Ok(m) => m,
                Err(e) => {
                    // 前のバージョンが書いた印で、固定がまだ無い：このあと古い置き場に初めてできた分は、全部あとから増えた分
                    if e.kind() == std::io::ErrorKind::NotFound && *f == PINNED && mark["pinned"] != true && mark["sizes"][*f].is_null() {
                        mark["sizes"][*f] = serde_json::Value::from(0);
                    }
                    continue;
                }
            };
            let now = meta.len();
            if *f == PINNED && mark["pinned"] != true && mark["sizes"][*f].is_null() {
                mark["sizes"][*f] = serde_json::Value::from(now);
                continue;
            }
            let was = mark["sizes"][*f].as_u64().unwrap_or(0);
            if now > was {
                let mut src = std::fs::File::open(old.join(f))?;
                src.seek(SeekFrom::Start(was))?;
                let mut tail = Vec::new();
                src.take(now - was).read_to_end(&mut tail)?;
                // 書きかけの行は次に回す（最後の改行まで）
                let Some(end) = tail.iter().rposition(|&b| b == b'\n').map(|i| i + 1) else { continue };
                // 前の回が、足したあとで印を書けずに終わっていれば、もう入っている分は足さない
                let skip = already_added(&new.join(f), &mark["adding"][*f], was, &tail[..end]);
                // これから足す所を、先に印へ書く。書けない（空きが無いなど）なら、足さずに次に回す
                if skip < end {
                    // 残りだけを足すときは、前の回に足し始めた所からの長さにする（ほかの行が間に入っていれば、残りの分の所から）
                    let len = std::fs::metadata(new.join(f)).map_or(0, |m| m.len());
                    let start = mark["adding"][*f]["at"].as_u64().unwrap_or(0);
                    mark["adding"][*f] = if skip > 0 && start + skip as u64 == len {
                        serde_json::json!({"from": was, "at": start, "len": end})
                    } else {
                        serde_json::json!({"from": was + skip as u64, "at": len, "len": end - skip})
                    };
                    mark["sizes"][*f] = mark["adding"][*f]["from"].clone();
                    crate::private_file::write(&mark_path, mark.to_string().as_bytes())?;
                    let mut dst = std::fs::OpenOptions::new().create(true).append(true).open(new.join(f))?;
                    dst.write_all(&tail[skip..end])?;
                }
                if let Some(a) = mark["adding"].as_object_mut() {
                    a.remove(*f);
                }
                mark["sizes"][*f] = serde_json::Value::from(was + end as u64);
                added += 1;
                // 足すたびに書く：次のファイルで失敗したとき、ここをもう一度足さない
                crate::private_file::write(&mark_path, mark.to_string().as_bytes())?;
            } else if now < was {
                mark["sizes"][*f] = serde_json::Value::from(now);
            }
        }
        crate::private_file::write(&mark_path, mark.to_string().as_bytes())
    })();
    let _ = std::fs::remove_file(&lock);
    r.map(|_| added)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(n: &str) -> Self {
            let p = std::env::temp_dir().join(format!("rittoku-place-{n}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_old_place_is_copied_once_and_marked_and_logs_stay_behind() {
        let t = Tmp::new("copy");
        let old = t.0.join(OLD_DIR);
        std::fs::create_dir_all(old.join("sub")).unwrap();
        std::fs::write(old.join("config.toml"), "a = 1\n").unwrap();
        std::fs::write(old.join("learning.jsonl"), "{\"x\":1}\n").unwrap();
        std::fs::write(old.join("sub").join("f.txt"), "f").unwrap();
        std::fs::write(old.join("tsf.log"), "log").unwrap();
        let d = app_dir(&t.0);
        assert_eq!(d, t.0.join(NEW_DIR));
        assert_eq!(std::fs::read_to_string(d.join("config.toml")).unwrap(), "a = 1\n");
        assert_eq!(std::fs::read_to_string(d.join("learning.jsonl")).unwrap(), "{\"x\":1}\n");
        assert!(d.join("sub").join("f.txt").is_file());
        assert!(!d.join("tsf.log").exists(), "記録の .log は写さない");
        assert!(old.join("config.toml").is_file(), "古い置き場は消さない");
        let mark: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(old.join(MOVED_MARK)).unwrap()).unwrap();
        assert_eq!(mark["sizes"]["learning.jsonl"], 8);
        // 2回目は写さない（新しい置き場をそのまま使う）
        std::fs::write(d.join("config.toml"), "a = 2\n").unwrap();
        assert_eq!(app_dir(&t.0), d);
        assert_eq!(std::fs::read_to_string(d.join("config.toml")).unwrap(), "a = 2\n");
    }

    #[test]
    fn what_old_versions_append_after_the_move_is_added_once() {
        let t = Tmp::new("catch");
        let old = t.0.join(OLD_DIR);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n").unwrap();
        std::fs::write(old.join("hidden.jsonl"), "{\"h\":1}\n{\"h\":2}\n").unwrap();
        let new = app_dir(&t.0);
        // 開いたままのアプリの前の版が、古い置き場へ書き続けた（書きかけの行もある）
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n{\"b\":2}\n{\"c\"").unwrap();
        // 詰め直しで小さくなった
        std::fs::write(old.join("hidden.jsonl"), "{\"h\":2}\n").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), "{\"a\":1}\n{\"b\":2}\n");
        assert_eq!(std::fs::read_to_string(new.join("hidden.jsonl")).unwrap(), "{\"h\":1}\n{\"h\":2}\n", "小さくなったものは足さない");
        // 2回足さない。書きかけの行は書き終わってから
        assert_eq!(catch_up(&old, &new).unwrap(), 0);
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n");
        assert!(!old.join("移した.lock").exists(), "札は返す");
    }

    /// 2つ目のファイルに書けなくても、1つ目を足し直さない
    #[test]
    fn a_failure_on_the_second_file_does_not_replay_the_first() {
        let t = Tmp::new("second");
        let old = t.0.join(OLD_DIR);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n").unwrap();
        let new = app_dir(&t.0);
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n{\"b\":2}\n").unwrap();
        std::fs::write(old.join("prediction.jsonl"), "{\"x\":1}\n").unwrap();
        std::fs::create_dir(new.join("prediction.jsonl")).unwrap(); // ここには書けない
        for _ in 0..3 {
            assert!(catch_up(&old, &new).is_err());
        }
        assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), "{\"a\":1}\n{\"b\":2}\n");
    }

    /// 印を書けないあいだは足さない（足したのに印が無いと、次にもう一度足す）
    #[cfg(windows)]
    #[test]
    fn nothing_is_added_while_the_mark_cannot_be_written() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Tmp::new("nomark");
        let old = t.0.join(OLD_DIR);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n").unwrap();
        let new = app_dir(&t.0);
        std::fs::write(old.join("learning.jsonl"), "{\"a\":1}\n{\"b\":2}\n").unwrap();
        // 読めるが、置き換えられない
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(old.join(MOVED_MARK)).unwrap();
        for _ in 0..3 {
            assert!(catch_up(&old, &new).is_err());
        }
        assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), "{\"a\":1}\n");
        drop(held);
        assert_eq!(catch_up(&old, &new).unwrap(), 1);
        assert_eq!(catch_up(&old, &new).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), "{\"a\":1}\n{\"b\":2}\n");
    }

    /// 足したあとで落ちて印が古いまま：もう入っている分は足さない。途中まで書けていれば、残りだけを足す
    #[test]
    fn what_was_added_before_a_crash_is_not_added_again() {
        for (now, want) in [
            ("A\nB\nC\n", "A\nB\nC\n"),           // 全部入っていた
            ("A\nB\nC\nほか\n", "A\nB\nC\nほか\n"), // そのあとに、ほかのアプリの行が続いた
            ("A\nB", "A\nB\nC\n"),                 // 途中まで
            ("A\n", "A\nB\nC\n"),                  // まだ1バイトも入っていない
            ("A\nほか\n", "A\nほか\nB\nC\n"),       // 足す前に落ち、ほかのアプリの行だけが入った
        ] {
            let t = Tmp::new("crash");
            let (old, new) = (t.0.join(OLD_DIR), t.0.join(NEW_DIR));
            std::fs::create_dir_all(&old).unwrap();
            std::fs::create_dir_all(&new).unwrap();
            std::fs::write(old.join("learning.jsonl"), "A\nB\nC\n").unwrap();
            std::fs::write(new.join("learning.jsonl"), now).unwrap();
            std::fs::write(old.join(MOVED_MARK), r#"{"pinned":true,"sizes":{"learning.jsonl":2},"adding":{"learning.jsonl":{"from":2,"at":2,"len":4}}}"#).unwrap();
            catch_up(&old, &new).unwrap();
            assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), want, "前：{now:?}");
            assert_eq!(catch_up(&old, &new).unwrap(), 0);
        }
    }

    /// 終わりの印を書けない回が続き、そのあいだに古い置き場がまた伸びても、二重に足さない
    #[cfg(windows)]
    #[test]
    fn a_second_crash_after_more_lines_does_not_add_them_twice() {
        use std::os::windows::fs::OpenOptionsExt;
        for extra in ["", "ほか\n"] {
            let t = Tmp::new("crash2");
            let (old, new) = (t.0.join(OLD_DIR), t.0.join(NEW_DIR));
            std::fs::create_dir_all(&old).unwrap();
            std::fs::create_dir_all(&new).unwrap();
            std::fs::write(old.join("learning.jsonl"), "A\nB\nC\n").unwrap();
            std::fs::write(new.join("learning.jsonl"), format!("A\nB\n{extra}")).unwrap();
            // B を足したところで落ちた印。そのあと C が増えた
            std::fs::write(old.join(MOVED_MARK), r#"{"pinned":true,"sizes":{"learning.jsonl":2},"adding":{"learning.jsonl":{"from":2,"at":2,"len":2}}}"#).unwrap();
            // C を足す前に書く印を控える（足す先を書けなくして、そこで止める）
            let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(new.join("learning.jsonl")).unwrap();
            assert!(catch_up(&old, &new).is_err());
            drop(held);
            let mark = std::fs::read(old.join(MOVED_MARK)).unwrap();
            catch_up(&old, &new).unwrap();
            // 足したあとの印が書けなかった形へ戻して、もう一度
            std::fs::write(old.join(MOVED_MARK), mark).unwrap();
            catch_up(&old, &new).unwrap();
            assert_eq!(std::fs::read_to_string(new.join("learning.jsonl")).unwrap(), format!("A\nB\n{extra}C\n"));
        }
    }

    /// 固定した候補も、引っ越しのあとに増えた分だけ足す。前の印（固定の大きさが無い）では、全部を足し直さない
    #[test]
    fn pins_made_after_the_move_are_added_but_an_old_mark_does_not_replay_them() {
        let t = Tmp::new("pin");
        let old = t.0.join(OLD_DIR);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("pinned.jsonl"), "{\"p\":1}\n").unwrap();
        let new = app_dir(&t.0);
        std::fs::write(old.join("pinned.jsonl"), "{\"p\":1}\n{\"p\":2}\n").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(new.join("pinned.jsonl")).unwrap(), "{\"p\":1}\n{\"p\":2}\n");
        // 前のバージョンが書いた印
        std::fs::write(old.join(MOVED_MARK), "{\"sizes\":{}}").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 0);
        std::fs::write(old.join("pinned.jsonl"), "{\"p\":1}\n{\"p\":2}\n{\"p\":3}\n").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(new.join("pinned.jsonl")).unwrap(), "{\"p\":1}\n{\"p\":2}\n{\"p\":3}\n");
        // 前のバージョンの印で、固定がまだ無かった：あとから初めてできた分は足す
        std::fs::remove_file(old.join("pinned.jsonl")).unwrap();
        std::fs::remove_file(new.join("pinned.jsonl")).unwrap();
        std::fs::write(old.join(MOVED_MARK), "{\"sizes\":{}}").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 0);
        std::fs::write(old.join("pinned.jsonl"), "{\"p\":9}\n").unwrap();
        assert_eq!(catch_up(&old, &new).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(new.join("pinned.jsonl")).unwrap(), "{\"p\":9}\n");
        let left: Vec<_> = std::fs::read_dir(&old).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(MOVED_MARK) && n != MOVED_MARK).collect();
        assert!(left.is_empty(), "書きかけの印が残らない：{left:?}");
    }

    /// 試しのなかでは、本物の置き場（%TEMP% の下でない所）を写さない
    #[test]
    fn tests_never_move_a_place_outside_temp() {
        let base = PathBuf::from(r"C:\rittoku-place-test-not-temp");
        assert!(!may_move(&base));
        assert!(may_move(&std::env::temp_dir().join("x")));
    }

    #[test]
    fn nothing_there_starts_in_the_new_place_and_a_store_app_does_not_move() {
        let t = Tmp::new("fresh");
        assert_eq!(app_dir(&t.0), t.0.join(NEW_DIR));
        assert!(!t.0.join(NEW_DIR).exists(), "置き場は書くときに作る");
        let t2 = Tmp::new("pkg");
        std::fs::create_dir_all(t2.0.join(OLD_DIR)).unwrap();
        let d = crate::shared_file::as_packaged(true, || app_dir(&t2.0));
        assert_eq!(d, t2.0.join(OLD_DIR), "Store 版のアプリの中では写さない");
        assert!(!t2.0.join(NEW_DIR).exists());
    }
}
