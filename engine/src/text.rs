//! 字の決まり：かなの判定・読みの照らし合わせ・語の境目での差し込み（試しの画面の server.py と同じ）。

use crate::{hira, Word};

pub fn is_hira(c: char) -> bool {
    ('ぁ'..='ゖ').contains(&c)
}
pub fn is_kata(c: char) -> bool {
    ('ァ'..='ヶ').contains(&c)
}
/// `[ぁ-ゖー]+`
pub fn all_hira(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| is_hira(c) || c == 'ー')
}
/// `[一-鿿々ァ-ヶ]` を含むか
pub fn has_kanji_or_kata(s: &str) -> bool {
    s.chars().any(|c| ('一'..='鿿').contains(&c) || c == '々' || is_kata(c))
}
pub fn clen(s: &str) -> usize {
    s.chars().count()
}

fn is_kana_tok(c: char) -> bool {
    // [ぁ-ゖァ-ヴー]
    is_hira(c) || ('ァ'..='ヴ').contains(&c) || c == 'ー'
}
fn is_punct(c: char) -> bool {
    c.is_whitespace() || "、。，．！？!?「」『』（）()…・―〜～".contains(c)
}

/// 読みの照らし合わせ：候補のかなが読みと食い違わないか（漢字の並びは1字以上の読みに当たる、記号は読み0〜2字）。
pub fn passes(cand: &str, reading: &str) -> bool {
    enum T {
        K(char),
        P,
        W,
    }
    let mut toks: Vec<T> = Vec::new();
    for c in cand.chars() {
        if is_kana_tok(c) {
            toks.push(T::K(hira(&c.to_string()).chars().next().unwrap_or(c)));
        } else if is_punct(c) {
            toks.push(T::P);
        } else if matches!(toks.last(), Some(T::W)) {
            continue;
        } else {
            toks.push(T::W);
        }
    }
    let r: Vec<char> = hira(reading).chars().collect();
    let n = r.len();
    let mut cur = vec![false; n + 1];
    cur[0] = true;
    for t in &toks {
        let mut nx = vec![false; n + 1];
        for i in 0..=n {
            if !cur[i] {
                continue;
            }
            match t {
                T::K(v) => {
                    if i < n && r[i] == *v {
                        nx[i + 1] = true;
                    }
                }
                T::P => {
                    for j in i..=(i + 2).min(n) {
                        nx[j] = true;
                    }
                }
                T::W => {
                    for j in i + 1..=n {
                        nx[j] = true;
                    }
                }
            }
        }
        cur = nx;
        if !cur.iter().any(|&b| b) {
            return false;
        }
    }
    cur[n]
}

/// 候補を語に切ったもので、語の境目から境目までの読みが辞書の語の読みと同じ所を、その語に差し替えた候補を作る（bound の守り）。
/// `terms` は（表記, 読み）の並び（作った順）。
pub fn substitute(cand_words: &[Word], reading: &str, terms: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    let rl = clen(reading);
    let n = cand_words.len();
    for i in 0..n {
        let mut acc = String::new();
        for j in i..n.min(i + 6) {
            acc.push_str(&cand_words[j].r);
            let surf: String = cand_words[i..=j].iter().map(|x| x.s.as_str()).collect();
            for (w, r) in terms {
                if *r == acc && *w != surf {
                    let mut new: String = cand_words[..i].iter().map(|x| x.s.as_str()).collect();
                    new.push_str(w);
                    new.extend(cand_words[j + 1..].iter().map(|x| x.s.as_str()));
                    out.push(new);
                }
            }
            if clen(&acc) > rl {
                break;
            }
        }
    }
    out
}

/// 候補の中の辞書の語を、全部いっしょに差し替えた候補（左から、いちばん長く合うものを先に、重ねずに）。
/// `substitute` は語を1つずつ差し替えるので、1つの変換に辞書の語が2つあると、どちらか片方しか当たらなかった
/// （紹介の動画の下稽古：「ときたあおいは、ほしよみいしをもった。」→「と北葵は、星読み石を持った。」）。
/// 差し替えた所が無ければ None
pub fn substitute_all(cand_words: &[Word], terms: &[(String, String)]) -> Option<String> {
    let n = cand_words.len();
    let (mut out, mut changed, mut i) = (String::new(), false, 0);
    while i < n {
        let mut acc = String::new();
        let mut hit: Option<(usize, &str)> = None;
        for j in i..n.min(i + 6) {
            acc.push_str(&cand_words[j].r);
            if let Some((w, _)) = terms.iter().find(|(_, r)| *r == acc) {
                hit = Some((j, w.as_str()));
            }
        }
        match hit {
            Some((j, w)) => {
                let surf: String = cand_words[i..=j].iter().map(|x| x.s.as_str()).collect();
                changed |= surf != w;
                out.push_str(w);
                i = j + 1;
            }
            None => {
                out.push_str(&cand_words[i].s);
                i += 1;
            }
        }
    }
    changed.then_some(out)
}

/// 読みを推した用語（作品の設定資料に読みが無い語。D0246）を1番目の候補に当てる。左から、いちばん長く合うものを、重ねずに。
/// もうその字ならそのまま。`ok`（いまの字, 用語, 隣の漢字とつながった語の途中か）が断った所は替えず、`refused` に残す。読み2字までの用語は、読みの全体が同じときだけ。替わらなければ None
pub fn put_guessed(words: &[Word], terms: &[(String, String)], ok: &mut dyn FnMut(&str, &str, bool) -> bool, refused: &mut Vec<(String, String)>) -> Option<String> {
    let n = words.len();
    let kanji = |c: Option<char>| c.is_some_and(|c| ('一'..='鿿').contains(&c) || c == '々');
    let (mut out, mut changed, mut i) = (String::new(), false, 0);
    while i < n {
        let (mut acc, mut surf) = (String::new(), String::new());
        let mut hit: Option<(usize, String, bool)> = None;
        for j in i..n.min(i + 6) {
            acc.push_str(&words[j].r);
            surf.push_str(&words[j].s);
            if clen(&acc) <= 2 && !(i == 0 && j + 1 == n) {
                continue;
            }
            for (w, r) in terms.iter().filter(|(_, r)| *r == acc) {
                if *w == surf {
                    hit = Some((j, w.clone(), false));
                    break;
                }
                let mid = kanji(out.chars().next_back()) && kanji(surf.chars().next()) || kanji(surf.chars().next_back()) && words.get(j + 1).is_some_and(|x| kanji(x.s.chars().next()));
                if ok(&surf, w, mid) {
                    hit = Some((j, w.clone(), true));
                    break;
                }
                refused.push((w.clone(), r.clone()));
            }
        }
        match hit {
            Some((j, w, new)) => {
                changed |= new;
                out.push_str(&w);
                i = j + 1;
            }
            None => {
                out.push_str(&words[i].s);
                i += 1;
            }
        }
    }
    changed.then_some(out)
}

/// 候補を語に切ったもので、語の境目から境目までの所が、もう辞書の語（表記と読み）と同じか
/// 前の文で決まる同音語の組（`homonyms.tsv`）：（送りがなを除いた読み, 送りがなを除いた語の並び）
fn homonyms() -> &'static [(String, Vec<String>)] {
    static T: std::sync::OnceLock<Vec<(String, Vec<String>)>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let hira = |c: char| ('ぁ'..='ん').contains(&c);
        include_str!("homonyms.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut q = l.split('\t');
                let r = q.next().filter(|r| !r.is_empty())?;
                let ws: Vec<&str> = q.collect();
                // 送りがなは、組の全部で同じ終わりのかな（感じ・漢字のように片方だけなら、語の一部と見る）
                let tail: String = ws.first()?.chars().rev().take_while(|c| hira(*c)).collect::<Vec<_>>().into_iter().rev().collect();
                let tail = if ws.iter().all(|w| w.ends_with(&tail)) { tail } else { String::new() };
                Some((r.strip_suffix(&tail)?.to_string(), ws.iter().filter_map(|w| w.strip_suffix(&tail)).map(String::from).collect()))
            })
            .collect()
    })
}
/// 同音語の組の語か：（組, 語）。送りがなは字と読みで同じでなければならない（会っ／合っ は組、会議 は違う）
fn homonym_of(surf: &str, reading: &str) -> impl Iterator<Item = (usize, usize)> {
    let (surf, reading) = (surf.to_string(), reading.to_string());
    homonyms().iter().enumerate().filter_map(move |(g, (r, hs))| {
        let rest = reading.strip_prefix(r.as_str())?;
        hs.iter().position(|h| surf.strip_prefix(h.as_str()) == Some(rest)).map(|i| (g, i))
    })
}
/// 読みの中に、組の読みがあるか（無ければ、候補を語に分けて比べるまでもない）
pub fn has_homonym_reading(reading: &str) -> bool {
    homonyms().iter().any(|(r, _)| reading.contains(r.as_str()))
}
pub fn is_homonym(surf: &str, reading: &str) -> bool {
    homonym_of(surf, reading).next().is_some()
}
/// 2つの候補が、同じ所で同じ組の別の語を使っているか
pub fn homonyms_differ(a: &[Word], b: &[Word]) -> bool {
    let at = |ws: &[Word]| {
        let mut n = 0;
        ws.iter().map(|w| { let i = n; n += clen(&w.r); (i, w.clone()) }).collect::<Vec<_>>()
    };
    let b = at(b);
    at(a).iter().any(|(i, x)| {
        b.iter().any(|(j, y)| i == j && x.r == y.r && x.s != y.s && homonym_of(&x.s, &x.r).any(|(g, k)| homonym_of(&y.s, &y.r).any(|(h, l)| g == h && k != l)))
    })
}

pub fn has_term(cand_words: &[Word], terms: &[(String, String)]) -> bool {
    let n = cand_words.len();
    (0..n).any(|i| {
        let (mut acc, mut surf) = (String::new(), String::new());
        cand_words[i..n.min(i + 6)].iter().any(|w| {
            acc.push_str(&w.r);
            surf.push_str(&w.s);
            terms.iter().any(|(t, r)| *r == acc && *t == surf)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 推した用語：いちばん長く合うものを当て、断られた所は替えずに残す。短い読みは全体が同じときだけ
    #[test]
    fn guessed_terms_replace_only_what_they_may() {
        let ws = |v: &[(&str, &str)]| v.iter().map(|(s, r)| Word { s: s.to_string(), r: r.to_string() }).collect::<Vec<_>>();
        let t = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let terms = t(&[("聖典", "せいてん"), ("隊長", "たいちょう"), ("霧", "きり")]);
        let mut no = vec![];
        let got = put_guessed(&ws(&[("晴天", "せいてん"), ("の", "の"), ("体調", "たいちょう"), ("切り", "きり")]), &terms, &mut |s, _, _| s != "体調", &mut no);
        assert_eq!(got.as_deref(), Some("聖典の体調切り"));
        assert_eq!(no, t(&[("隊長", "たいちょう")]));
        assert_eq!(put_guessed(&ws(&[("切り", "きり")]), &terms, &mut |_, _, _| true, &mut vec![]).as_deref(), Some("霧"));
        // 「行｜商人」の途中の語は、つながった語の一部
        let mid = |w: &[(&str, &str)]| put_guessed(&ws(w), &t(&[("証人", "しょうにん")]), &mut |_, _, m| !m, &mut vec![]);
        assert_eq!(mid(&[("行", "ぎょう"), ("商人", "しょうにん"), ("が", "が")]), None);
        assert_eq!(mid(&[("その", "その"), ("商人", "しょうにん"), ("が", "が")]).as_deref(), Some("その証人が"));
        assert_eq!(put_guessed(&ws(&[("聖典", "せいてん")]), &terms, &mut |_, _, _| true, &mut vec![]), None);
    }
    #[test]
    fn passes_basic() {
        assert!(passes("剣を抜いた", "けんをぬいた"));
        assert!(!passes("わは", "わては"));
        assert!(passes("「魔法", "「まほう"));
    }
    #[test]
    fn substitute_all_puts_every_term_in_one_candidate() {
        let w = |s: &str, r: &str| Word { s: s.into(), r: r.into() };
        let terms: Vec<(String, String)> = vec![("鴇田蒼".into(), "ときたあおい".into()), ("星読み石".into(), "ほしよみいし".into()), ("灯里".into(), "あかり".into()), ("九条灯里".into(), "くじょうあかり".into())];
        // 名前は外れ、物の名前はもう合っている候補：両方そろった候補を作る
        let c = [w("時田", "ときた"), w("葵", "あおい"), w("は", "は"), w("、", "、"), w("星読み石", "ほしよみいし"), w("を", "を"), w("持った", "もった")];
        assert_eq!(substitute_all(&c, &terms).as_deref(), Some("鴇田蒼は、星読み石を持った"));
        // いちばん長く合うもの（九条灯里）を先に。短い「灯里」で切らない
        let c = [w("九条", "くじょう"), w("明かり", "あかり"), w("が", "が")];
        assert_eq!(substitute_all(&c, &terms).as_deref(), Some("九条灯里が"));
        // 全部もう合っていれば None
        let c = [w("鴇田蒼", "ときたあおい"), w("と", "と"), w("星読み石", "ほしよみいし")];
        assert_eq!(substitute_all(&c, &terms), None);
        // 辞書の語が無ければ None
        assert_eq!(substitute_all(&[w("雪", "ゆき")], &terms), None);
    }
    #[test]
    fn homonyms_differ_only_within_a_group_at_the_same_place() {
        let ws = |v: &[(&str, &str)]| v.iter().map(|(s, r)| Word { s: s.to_string(), r: r.to_string() }).collect::<Vec<_>>();
        assert!(homonyms_differ(&ws(&[("感じ", "かんじ"), ("が", "が")]), &ws(&[("漢字", "かんじ"), ("が", "が")])));
        assert!(homonyms_differ(&ws(&[("と", "と"), ("会っ", "あっ"), ("た", "た")]), &ws(&[("と", "と"), ("合っ", "あっ"), ("た", "た")])), "活用した形も");
        assert!(!homonyms_differ(&ws(&[("漢字", "かんじ")]), &ws(&[("漢字", "かんじ")])), "同じ語");
        assert!(!homonyms_differ(&ws(&[("幹事", "かんじ")]), &ws(&[("漢字", "かんじ")])), "組に無い語");
        assert!(!homonyms_differ(&ws(&[("の", "の"), ("感じ", "かんじ")]), &ws(&[("漢字", "かんじ"), ("の", "の")])), "別の所");
        assert!(is_homonym("機械", "きかい") && !is_homonym("機械", "からくり") && !is_homonym("会議", "かいぎ"));
        // 表の行は全部読める（2つ以上の語・漢字で始まる）
        assert!(homonyms().iter().all(|(r, hs)| !r.is_empty() && hs.len() >= 2 && hs.iter().all(|h| !h.is_empty())));
        assert_eq!(homonyms().len(), include_str!("homonyms.tsv").lines().filter(|l| !l.starts_with('#') && !l.is_empty()).count());
    }
    #[test]
    fn has_term_sees_a_span_already_spelled_like_the_term() {
        let w = |s: &str, r: &str| Word { s: s.into(), r: r.into() };
        let c = [w("すぐ", "すぐ"), w("に", "に"), w("勘", "かん")];
        assert!(has_term(&c, &[("すぐ".into(), "すぐ".into())]));
        assert!(!has_term(&c, &[("直ぐ".into(), "すぐ".into())]));
        assert!(has_term(&c, &[("すぐに".into(), "すぐに".into())]), "語をまたいでも");
    }
}
