// Appended to the pinned engine.rs in the Windows build; no changes to its scorer.
impl Engine {
    pub fn windows_pause_learning(&mut self) {
        self.set_learning(false);
        self.clear_left();
        self.left_fresh = false;
        self.clear_pred();
        self.cands = None;
        self.invalidate();
    }
    pub fn associated_words(&self, prefix: &str) -> Output {
        let candidates = self.lex.windows_associated_words(prefix);
        Output { handled: true, commit: String::new(), preedit: String::new(), cursor_utf16: 0,
            selected: (!candidates.is_empty()).then_some(0), columns: 0, first: 0, total: candidates.len() as u32, vertical: 0, candidates, english_run_utf16_start: 0, english_run_utf16_len: 0 }
    }
    pub fn new_with_personal(data: &Path, layout: Layout, personal: Option<&Path>, packs: u32) -> Result<Engine,EngineError> {
        Engine::new_with_personal_over(data, layout, personal, packs, None, None)
    }
    fn new_with_personal_over(
        data: &Path,
        layout: Layout,
        personal: Option<&Path>,
        packs: u32,
        shared_core: Option<&Lexicon>,
        shared_tables: Option<(Option<Arc<DigitTable>>, Option<Option<Arc<MixedTable>>>, Option<Arc<EnglishTable>>, Option<Arc<AutoTable>>, Option<Arc<WordBoost>>)>,
    ) -> Result<Engine, EngineError> {
        if packs & !PACK_ALL != 0 { return Err(EngineError::LoadFailed); }
        let pack_dir = data.join("packs");
        let lex = if let Some(personal) = personal {
            let (personal_rows, personal_keys) = windows_parse_personal(personal)?;
            let mut owned_core;
            let core = match shared_core {
                Some(core) => core,
                None => {
                    let shipped = load_lexicon_core_mapped(data, true).map_err(|_| EngineError::LoadFailed)?;
                    owned_core = windows_load_personal_core(data, &personal_rows, &personal_keys)?;
                    if let Some(shipped) = shipped {
                        if !owned_core.windows_keep_shipped_core(shipped) {
                            return Err(EngineError::LoadFailed);
                        }
                    }
                    &owned_core
                }
            };
            let lex = if packs != 0 {
                let (pack_text, oov_len) = read_packs_split(&pack_dir, packs).map_err(|_| EngineError::LoadFailed)?;
                let (oov, rest) = pack_text.split_at(oov_len);
                let rest = rest.strip_prefix('\n').filter(|_| !oov.is_empty() && !oov.ends_with('\n')).unwrap_or(rest);
                core.windows_with_personal_layer_parts(
                    &[(oov, crate::OverlayLayer::PackOov), (rest, crate::OverlayLayer::PackOther)],
                    &personal_keys,
                ).map_err(|_| EngineError::LoadFailed)?
            } else {
                core.core_view()
            };
            let protect = std::fs::read_to_string(data.join(RERANK_PROTECT_FILE)).map_err(|_| EngineError::LoadFailed)?;
            Arc::new(lex.with_protected(&protect).map_err(|_| EngineError::LoadFailed)?)
        } else {
            load_lexicon_over(shared_core, data, (packs != 0).then_some((pack_dir.as_path(), packs)), None, true)
                .map_err(|_| EngineError::LoadFailed)?.0
        };
        let demote = std::fs::read_to_string(data.join("demote.tsv")).map_err(|_| EngineError::LoadFailed)?;
        if !Demote::parse(&demote).is_some_and(|d| d.check(&lex)) { return Err(EngineError::LoadFailed); }
        let mut engine = Engine::with_lexicon(lex, layout);
        engine.data_dir = Some(data.to_path_buf());
        engine.word_boost = load_word_boost(data, true, shared_tables.as_ref().and_then(|tables| tables.4.as_ref()))
            .map_err(|_| EngineError::LoadFailed)?;
        if let Some((digit_table, mixed, en_table, auto_table, _)) = shared_tables {
            engine.digit_table = digit_table;
            match mixed {
                Some(table) => engine.mixed = table,
                None => if let Ok(text) = std::fs::read_to_string(data.join("mixed-words.tsv")) { engine.set_mixed_words(&text); }
            }
            engine.en_table = en_table;
            engine.auto_table = auto_table;
        } else {
            engine.digit_table = windows_digit_table(data);
            engine.auto_table = std::fs::read_to_string(data.join("english.tsv")).ok().and_then(|t| AutoTable::parse(&t)).map(Arc::new);
            if let Ok(text) = std::fs::read_to_string(data.join("mixed-words.tsv")) { engine.set_mixed_words(&text); }
            match std::fs::read_to_string(data.join("english-next.tsv")) {
                Ok(text) => engine.en_table = Some(Arc::new(EnglishTable::parse(&text).map_err(|_| EngineError::LoadFailed)?)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(EngineError::LoadFailed),
            }
        }
        Ok(engine)
    }
    pub fn is_prediction_row(&self) -> bool { self.cands.is_none() && !self.pred.is_empty() }
    pub fn candidate_reading(&self) -> String {
        let Some(cands) = &self.cands else { return String::new() };
        let Some((_,length)) = cands.list.get(cands.sel) else { return String::new() };
        let (start,end) = self.candidate_span(*length, cands.mixed.is_some());
        if (start..end).any(|index| self.is_punct(index)) { return String::new(); }
        self.syls[start..end].concat()
    }
    pub fn commit_candidate_reading(&mut self) -> Output {
        let reading = self.candidate_reading();
        if reading.is_empty() { return self.view(false,String::new()); }
        let cands = self.cands.as_ref().unwrap();
        let (start,end) = self.candidate_span(cands.list[cands.sel].1, cands.mixed.is_some());
        let before = (0..start).map(|i| self.token_width(i)).sum::<usize>();
        let after = (0..end).map(|i| self.token_width(i)).sum::<usize>();
        let commit = self.display.chars().take(before).collect::<String>() + &reading + &self.display.chars().skip(after).collect::<String>();
        self.clear_all(); self.view(true,commit)
    }
    /// Windows policy on a window upstream just opened: the reading-text filter, the typed-zhuyin and
    /// original-letters items. Windows built from a prediction row, English or digit windows keep upstream's list
    /// (their indexes carry meaning).
    fn decorate_windows_candidates(&mut self) {
        let Some(mut cands) = self.cands.take() else { return };
        let plain = cands.short.is_none() && cands.zh.is_none() && cands.dalt.is_none() && cands.mixed.is_none()
            && cands.digit_zhuyin.is_none() && cands.rows.is_empty() && !cands.list.is_empty();
        let touching = self.cursor.saturating_sub(1);
        let digits = self.syls.get(touching).is_some_and(|reading| crate::learn::digit_of(reading).is_some());
        if !plain || digits {
            self.cands = (!cands.list.is_empty()).then_some(cands);
            return;
        }
        let list = std::mem::take(&mut cands.list);
        self.cands = self.make_candidates_with(list, std::mem::take(&mut cands.alt));
    }
    fn make_candidates(&self, list: Vec<(String,usize)>) -> Option<Cands> {
        self.make_candidates_with(list, HashMap::new())
    }
    /// `alt` is upstream's map from a list position to a tolerant item's lexicon reading; it follows its items.
    fn make_candidates_with(&self, list: Vec<(String,usize)>, alt: HashMap<usize,Vec<String>>) -> Option<Cands> {
        let (_,length) = list.first()?.clone();
        let keep: Vec<bool> = list.iter().map(|(word,_)| self.space_inputs_zhuyin || !windows_reading_text(word)).collect();
        let (start,end) = self.candidate_span(length, false);
        let mut cands = self.windows_candidates(list, self.cand_vertical, self.key_scheme == 1);
        cands.alt = alt;
        retain_with_alt(&mut cands, &keep);
        if end <= self.syls.len() && !(start..end).any(|index| self.is_punct(index)) {
            if !self.space_inputs_zhuyin {
                let text = self.syls[start..end].concat();
                let has_word = !cands.list.is_empty();
                insert_with_alt(&mut cands, 0, (text.clone(),length));
                cands.literals.insert(0,WindowsLiteralCandidate { text,start,end });
                cands.sel = usize::from(has_word);
            }
            if self.mixed_input {
                let original: Option<Vec<_>> = (start..end).map(|i| self.typed_literals.get(&i).cloned()).collect();
                if let Some(original) = original {
                    let text = original.concat();
                    let index = (cands.sel + 1).min(cands.list.len());
                    insert_with_alt(&mut cands, index, (text.clone(),length));
                    cands.literals.insert(index,WindowsLiteralCandidate { text,start,end });
                }
            }
        }
        (!cands.list.is_empty()).then_some(cands)
    }
}
fn retain_with_alt(cands: &mut Cands, keep: &[bool]) {
    let mut alt = HashMap::new();
    let mut next = 0;
    let list = std::mem::take(&mut cands.list);
    for (i, item) in list.into_iter().enumerate() {
        if !keep[i] { continue; }
        if let Some(reading) = cands.alt.remove(&i) { alt.insert(next, reading); }
        cands.list.push(item);
        next += 1;
    }
    cands.alt = alt;
}
fn insert_with_alt(cands: &mut Cands, index: usize, item: (String,usize)) {
    cands.list.insert(index, item);
    cands.alt = std::mem::take(&mut cands.alt).into_iter().map(|(i, reading)| (if i >= index { i + 1 } else { i }, reading)).collect();
}
/// The optional digit count table, read as upstream `new_with_packs` reads it (digits.md A.3.2):
/// missing or malformed leaves the digit layer off.
fn windows_digit_table(data: &Path) -> Option<Arc<DigitTable>> {
    std::fs::read_to_string(data.join("digits.tsv")).ok().and_then(|t| DigitTable::parse(&t)).map(Arc::new)
}
fn windows_parse_personal(
    personal: &Path,
) -> Result<(Vec<(String, String, f64)>, HashMap<String, std::collections::HashSet<String>>), EngineError> {
    let personal_text = std::fs::read_to_string(personal).map_err(|_| EngineError::LoadFailed)?;
    let mut rows = Vec::new();
    let mut keys: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
    for line in personal_text.lines() {
        if matches!(line.chars().next(), Some('#') | Some('_')) {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(reading), Some(word), Some(score), None) = (fields.next(), fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        if word.chars().count() != reading.split('-').count() {
            continue;
        }
        let score = score.parse::<f64>().map_err(|_| EngineError::LoadFailed)?;
        keys.entry(reading.to_owned()).or_default().insert(word.to_owned());
        rows.push((reading.to_owned(), word.to_owned(), score));
    }
    Ok((rows, keys))
}
fn windows_load_personal_core(
    data: &Path,
    personal_rows: &[(String, String, f64)],
    personal_keys: &HashMap<String, std::collections::HashSet<String>>,
) -> Result<Lexicon, EngineError> {
    let mut personal_sources: HashMap<String, u8> = personal_rows.iter().map(|(_, word, _)| (word.clone(), 0u8)).collect();
    let replaced = |r: &str, w: &str| personal_keys.get(r).is_some_and(|words| words.contains(w));
    let mut builder = crate::Builder::default();
    stream_lines(data.join("mcbpmf-data.txt"), |line| {
        if !matches!(line.chars().next(), Some('#') | Some('_')) {
            let mut fields = line.split_whitespace();
            if let (Some(reading), Some(word), Some(_), None) = (fields.next(), fields.next(), fields.next(), fields.next()) {
                if word.chars().count() == reading.split('-').count() {
                    if let Some(source) = personal_sources.get_mut(word) { *source |= crate::SRC_BASE; }
                    if replaced(reading, word) { return; }
                }
            }
        }
        builder.feed_base_line(line);
    }).map_err(|_| EngineError::LoadFailed)?;
    for (reading, word, score) in personal_rows {
        if personal_sources.get(word).copied().unwrap_or(0) & crate::SRC_BASE != 0 {
            builder.windows_push_personal(reading, word, *score, crate::SRC_BASE);
        }
    }
    builder.finish_base();
    let non_base_start = builder.windows_raw_len();
    for (reading, word, score) in personal_rows {
        if personal_sources.get(word).copied().unwrap_or(0) & crate::SRC_BASE == 0 {
            builder.windows_push_personal(reading, word, *score, 0);
        }
    }
    let non_base_end = builder.windows_raw_len();
    builder.windows_mark_personal_base_end();
    // Keep upstream layer flags even when a personal score replaces a row.
    // The colloquial k term still uses membership of the shipped base/overlay.
    for (file, layer) in [
        ("overlay-add.tsv", crate::OverlayLayer::Overlay),
        ("sandhi-add.tsv", crate::OverlayLayer::Sandhi),
        (NAMES_FILE, crate::OverlayLayer::Names),
    ] {
        stream_lines(data.join(file), |line| {
            if let Some((reading, word, _, tag)) = crate::overlay_row(line) {
                if layer == crate::OverlayLayer::Overlay {
                    if let Some(source) = personal_sources.get_mut(word) { *source |= crate::SRC_OVL_PACK; }
                }
                if replaced(reading, word) {
                    if tag == "manual" { builder.windows_push_manual(word, reading); }
                    return;
                }
            }
            builder.feed_overlay_line(line, layer);
        }).map_err(|_| EngineError::LoadFailed)?;
    }
    for index in non_base_start..non_base_end {
        let src = personal_sources.get(builder.windows_raw_word(index)).copied().unwrap_or(0);
        builder.windows_set_src(index, src);
    }
    let variants = VariantOrder::parse(&std::fs::read_to_string(data.join(VARIANT_ORDER_FILE)).map_err(|_| EngineError::LoadFailed)?).map_err(|_| EngineError::LoadFailed)?;
    builder.finish(Some(&variants), crate::apply_variant_order).map_err(|_| EngineError::LoadFailed)
}
#[cfg(test)]
mod windows_privacy_tests {
    use super::*;
    #[test]
    fn pause_drops_context_pending_learning_and_row_metadata_without_losing_text() {
        let lex = Arc::new(Lexicon::parse("ㄋㄧˇ 你 -1\nㄋㄧˇ 妳 -2\n").unwrap());
        let mut e = Engine::with_lexicon(lex, Layout::Standard);
        e.set_windows_input_options(0);e.set_learning(true);
        e.set_left_context("隔離前文隔離前文");
        for ch in "su3".chars() { e.key(Key::ch(ch,0)).unwrap(); }
        assert!(!e.left.is_empty() && e.recur.len()>0);
        e.open_candidates(vec![Pred{word:"妳".into(),reading:vec!["ㄋㄧˇ".into()],start:0,key:"前文".into(),weight:1.0}]);
        assert!(!e.cands.as_ref().unwrap().rows.is_empty());
        let shown=e.display.clone();
        e.windows_pause_learning();
        assert_eq!(e.display,shown);
        assert!(e.cands.is_none()&&e.pred.is_empty());
        assert!(e.left.is_empty()&&e.left_full.is_empty()&&!e.left_cut&&!e.left_fresh&&e.recur.len()==0);
        assert!(!e.learning && e.fixed.iter().all(|f|f.pre.is_none()&&f.displaced_new.is_empty()));
        assert!(e.rerank_job.is_none()&&e.windows_learning_prefix.is_none());
        e.key(Key::new(KeyKind::Enter)).unwrap();
        assert!(e.learner.records().is_empty());
    }
}

#[cfg(test)]
mod personal_lexicon_tests {
    use super::*;
    #[test]
    fn personal_duplicates_replace_only_the_same_pair_and_keep_layer_metadata() {
        let dir = std::env::temp_dir().join(format!("shanjie-personal-overlap-{}",std::process::id()));
        std::fs::create_dir_all(dir.join("packs")).unwrap();
        std::fs::write(dir.join("mcbpmf-data.txt"), "ㄨㄛˇ 我 -8\nㄋㄧˇ 你 -8\n").unwrap();
        std::fs::write(dir.join("overlay-add.tsv"), "ㄏㄠˇ\t好\t-8\tmanual\nㄓㄨˋ\t著\t-8\tmanual\nㄓㄜ˙\t著\t-9\tmanual\n").unwrap();
        std::fs::write(dir.join("sandhi-add.tsv"), "ㄧ\t一\t-8\tsandhi\n").unwrap();
        std::fs::write(dir.join("names-add.tsv"), "ㄌㄧˇ\t李\t-8\tnames\n").unwrap();
        std::fs::write(dir.join("packs/acg-add.tsv"), "ㄇㄧˇ-ㄎㄚ\t米卡\t-8\tacg\n").unwrap();
        std::fs::write(dir.join("packs/it-add.tsv"), "ㄉㄧㄢˋ-ㄋㄠˇ\t電腦\t-8\tit\n").unwrap();
        std::fs::write(dir.join("packs/quotes-add.tsv"), "ㄋㄧˇ-ㄏㄠˇ\t你好\t-8\tquotes\n").unwrap();
        std::fs::write(dir.join("demote.tsv"), "").unwrap();
        for name in ["variant-order.tsv", "rerank-protect.tsv", "std-exempt.tsv"] { std::fs::write(dir.join(name), "").unwrap(); }
        let personal = dir.join("dictionary.tsv");
        let rows = "ㄨㄛˇ 我 -1\nㄏㄠˇ 好 -1\nㄧ 一 -1\nㄌㄧˇ 李 -1\nㄇㄧˇ-ㄎㄚ 米卡 -1\nㄉㄧㄢˋ-ㄋㄠˇ 電腦 -1\nㄋㄧˇ-ㄏㄠˇ 你好 -1\nㄓㄨˋ 著 -1\n";
        std::fs::write(&personal, rows).unwrap();
        let base_engine = Engine::new_with_personal(&dir,Layout::Standard,Some(&personal),0).unwrap();
        for packs in (0..=PACK_ALL).filter(|mask| mask & !PACK_ALL == 0) {
            for _ in 0..2 {
                let e = Engine::new_with_personal(&dir,Layout::Standard,Some(&personal),packs).unwrap();
                assert!(e.lex.same_core(&base_engine.lex), "packs={packs} should share personal core");
                for (r,w) in [("ㄨㄛˇ","我"),("ㄏㄠˇ","好"),("ㄧ","一"),("ㄌㄧˇ","李"),("ㄇㄧˇ-ㄎㄚ","米卡"),("ㄉㄧㄢˋ-ㄋㄠˇ","電腦"),("ㄋㄧˇ-ㄏㄠˇ","你好"),("ㄓㄨˋ","著")] {
                    let key: Vec<_> = r.split('-').map(str::to_owned).collect();
                    let entries: Vec<_> = e.lex.entries(&key).into_iter().filter(|item| item.0==w).collect();
                    assert_eq!(entries,[(w,-1.0)],"packs={packs} reading={r}");
                }
                assert!(e.lex.manual().iter().any(|(w,r)| w==['好'] && r==["ㄏㄠˇ"]));
                assert!(e.lex.manual().iter().any(|(w,r)| w==['著'] && r==["ㄓㄜ˙"]));
                assert!(!e.lex.is_overlay_only("我"));
                assert!(!e.lex.is_overlay_only("一"));
                assert!(!e.lex.is_overlay_only("李"));
                assert!(e.lex.is_overlay_only("好") && e.lex.is_overlay_only("著"));
                assert_eq!(e.lex.is_overlay_only("米卡"), packs & PACK_ACG != 0);
                assert_eq!(e.lex.is_overlay_only("電腦"), packs & PACK_IT != 0);
                if packs & PACK_ACG != 0 { assert!(e.lex.layer_stats().0 > 0); }
            }
        }
        assert_eq!(std::fs::read_to_string(personal).unwrap(),rows);
    }
    #[test]
    fn personal_lexicon_keeps_the_names_layer() {
        let dir = std::env::temp_dir().join(format!("shanjie-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mcbpmf-data.txt"), "ㄨㄛˇ 我 -1.0\n").unwrap();
        std::fs::write(dir.join("overlay-add.tsv"), "").unwrap();
        std::fs::write(dir.join("sandhi-add.tsv"), "").unwrap();
        std::fs::write(dir.join("names-add.tsv"), "ㄊㄞˊ-ㄨㄢ-ㄧˋ-ㄉㄚˋ\t臺灣藝大\t-4.6\tnames\n").unwrap();
        std::fs::write(dir.join("demote.tsv"), "").unwrap();
        for name in ["variant-order.tsv", "rerank-protect.tsv", "std-exempt.tsv"] { std::fs::write(dir.join(name), "").unwrap(); }
        let personal = dir.join("dictionary.tsv");
        std::fs::write(&personal, "ㄋㄧˇ 你 -1.0\n").unwrap();
        let plain = Engine::new(&dir, Layout::Standard).unwrap();
        let with_personal = Engine::new_with_personal(&dir, Layout::Standard, Some(&personal), 0).unwrap();
        assert_eq!(plain.associated_words("臺灣藝").candidates, ["大"]);
        assert_eq!(with_personal.associated_words("臺灣藝").candidates, ["大"]);
        std::fs::remove_dir_all(&dir).ok();
    }
    #[test]
    fn acg_pack_loads_with_and_without_a_personal_dictionary() {
        let dir = std::env::temp_dir().join(format!("shanjie-pack-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("packs")).unwrap();
        std::fs::write(dir.join("mcbpmf-data.txt"), "ㄨㄛˇ 我 -1.0\n").unwrap();
        for name in ["overlay-add.tsv", "sandhi-add.tsv", "names-add.tsv", "demote.tsv"] { std::fs::write(dir.join(name), "").unwrap(); }
        std::fs::write(dir.join("packs/acg-add.tsv"), "ㄇㄧˇ-ㄎㄚ-ㄕㄚ\t米卡莎\t-4.6\tacg\n").unwrap();
        for name in ["variant-order.tsv", "rerank-protect.tsv", "std-exempt.tsv"] { std::fs::write(dir.join(name), "").unwrap(); }
        let personal = dir.join("dictionary.tsv");
        std::fs::write(&personal, "ㄋㄧˇ 你 -1.0\n").unwrap();
        for source in [None, Some(personal.as_path())] {
            // The second iteration of each pair is served from the resident cache.
            let off = Engine::new_with_personal(&dir, Layout::Standard, source, 0).unwrap();
            assert!(off.associated_words("米卡").candidates.is_empty());
            assert_eq!(off.lex.layer_stats().0, 0);
            let first_on = Engine::new_with_personal(&dir, Layout::Standard, source, PACK_ACG).unwrap();
            let second_on = Engine::new_with_personal(&dir, Layout::Standard, source, PACK_ACG).unwrap();
            assert!(first_on.lex.same_core(&off.lex));
            assert!(Arc::ptr_eq(&first_on.lex, &second_on.lex));
            assert_eq!(first_on.associated_words("米卡").candidates, ["莎"]);
            assert_eq!(second_on.associated_words("米卡").candidates, ["莎"]);
            assert!(first_on.lex.layer_stats().0 > 0);
        }
        assert!(Engine::new_with_personal(&dir, Layout::Standard, None, !PACK_ALL).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
    #[test]
    fn digit_table_loads_on_every_lexicon_path() {
        let dir = std::env::temp_dir().join(format!("shanjie-digits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mcbpmf-data.txt"), "ㄨㄛˇ 我 -1.0\n").unwrap();
        for name in ["overlay-add.tsv", "sandhi-add.tsv", "names-add.tsv", "demote.tsv"] { std::fs::write(dir.join(name), "").unwrap(); }
        for name in ["variant-order.tsv", "rerank-protect.tsv", "std-exempt.tsv"] { std::fs::write(dir.join(name), "").unwrap(); }
        let personal = dir.join("dictionary.tsv");
        std::fs::write(&personal, "ㄋㄧˇ 你 -1.0\n").unwrap();
        for source in [None, Some(personal.as_path())] {
            assert!(Engine::new_with_personal(&dir, Layout::Standard, source, 0).unwrap().digit_table.is_none(), "no table: digits stay off");
        }
        let mut table = String::from("T\t1000\nN\t100\nS\t10\nD\t<s>\t5\t100\n");
        for k in 1..=9 { table += &format!("L\t{k}\t10\n"); }
        table += "L\t10+\t10\n";
        for c in "0123456789./-".chars() { table += &format!("C\t{c}\t10\n"); }
        std::fs::write(dir.join("digits.tsv"), table).unwrap();
        for source in [None, Some(personal.as_path())] {
            // The second engine of each pair comes from the resident cache.
            for _ in 0..2 {
                assert!(Engine::new_with_personal(&dir, Layout::Standard, source, 0).unwrap().digit_table.is_some(), "personal={}", source.is_some());
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
