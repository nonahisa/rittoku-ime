// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME：「もしかして」の添え書き
pub(crate) const TYPO_NOTE: &str = "もしかして";

/// 候補ごとの右の欄の字。`marks` が true の行は「もしかして」、ほかは字の形（ひらがな・[全] カタカナ など）
pub(crate) fn notes_for(candidates: &[String], marks: &[bool]) -> Vec<String> {
    candidates
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if marks.get(i).copied().unwrap_or(false) {
                TYPO_NOTE.to_string()
            } else {
                setsuna_core::char_forms::annotation(c)
                    .unwrap_or_default()
                    .to_string()
            }
        })
        .collect()
}

/// `notes_for` の頭に、固定した行は「固」、覚えた行は「学」を付ける（固定した行は、固定が決めているので「固」だけ）
pub(crate) fn notes_with_marks(candidates: &[String], marks: &[bool], pins: &[usize], learned: &[usize]) -> Vec<String> {
    notes_for(candidates, marks)
        .into_iter()
        .enumerate()
        .map(|(i, note)| {
            let mark = if pins.contains(&i) { "固" } else if learned.contains(&i) { "学" } else { "" };
            [mark, &note].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
        })
        .collect()
}

/// 六徳 IME：先読みの1行の字の数の上限（長い行は … で切る。窓が画面の幅を超えないように）
pub(crate) const LOOKAHEAD_CHARS: usize = 40;

/// `s` を `n` 字までに（超えた分は … にする）
pub(crate) fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
    t.push('…');
    t
}

impl CandidateWindow {
    /// オリジナルIME：次の `show` の一覧で「もしかして」の印を付ける行（空：付けない）
    pub fn set_marks(&mut self, marks: &[bool]) {
        if let Some(d) = self.data() {
            d.marks = marks.to_vec();
        }
    }

    /// 窓を作らない形（試しで、画面に出さずに出し入れの数え方だけを見る）
    #[cfg(test)]
    pub(crate) fn without_window() -> Self {
        Self { hwnd: HWND::default(), anchor: None }
    }

    /// 六徳 IME：一覧の無い、先読みの行だけの小窓を出す（打っている間、候補の窓が無いとき。
    /// 先読みの設定の「打っている間も出す」が入のときだけ呼ばれる）
    pub fn show_lookahead_alone(&mut self, lines: &[String], selected: Option<usize>) {
        if let Some(d) = self.data() {
            d.suggest = false;
            d.look_alone = true;
            d.status.clear();
            d.marks.clear();
            d.pins.clear();
            d.learned.clear();
            d.lookahead = lines.iter().take(5).map(|l| cut(l, LOOKAHEAD_CHARS)).collect();
            d.look_sel = selected.filter(|&i| i < d.lookahead.len());
        }
        self.render(&[], 0);
    }

    /// 六徳 IME：先読みの続きの文を、開いている一覧の下に出す（窓が閉じていれば出さない。次の show・hide で消える）
    pub fn set_lookahead(&mut self, lines: &[String], selected: Option<usize>) {
        let hwnd = self.hwnd;
        let visible = hwnd.0 as usize != 0 && unsafe { IsWindowVisible(hwnd) }.as_bool();
        if !visible {
            return;
        }
        let Some(d) = self.data() else {
            return;
        };
        // 続きの文は2〜3行、次の語（予測の形）は3〜5個
        d.lookahead = lines.iter().take(5).map(|l| cut(l, LOOKAHEAD_CHARS)).collect();
        d.look_sel = selected.filter(|&i| i < d.lookahead.len());
        let (list, selected) = (d.candidates.clone(), d.selected);
        self.render(&list, selected);
    }
}
