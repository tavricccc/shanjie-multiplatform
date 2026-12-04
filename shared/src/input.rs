use crate::{protocol::Snapshot, profile::Document};
use shanjie_core::ffi::ShanjieKey;
use std::{collections::HashMap, fs, path::Path};
/// Visible columns in a top-to-bottom expanded grid.
pub const GRID_COLUMNS: usize = 3;
pub const CANDIDATE_PAGE_SIZE: usize = 10;
pub const HORIZONTAL_COLUMNS: usize = 5;
pub fn candidate_digit(ch: u32) -> Option<usize> {
    match ch {
        49..=57 => Some((ch - 49) as usize),
        48 => Some(CANDIDATE_PAGE_SIZE - 1),
        _ => None,
    }
}
/// The two core calls the phonetic helpers need; the platform engine implements it.
pub trait Core { fn key(&mut self, key: ShanjieKey) -> Option<Snapshot>; fn reset(&mut self, discard: bool) -> Option<Snapshot>; }
pub fn punctuation(key: ShanjieKey) -> &'static str {
    let shift = key.modifiers & 1 != 0;
    match key.ch as u8 as char {
        ',' => {
            if shift {
                "〈"
            } else {
                "，"
            }
        }
        '.' => {
            if shift {
                "〉"
            } else {
                "。"
            }
        }
        '/' => {
            if shift {
                "？"
            } else {
                "／"
            }
        }
        '1' => "！",
        '2' if shift => "＠",
        '3' if shift => "＃",
        '4' if shift => "＄",
        '5' if shift => "％",
        '6' if shift => "＾",
        '7' if shift => "＆",
        '8' if shift => "＊",
        '-' => if shift { "＿" } else { "－" },
        ';' => {
            if shift {
                "："
            } else {
                "；"
            }
        }
        '[' => {
            if shift {
                "『"
            } else {
                "「"
            }
        }
        ']' => {
            if shift {
                "』"
            } else {
                "」"
            }
        }
        '9' => "（",
        '0' => "）",
        '\\' => if shift { "｜" } else { "、" },
        '\'' => {
            if shift {
                "＂"
            } else {
                "、"
            }
        }
        '=' => {
            if shift {
                "＋"
            } else {
                "＝"
            }
        }
        '`' => if shift { "～" } else { "｀" },
        _ => "",
    }
}
pub fn is_punctuation(k: ShanjieKey) -> bool {
    k.kind == 1
        && [2, 3].contains(&k.modifiers)
        && ",./1;[]90`\\'=".contains(k.ch as u8 as char)
        && (!"190".contains(k.ch as u8 as char) || k.modifiers == 3)
}
pub fn pending(s: &Snapshot) -> bool {
    s.reading_hint || s.phonetic_pending
}
/// What the candidate panel draws. Without the reading panel it only gets what upstream's panel shows: the composition
/// stays in the App, so a state with no candidates and no hint closes the panel. Hints always draw.
/// Presentation while the current prediction is owed. The input state keeps the real empty row.
pub fn prediction_wait_view(mut state: Snapshot, previous: &Snapshot) -> Snapshot {
    if state.prediction_pending && state.candidates.is_empty() && previous.prediction
        && !previous.reading_hint && !previous.associated
    {
        state.candidates = previous.candidates.clone();
        state.total = previous.total;
        state.first = previous.first;
        state.columns = previous.columns;
        state.prediction = true;
        state.selected = None;
    }
    state
}

pub fn panel_view(mut s: Snapshot, reading_panel: bool, english_hint: bool) -> Snapshot {
    if !reading_panel && !s.reading_hint {
        s.preedit.clear();
        s.cursor = 0;
    }
    // Without the hint an English run alone gives the panel nothing to show; with a composition row the run stays for its underline.
    if !english_hint && s.preedit.is_empty() && s.candidates.is_empty() {
        s.english_run_utf16_len = 0;
    }
    s
}
/// Display-width conversion only; the core retains its original text for switching back.
pub fn full_width(text: &str) -> String {
    text.chars().map(|c| match c {
        ' ' => '\u{3000}',
        '!'..='~' => char::from_u32(c as u32 + 0xfee0).unwrap(),
        _ => c,
    }).collect()
}
#[cfg(test)]
mod width_tests {
    #[test]
    fn full_width_changes_ascii_without_rewriting_chinese_or_emoji() {
        let original = "A0z -_. 中，。😀";
        assert_eq!(super::full_width(original), "Ａ０ｚ　－＿．　中，。😀");
        assert_eq!(super::full_width("Ａ１　中"), "Ａ１　中");
    }
}

/// Whether this key runs `[candidates] right_action` in an open list: → in both interactions, Tab too in the Windows one,
/// where the two act together as in Microsoft Bopomofo. The Shanjie interaction leaves Tab to the core, as upstream.
pub fn right_action_key(k: &ShanjieKey, s: &Snapshot, windows: bool) -> bool {
    (k.kind == 8 || (windows && k.kind == 13)) && k.modifiers == 0 && !s.prediction && !s.candidates.is_empty()
}
/// Page Up／Page Down page an open list (not the prediction row), without modifiers.
pub fn pages_candidates(s: &Snapshot, modifiers: u32) -> bool {
    modifiers == 0 && !s.candidates.is_empty() && !s.prediction
}
/// The first item of the page Page Up／Page Down goes to from `selected`, or `None` when it stays.
/// With `wrap` the ends cycle, as Microsoft Bopomofo's Page Up does on the first page.
pub fn page_target(selected: usize, len: usize, forward: bool, wrap: bool) -> Option<usize> {
    let (page, last) = (selected / CANDIDATE_PAGE_SIZE, len.max(1).div_ceil(CANDIDATE_PAGE_SIZE) - 1);
    let target = match forward {
        true if page < last => page + 1,
        false if page > 0 => page - 1,
        true if wrap => 0,
        false if wrap => last,
        _ => page,
    };
    (target != page).then_some(target * CANDIDATE_PAGE_SIZE)
}
pub fn candidate_key(mut k: ShanjieKey, s: &Snapshot, windows: bool) -> ShanjieKey {
    if s.candidates.is_empty() || k.modifiers != 0 || (s.prediction && s.selected.is_none()) {
        return k;
    }
    // Expanded arrows follow the core's visual rows. Collapsed arrows step one item.
    k.kind = match k.kind {
        // Windows: in an entered English completion row the second Tab completes, as in a command line; the arrows still move.
        13 if windows && s.prediction && s.english_run_utf16_len != 0 => 3,
        10 if s.columns == 0 => 8,
        9 if s.columns == 0 => 7,
        13 if windows => 8,
        kind => kind,
    };
    k
}
#[cfg(test)]
mod candidate_tests {
    use super::*;
    #[test]
    fn waiting_prediction_is_a_separate_inert_presentation() {
        let old = Snapshot { prediction: true, candidates: vec!["舊候選".into()], selected: Some(0), total: 1, ..Snapshot::default() };
        let pending = Snapshot { preedit: "新組字".into(), prediction_pending: true, ..Snapshot::default() };
        let view = prediction_wait_view(pending.clone(), &old);
        assert!(pending.candidates.is_empty());
        assert_eq!(view.preedit, pending.preedit);
        assert_eq!(view.candidates, old.candidates);
        assert!(view.prediction_pending && view.selected.is_none());
        let ready = Snapshot { candidates: vec!["新候選".into()], ..Snapshot::default() };
        assert_eq!(prediction_wait_view(ready.clone(), &view).candidates, ready.candidates);
        assert!(prediction_wait_view(pending.clone(), &Snapshot { associated: true, ..old.clone() }).candidates.is_empty());
        assert!(prediction_wait_view(pending, &Snapshot { reading_hint: true, ..old }).candidates.is_empty());
    }
    #[test]
    fn tab_shares_the_right_action_in_the_windows_interaction_only() {
        let key = |kind, modifiers| ShanjieKey { kind, ch: 0, modifiers };
        let list = Snapshot { candidates: vec!["字".into(); 9], selected: Some(0), ..Default::default() };
        assert!(right_action_key(&key(13, 0), &list, true) && right_action_key(&key(8, 0), &list, true));
        assert!(!right_action_key(&key(13, 0), &list, false) && right_action_key(&key(8, 0), &list, false));
        assert!(!right_action_key(&key(13, 1), &list, true), "Shift+Tab is not the action");
        let prediction = Snapshot { prediction: true, ..list.clone() };
        assert!(!right_action_key(&key(13, 0), &prediction, true), "the prediction row keeps its own Tab");
        assert!(!right_action_key(&key(13, 0), &Snapshot::default(), true), "no list, no action");
        // Without an action (none) Tab is the next candidate in the Windows interaction; the Shanjie one hands it to the core.
        assert_eq!(candidate_key(key(13, 0), &list, true).kind, 8);
        assert_eq!(candidate_key(key(13, 0), &list, false).kind, 13);
    }
    #[test]
    fn tab_completes_an_entered_english_row_in_the_windows_interaction_only() {
        let key = |kind| ShanjieKey { kind, ch: 0, modifiers: 0 };
        let english = Snapshot { candidates: vec!["hello".into(), "help".into()], selected: Some(0), prediction: true,
            english_run_utf16_len: 3, ..Default::default() };
        assert_eq!(candidate_key(key(13), &english, true).kind, 3, "the second Tab completes");
        assert_eq!(candidate_key(key(13), &english, false).kind, 13, "the Shanjie interaction keeps upstream's next item");
        assert_eq!(candidate_key(key(10), &english, true).kind, 8, "arrows still move");
        let shift_tab = ShanjieKey { modifiers: 1, ..key(13) };
        assert_eq!(candidate_key(shift_tab, &english, true).kind, 13, "Shift+Tab still leaves the row");
        let unentered = Snapshot { selected: None, ..english.clone() };
        assert_eq!(candidate_key(key(13), &unentered, true).kind, 13, "the first Tab enters the row");
        let chinese = Snapshot { english_run_utf16_len: 0, ..english };
        assert_eq!(candidate_key(key(13), &chinese, true).kind, 8, "a Chinese prediction row keeps Tab as next");
    }
    #[test]
    fn page_keys_need_an_open_list_and_cycle_only_with_wrap() {
        let list = Snapshot { candidates: vec!["字".into(); 9], selected: Some(0), ..Default::default() };
        assert!(pages_candidates(&list, 0));
        assert!(!pages_candidates(&list, 1) && !pages_candidates(&list, 2), "modified keys go to the App");
        assert!(!pages_candidates(&Snapshot { prediction: true, ..list.clone() }, 0));
        assert!(!pages_candidates(&Snapshot::default(), 0));
        for (selected, len, forward, wrap, expected) in [(4, 23, true, true, Some(10)), (13, 23, true, true, Some(20)),
            (22, 23, true, true, Some(0)), (22, 23, true, false, None), (4, 23, false, true, Some(20)),
            (4, 23, false, false, None), (13, 23, false, false, Some(0)), (3, 9, true, true, None), (3, 9, false, true, None),
            (3, 10, true, true, None), (3, 10, false, true, None)] {
            assert_eq!(page_target(selected, len, forward, wrap), expected, "{selected}/{len} forward={forward} wrap={wrap}");
        }
    }
    #[test]
    fn zero_selects_the_tenth_symbol_and_shift_zero_the_tenth_association() {
        let p = Document::parse("").unwrap();
        let zero = ShanjieKey { kind: 1, ch: '0' as u32, modifiers: 0 };
        let mut symbols = Special::default();
        symbols.mode = 4;
        assert_eq!(symbols.view().candidates.len(), 10);
        let expected = symbols.view().candidates[9].clone();
        assert_eq!(symbols.key(zero, &p).commit, expected);
        symbols.mode = 4;
        let page = symbols.page(true, false);
        assert_eq!(page.first, 10);
        assert_eq!(symbols.key(zero, &p).commit, page.candidates[9]);
        let mut associated = Associated::default();
        associated.open((1..=20).map(|i| format!("詞{i}")).collect(), Snapshot::default());
        assert_eq!(associated.view().candidates.len(), 10);
        assert!(!associated.handles(zero), "unmodified zero keeps its ordinary input meaning");
        let shifted = ShanjieKey { modifiers: 1, ..zero };
        assert!(associated.handles(shifted));
        associated.page(true, false);
        assert_eq!(associated.key(shifted).commit, "詞20");
    }
    #[test]
    fn both_interactions_preserve_expanded_arrows_and_step_collapsed_items() {
        let mut state = Snapshot { candidates: vec!["字".into(); 18], selected: Some(0), ..Default::default() };
        for windows in [true, false] {
            for (kind, expected) in [(7,7), (8,8), (9,7), (10,8), (13, if windows { 8 } else { 13 })] {
                assert_eq!(candidate_key(ShanjieKey { kind, ch: 0, modifiers: 0 }, &state, windows).kind, expected);
            }
            state.columns = 3; state.selected = Some(3);
            assert_eq!(candidate_key(ShanjieKey { kind: 9, ch: 0, modifiers: 0 }, &state, windows).kind, 9);
            assert_eq!(candidate_key(ShanjieKey { kind: 10, ch: 0, modifiers: 0 }, &state, windows).kind, 10);
            state.selected = Some(2);
            assert_eq!(candidate_key(ShanjieKey { kind: 9, ch: 0, modifiers: 0 }, &state, windows).kind, 9);
            state.prediction = true; state.selected = None;
            assert_eq!(candidate_key(ShanjieKey { kind: 10, ch: 0, modifiers: 0 }, &state, windows).kind, 10);
            state.columns = 0; state.prediction = false; state.selected = Some(0);
        }
    }
}

const SYMBOLS: &str =
    "，。？！；：、（）「」『』【】《》〈〉—…～·「」＋－×÷＝≠≤≥±∞√％‰℃℉°′″→←↑↓★☆○●□■△▲◎※〒＄€£¥";
#[derive(Clone, Default)]
pub struct Special {
    pub mode: u32,
    digits: String,
    selected: usize,
}
impl Special {
    pub fn starts(k: ShanjieKey, p: &Document) -> bool {
        k.kind == 1
            && ((k.ch == 96
                && k.modifiers == 0
                && (p.flag("shortcuts", "backquote_symbols", p.get("profile", "interaction", "windows") == "windows")
                    || p.flag("shortcuts", "code_input", true)))
                || (p.flag("shortcuts", "symbol_keyboard", true) && k.ch == 44 && k.modifiers == 6))
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    /// Whether the symbol grid is open for Page Up／Page Down.
    pub fn grid(&self) -> bool {
        self.mode == 4
    }
    pub fn page(&mut self, forward: bool, wrap: bool) -> Snapshot {
        if let Some(start) = page_target(self.selected, SYMBOLS.chars().count(), forward, wrap).filter(|_| self.grid()) {
            self.selected = start;
        }
        self.view()
    }
    fn view(&self) -> Snapshot {
        let mut s = Snapshot {
            handled: true,
            ..Default::default()
        };
        if self.mode == 4 {
            s.preedit = "符號".into();
            s.cursor = 2;
            s.first = (self.selected / CANDIDATE_PAGE_SIZE * CANDIDATE_PAGE_SIZE) as u32;
            s.total = SYMBOLS.chars().count() as u32;
            s.candidates = SYMBOLS
                .chars()
                .skip(s.first as usize)
                .take(CANDIDATE_PAGE_SIZE)
                .map(|c| c.to_string())
                .collect();
            s.selected = Some(self.selected - s.first as usize);
        } else if self.mode != 0 {
            s.preedit = format!(
                "`{}{}",
                match self.mode {
                    2 => "U",
                    3 => "B",
                    _ => "",
                },
                self.digits
            );
            s.cursor = s.preedit.encode_utf16().count() as u32;
        }
        s
    }
    pub fn pick(&mut self, index: usize) -> Snapshot {
        let s = self.view();
        if self.mode == 4 {
            if let Some(word) = s.candidates.get(index) {
                let out = Snapshot {
                    handled: true,
                    commit: word.clone(),
                    ..Default::default()
                };
                self.clear();
                return out;
            }
        }
        s
    }
    pub fn key(&mut self, k: ShanjieKey, p: &Document) -> Snapshot {
        if self.mode == 0 {
            self.mode = if k.ch == 44 { 4 } else { 1 };
            return self.view();
        }
        if k.kind == 6 {
            self.clear();
            return self.view();
        }
        if self.mode == 4 {
            if k.modifiers == 0 {
                match k.kind {
                    1 => { if let Some(index) = candidate_digit(k.ch) { return self.pick(index); } }
                    3 => return self.pick(self.selected % CANDIDATE_PAGE_SIZE),
                    10 | 8 | 13 => {
                        self.selected = (self.selected + 1).min(SYMBOLS.chars().count() - 1)
                    }
                    9 | 7 => self.selected = self.selected.saturating_sub(1),
                    2 if p.flag("candidates", "space_pages", true) => {
                        let next = self.selected / CANDIDATE_PAGE_SIZE * CANDIDATE_PAGE_SIZE + CANDIDATE_PAGE_SIZE;
                        if next < SYMBOLS.chars().count() {
                            self.selected = next;
                        } else if p.flag("candidates", "wrap_pages", true) {
                            self.selected = 0;
                        }
                    }
                    4 => self.clear(),
                    _ => {}
                }
            }
            return self.view();
        }
        if self.mode == 1 && k.kind == 3 {
            self.clear();
            return Snapshot {
                handled: true,
                commit: "`".into(),
                ..Default::default()
            };
        }
        if k.kind == 4 {
            if !self.digits.is_empty() {
                self.digits.pop();
            } else if self.mode != 1 {
                self.mode = 1;
            } else {
                self.clear();
            }
            return self.view();
        }
        let ch = char::from_u32(k.ch).unwrap_or('\0');
        if self.mode == 1 && k.kind == 1 && k.modifiers & 30 == 0 {
            let lower = ch.to_ascii_lowercase();
            if p.flag("shortcuts", "code_input", true) && lower == 'u' {
                self.mode = 2;
                return self.view();
            }
            if p.flag("shortcuts", "backquote_symbols", p.get("profile", "interaction", "windows") == "windows") {
                let text = punctuation(k);
                if !text.is_empty() {
                    self.clear();
                    return Snapshot {
                        handled: true,
                        // A mapped backquote mark returns to normal composition;
                        // Unicode, Big5 and the symbol grid still commit directly.
                        preedit: text.into(),
                        cursor: text.encode_utf16().count() as u32,
                        ..Default::default()
                    };
                }
            }
        }
        if self.mode == 2
            && k.kind == 1
            && k.modifiers & 30 == 0
            && ch.is_ascii_hexdigit()
        {
            if self.digits.len() < 6 {
                self.digits.push(ch);
            }
            return self.view();
        }
        if [2, 3].contains(&k.kind) && !self.digits.is_empty() {
            let code = u32::from_str_radix(&self.digits, 16).unwrap();
            let text = char::from_u32(code)
                .filter(|c| *c != '\0')
                .map(|c| c.to_string())
                .unwrap_or_default();
            if !text.is_empty() {
                self.clear();
                return Snapshot {
                    handled: true,
                    commit: text,
                    ..Default::default()
                };
            }
        }
        self.view()
    }
}
#[derive(Clone, Default)]
pub struct Associated {
    words: Vec<String>,
    selected: usize,
    base: Snapshot,
}
impl Associated {
    pub fn active(&self) -> bool {
        !self.words.is_empty()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn open(&mut self, words: Vec<String>, mut base: Snapshot) {
        base.commit.clear();
        base.candidates.clear();
        base.prediction = false;
        *self = Self {
            words,
            base,
            selected: 0,
        };
    }
    pub fn view(&self) -> Snapshot {
        let mut s = self.base.clone();
        s.handled = true;
        s.associated = true;
        if self.active() {
            s.first = (self.selected / CANDIDATE_PAGE_SIZE * CANDIDATE_PAGE_SIZE) as u32;
            s.total = self.words.len() as u32;
            s.candidates = self
                .words
                .iter()
                .skip(s.first as usize)
                .take(CANDIDATE_PAGE_SIZE)
                .cloned()
                .collect();
            s.selected = Some(self.selected - s.first as usize);
            s.columns = 0;
        }
        s
    }
    pub fn handles(&self, k: ShanjieKey) -> bool {
        self.active()
            && if k.kind == 1 {
                k.modifiers == 1 && candidate_digit(k.ch).is_some()
            } else {
                k.modifiers == 0 && [2, 6].contains(&k.kind)
            }
    }
    pub fn page(&mut self, forward: bool, wrap: bool) -> Snapshot {
        if let Some(start) = page_target(self.selected, self.words.len(), forward, wrap) {
            self.selected = start;
        }
        self.view()
    }
    pub fn pick(&mut self, index: usize) -> Snapshot {
        let frame = self.view();
        if let Some(word) = frame.candidates.get(index) {
            let out = Snapshot {
                handled: true,
                commit: word.clone(),
                ..Default::default()
            };
            self.clear();
            out
        } else {
            frame
        }
    }
    pub fn key(&mut self, k: ShanjieKey) -> Snapshot {
        match k.kind {
            1 => { if let Some(index) = candidate_digit(k.ch) { return self.pick(index); } }
            3 => return self.pick(self.selected % CANDIDATE_PAGE_SIZE),
            6 => {
                let mut s = self.base.clone();
                s.handled = true;
                self.clear();
                return s;
            }
            2 => {
                self.selected = self.selected / CANDIDATE_PAGE_SIZE * CANDIDATE_PAGE_SIZE + CANDIDATE_PAGE_SIZE;
                if self.selected >= self.words.len() {
                    self.selected = 0;
                }
            }
            10 | 8 | 13 => self.selected = (self.selected + 1).min(self.words.len() - 1),
            9 | 7 => self.selected = self.selected.saturating_sub(1),
            _ => {}
        }
        self.view()
    }
}
#[derive(Clone)]
struct Entry {
    keys: String,
    score: f64,
}
#[derive(Clone, Default)]
pub struct Pinyin {
    index: std::sync::Arc<HashMap<String, Entry>>,
    pub pending: String,
    base: Snapshot,
}
impl Pinyin {
    pub fn load(data: &Path, taiwan: bool) -> std::io::Result<Self> {
        let mut out = Self::default();
        let mut spellings = HashMap::new();
        for line in fs::read_to_string(data.join("pinyin-map.tsv"))?.lines() {
            let f: Vec<_> = line.split_whitespace().collect();
            if f.len() != 3 {
                continue;
            }
            let mut roman = f[if taiwan { 2 } else { 1 }].to_owned();
            if !taiwan && (f[0].starts_with("ㄋㄩ") || f[0].starts_with("ㄌㄩ")) {
                roman = format!("{}v{}", &roman[..1], &roman[2..]);
            }
            spellings.insert(f[0].to_owned(), roman);
        }
        let symbols: Vec<_> =
            "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ"
                .chars()
                .collect();
        let keys = b"1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-";
        for file in ["mcbpmf-data.txt", "overlay-add.tsv", "sandhi-add.tsv"] {
            for line in fs::read_to_string(data.join(file))?.lines() {
                if line.starts_with(['#', '_']) {
                    continue;
                }
                let f: Vec<_> = line.split_whitespace().collect();
                if f.len() < 3 {
                    continue;
                }
                let Ok(score) = f[2].parse::<f64>() else {
                    continue;
                };
                let mut plain = String::new();
                let mut toned = String::new();
                let mut sequence = String::new();
                let mut valid = true;
                for part in f[0].split('-') {
                    let mut tone = 1;
                    let sound: String = part
                        .chars()
                        .filter(|c| {
                            if let Some(i) = "ˊˇˋ˙".chars().position(|m| m == *c) {
                                tone = i + 2;
                                false
                            } else {
                                true
                            }
                        })
                        .collect();
                    let Some(spelling) = spellings.get(&sound) else {
                        valid = false;
                        break;
                    };
                    plain += spelling;
                    toned += &format!("{spelling}{tone}");
                    for symbol in sound.chars() {
                        let Some(i) = symbols.iter().position(|c| *c == symbol) else {
                            valid = false;
                            break;
                        };
                        sequence.push(keys[i] as char);
                    }
                    sequence.push([' ', '6', '3', '4', '7'][tone - 1]);
                }
                if valid {
                    for roman in [plain.clone(), toned.clone()] {
                        out.add(roman, &sequence, score);
                    }
                    if !taiwan {
                        out.add(
                            plain.replace("nve", "nue").replace("lve", "lue"),
                            &sequence,
                            score,
                        );
                        out.add(
                            toned.replace("nve", "nue").replace("lve", "lue"),
                            &sequence,
                            score,
                        );
                    }
                }
            }
        }
        Ok(out)
    }
    fn add(&mut self, roman: String, keys: &str, score: f64) {
        if !self.index.get(&roman).is_some_and(|e| e.score >= score) {
            std::sync::Arc::make_mut(&mut self.index).insert(
                roman,
                Entry {
                    keys: keys.into(),
                    score,
                },
            );
        }
    }
    pub fn enabled(&self) -> bool {
        !self.index.is_empty()
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.base = Snapshot::default();
    }
    pub fn handles(&self, k: ShanjieKey) -> bool {
        self.enabled()
            && k.modifiers & 30 == 0
            && (!self.pending.is_empty()
                || (k.kind == 1 && (97..=122).contains(&k.ch) && k.modifiers == 0))
    }
    fn preview(&self) -> Snapshot {
        let mut s = self.base.clone();
        s.handled = true;
        s.commit.clear();
        s.candidates.clear();
        s.selected = None;
        let units: Vec<u16> = s.preedit.encode_utf16().collect();
        let (left, right) = units.split_at(s.cursor as usize);
        s.preedit = format!(
            "{}{}{}",
            String::from_utf16(left).unwrap(),
            self.pending,
            String::from_utf16(right).unwrap()
        );
        s.cursor += self.pending.len() as u32;
        s
    }
    fn convert(&mut self, e: &mut impl Core, ascii: bool) -> Option<Snapshot> {
        let roman = self.pending.replace(' ', "");
        if roman.is_empty() {
            self.pending.clear();
            return Some(self.base.clone());
        }
        let mut plans = vec![(f64::NEG_INFINITY, String::new()); roman.len() + 1];
        plans[0].0 = 0.0;
        for end in 1..=roman.len() {
            for start in 0..end {
                if let Some(entry) = self.index.get(&roman[start..end]) {
                    let score = plans[start].0 + entry.score - 0.5;
                    if score > plans[end].0 {
                        plans[end] = (score, format!("{}{}", plans[start].1, entry.keys));
                    }
                }
            }
        }
        if plans.last()?.1.is_empty() {
            if !ascii {
                return Some(self.preview());
            }
            let mut s = e.reset(false)?;
            s.commit += &self.pending;
            s.handled = true;
            self.clear();
            return Some(s);
        }
        let mut committed = String::new();
        let mut s = Snapshot::default();
        for ch in plans.last()?.1.bytes() {
            s = e.key(ShanjieKey {
                kind: if ch == b' ' { 2 } else { 1 },
                ch: ch as u32,
                modifiers: 0,
            })?;
            committed += &s.commit;
        }
        s.commit = committed;
        self.pending.clear();
        self.base = s.clone();
        Some(s)
    }
    pub fn key(
        &mut self,
        k: ShanjieKey,
        e: &mut impl Core,
        current: Snapshot,
        ascii: bool,
        space: bool,
    ) -> Option<Snapshot> {
        if self.pending.is_empty() {
            self.base = current;
            self.base.commit.clear();
            if !self.base.candidates.is_empty() {
                self.base = e.key(ShanjieKey {
                    kind: 6,
                    ch: 0,
                    modifiers: 0,
                })?;
            }
        }
        if k.kind == 1 && (97..=122).contains(&k.ch) && k.modifiers == 0 {
            if self.pending.len() < 64 {
                self.pending.push(k.ch as u8 as char);
            }
            return Some(self.preview());
        }
        if k.kind == 1 && (49..=53).contains(&k.ch) && k.modifiers == 0 {
            self.pending.push(k.ch as u8 as char);
            return self.convert(e, ascii);
        }
        if k.kind == 4 {
            self.pending.pop();
            return Some(self.preview());
        }
        if k.kind == 6 {
            self.pending.clear();
            let mut s = self.base.clone();
            s.handled = true;
            return Some(s);
        }
        if k.kind == 2 && !space && !self.pending.ends_with(' ') {
            self.pending.push(' ');
            return Some(self.preview());
        }
        let s = self.convert(e, ascii)?;
        if !self.pending.is_empty() || k.kind == 2 {
            return Some(s);
        }
        let committed = s.commit;
        let mut s = e.key(k)?;
        s.commit = committed + &s.commit;
        Some(s)
    }
}

#[cfg(test)]
mod special_tests {
    use super::*;
    #[test]
    fn enter_commits_a_bare_backquote_and_leaves_special_input() {
        for settings in [
            "[profile]\ninteraction=windows\n[shortcuts]\ncode_input=0\n",
            "[profile]\ninteraction=shanjie\n[shortcuts]\nbackquote_symbols=0\ncode_input=1\n",
        ] {
            let prefs = Document::parse(settings).unwrap();
            let mut special = Special::default();
            let backquote = ShanjieKey { kind: 1, ch: 96, modifiers: 0 };
            assert!(Special::starts(backquote, &prefs));
            assert_eq!(special.key(backquote, &prefs).preedit, "`");
            let out = special.key(ShanjieKey { kind: 3, ch: 0, modifiers: 0 }, &prefs);
            assert!(out.handled);
            assert_eq!(out.commit, "`");
            assert!(out.preedit.is_empty() && out.candidates.is_empty());
            assert_eq!(special.mode, 0);
        }
    }
    #[test]
    fn backquote_defaults_follow_interaction_and_explicit_opt_out() {
        for (settings, expected) in [("[profile]\ninteraction=windows\n", true), ("[profile]\ninteraction=shanjie\n", false), ("[profile]\ninteraction=windows\n[shortcuts]\nbackquote_symbols=0\n", false)] {
            let prefs = Document::parse(settings).unwrap();
            let mut special = Special::default();
            special.key(ShanjieKey { kind: 1, ch: 96, modifiers: 0 }, &prefs);
            let result = special.key(ShanjieKey { kind: 1, ch: 44, modifiers: 0 }, &prefs);
            assert!(result.commit.is_empty());
            assert_eq!(result.preedit, if expected { "，" } else { "`" });
            assert_eq!(special.mode, if expected { 0 } else { 1 });
        }
    }
    #[test]
    fn backquote_b_is_not_a_code_input() {
        let prefs = Document::default();
        let mut special = Special::default();
        let mut commit = String::new();
        for ch in "`bA440".chars() { commit += &special.key(ShanjieKey { kind: 1, ch: ch as u32, modifiers: 0 }, &prefs).commit; }
        commit += &special.key(ShanjieKey { kind: 2, ch: 0, modifiers: 0 }, &prefs).commit;
        assert!(!commit.contains('一'));
    }
    #[test]
    fn shifted_backquote_symbols_and_unicode_codes_remain_distinct() {
        let prefs = Document::default();
        for (ch, modifiers, expected) in [('2', 1, "＠"), ('3', 1, "＃"), ('4', 1, "＄"), ('5', 1, "％"), ('6', 1, "＾"), ('7', 1, "＆"), ('8', 1, "＊"), ('-', 0, "－"), ('-', 1, "＿"), ('`', 1, "～"), ('\\', 0, "、"), ('\\', 1, "｜")] {
            let mut special = Special::default();
            special.key(ShanjieKey { kind: 1, ch: 96, modifiers: 0 }, &prefs);
            let out = special.key(ShanjieKey { kind: 1, ch: ch as u32, modifiers }, &prefs);
            assert_eq!(out.preedit, expected);
            assert!(out.commit.is_empty());
            assert_eq!(special.mode, 0);
        }
        let ctrl_shift_bar = ShanjieKey { kind: 1, ch: '\\' as u32, modifiers: 3 };
        assert!(is_punctuation(ctrl_shift_bar));
        assert_eq!(punctuation(ctrl_shift_bar), "｜");
        let mut special = Special::default();
        for ch in "`uFF0C".chars() { special.key(ShanjieKey { kind: 1, ch: ch as u32, modifiers: 0 }, &prefs); }
        assert_eq!(special.key(ShanjieKey { kind: 2, ch: 0, modifiers: 0 }, &prefs).commit, "，");
        assert_eq!(special.mode, 0);
    }
}
