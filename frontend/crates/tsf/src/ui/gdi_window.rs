use super::Anchor;
use crate::tsf::candidate_window::CandidateWindow;

/// In-process GDI candidate popup. Owns a `CandidateWindow` and tracks
/// visibility for `is_visible`.
pub struct GdiCandidateUi {
    inner: CandidateWindow,
    visible: bool,
    suggesting: bool,
    /// 六徳 IME：先読みの行だけの小窓を出している（`visible` には数えない。一覧の窓ではないので）
    look_alone: bool,
}

impl GdiCandidateUi {
    pub fn new(cfg: &setsuna_core::config::Config) -> Self {
        Self {
            inner: CandidateWindow::new(&cfg.ui.candidate_window, cfg.ui.candidate_window.page()),
            visible: false,
            suggesting: false,
            look_alone: false,
        }
    }
}

impl GdiCandidateUi {
    pub fn show(&mut self, candidates: &[String], selected: usize, anchor: Anchor) {
        // placed by its new size before it is shown: no flash where it was
        if let Some(caret) = anchor {
            self.inner.set_anchor(caret);
        }
        self.inner.set_marks(&[]);
        self.inner.show(candidates, selected);
        self.visible = true;
        self.look_alone = false;
        self.suggesting = false;
    }

    /// オリジナルIME：`show` に、「もしかして」の印を付ける行（`candidates` と同じ並び）を添えて
    pub fn show_marked(&mut self, candidates: &[String], selected: usize, anchor: Anchor, marks: &[bool]) {
        if let Some(caret) = anchor {
            self.inner.set_anchor(caret);
        }
        self.inner.set_marks(marks);
        self.inner.show(candidates, selected);
        self.visible = true;
        self.look_alone = false;
        self.suggesting = false;
    }

    pub fn hide(&mut self) {
        self.look_alone = false;
        self.inner.hide();
        self.inner.set_status("");
        self.visible = false;
        self.suggesting = false;
    }

    pub fn show_suggestions(&mut self, list: &[String], anchor: Anchor) {
        if let Some(caret) = anchor {
            self.inner.set_anchor(caret);
        }
        self.inner.show_suggestions(list);
        self.visible = true;
        self.look_alone = false;
        self.suggesting = true;
    }

    pub fn is_suggesting(&self) -> bool {
        self.visible && self.suggesting
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Rittoku IME：何か見えているか（一覧の窓か、先読みの行だけの小窓）。欄や窓が替わって消すときは、こちらで見る
    pub fn is_shown(&self) -> bool {
        self.visible || self.look_alone
    }

    pub fn set_on_select(&mut self, on_select: Box<dyn Fn(usize)>) {
        self.inner.set_on_select(on_select);
    }

    /// 六徳 IME：先読みの続きの文を、開いている一覧の下に出す（次の show・hide で消える）
    pub fn set_lookahead(&mut self, lines: &[String], selected: Option<usize>) {
        self.inner.set_lookahead(lines, selected);
    }

    /// 六徳 IME：先読みを出す。一覧の窓が開いていればその下へ。開いていなければ先読みの行だけの小窓を
    /// `anchor` に出す（エンジン側が、先読みの設定で「打っている間も出す」が入のときだけ頼む）。空の行は消す
    pub fn show_lookahead(&mut self, lines: &[String], selected: Option<usize>, anchor: Anchor) {
        if self.visible {
            self.inner.set_lookahead(lines, selected);
            return;
        }
        if lines.is_empty() {
            if self.look_alone {
                self.look_alone = false;
                self.inner.hide();
            }
            return;
        }
        if let Some(caret) = anchor {
            self.inner.set_anchor(caret);
        }
        self.inner.show_lookahead_alone(lines, selected);
        self.look_alone = true;
    }

    pub fn set_status(&mut self, status: &str) {
        self.inner.set_status(status);
    }

    pub fn set_on_pin(&mut self, on_pin: Box<dyn Fn(usize)>) {
        self.inner.set_on_pin(on_pin);
    }

    /// 右クリックで固定した行（元の `set_marks`。Rittoku では「もしかして」の印の marks と分けて pins と呼ぶ）
    pub fn set_pins(&mut self, pins: &[usize]) {
        self.inner.set_pins(pins);
    }

    /// 覚えた候補の行（「学」の印と、選んでいるあいだの消し方の案内）
    pub fn set_learned(&mut self, learned: &[usize]) {
        self.inner.set_learned(learned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 先読みの行だけの小窓は一覧の窓に数えないが、欄が替わったときに消す物には数える
    /// （数えていなかったので、別の窓が前を取ると小窓が画面に残った。0.11.6 まで）
    #[test]
    fn a_lookahead_alone_counts_as_shown_until_hidden() {
        let mut ui = GdiCandidateUi {
            inner: CandidateWindow::without_window(),
            visible: false,
            suggesting: false,
            look_alone: false,
        };
        assert!(!ui.is_shown());
        ui.show_lookahead(&["傘の下で待った。".to_string()], None, None);
        assert!(!ui.is_visible(), "一覧の窓ではない");
        assert!(ui.is_shown(), "見えているので、消す物に数える");
        ui.hide();
        assert!(!ui.is_shown());
    }
}
