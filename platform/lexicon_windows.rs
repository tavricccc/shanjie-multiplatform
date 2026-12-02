// Windows lexicon extensions appended to lib.rs so they share Core/Layer visibility.
pub(crate) struct WeakCore(std::sync::Weak<Core>);

impl WeakCore {
    pub(crate) fn upgrade(&self) -> Option<Lexicon> {
        self.0.upgrade().map(Lexicon::over)
    }

    pub(crate) fn matches(&self, lex: &Lexicon) -> bool {
        self.0.upgrade().is_some_and(|core| Arc::ptr_eq(&core, &lex.core))
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl Builder {
    pub(crate) fn windows_push_personal(&mut self, reading: &str, word: &str, score: f64, src: u8) {
        self.push(reading, word, score, src);
    }

    /// Marks the end of base/personal rows for duplicate checks without moving `base_pool`,
    /// so non-base personal words are not treated as shipped `mcbpmf-data.txt` base words.
    pub(crate) fn windows_mark_personal_base_end(&mut self) {
        self.base_n = self.raw.len();
    }

    pub(crate) fn windows_raw_len(&self) -> usize {
        self.raw.len()
    }

    pub(crate) fn windows_raw_word(&self, index: usize) -> &str {
        let ent = self.raw[index].ent;
        &self.words[ent.off as usize..(ent.off + ent.len) as usize]
    }

    pub(crate) fn windows_set_src(&mut self, index: usize, src: u8) {
        self.src[index] = src;
    }

    pub(crate) fn windows_push_manual(&mut self, word: &str, reading: &str) {
        self.manual.push(word, reading);
    }
}

impl Lexicon {
    pub(crate) fn windows_weak_core(&self) -> WeakCore {
        WeakCore(Arc::downgrade(&self.core))
    }

    pub(crate) fn windows_keep_shipped_core(&mut self, shipped: Lexicon) -> bool {
        // A freshly built personal core keeps its original text and scoring.
        // Its engines and background jobs also keep the validated image alive.
        let Some(core) = Arc::get_mut(&mut self.core) else { return false };
        core.windows_shipped_core = Some(shipped.core);
        true
    }

    pub(crate) fn windows_associated_words(&self, prefix: &str) -> Vec<String> {
        let core = &self.core;
        let first = partition(core.n_words(), |i| core.word_bytes(core.by_word_at(i) as usize) < prefix.as_bytes());
        let mut words = Vec::new();
        for index in first..core.n_words() {
            let pos = core.by_word_at(index) as usize;
            let word = core.word(pos);
            if !word.starts_with(prefix) {
                break;
            }
            if let Some(layer) = &self.layer {
                if bit(&layer.over_words, index)
                    && layer.by_word.binary_search_by(|&p| self.word(p as usize).cmp(word)).is_ok()
                {
                    continue;
                }
            }
            if word.len() > prefix.len() {
                words.push((word[prefix.len()..].to_owned(), core.ent(pos).score));
            }
        }
        if let Some(layer) = &self.layer {
            let first = layer.by_word.partition_point(|&pos| self.word(pos as usize) < prefix);
            for &pos in &layer.by_word[first..] {
                let word = self.word(pos as usize);
                if !word.starts_with(prefix) {
                    break;
                }
                if word.len() > prefix.len() {
                    words.push((word[prefix.len()..].to_owned(), self.ent(pos as usize).score));
                }
            }
        }
        words.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        words.truncate(81);
        words.into_iter().map(|(word, _)| word).collect()
    }

    /// Builds a pack layer over a personal-dictionary core: pack rows whose `(reading, word)`
    /// already came from the personal dictionary keep the personal score instead of failing with
    /// `OverlayDuplicate`, while still preserving `manual` and `ROW_*` capping/colloquial flags.
    pub(crate) fn windows_with_personal_layer_parts(
        &self,
        parts: &[(&str, OverlayLayer)],
        personal_keys: &HashMap<String, HashSet<String>>,
    ) -> Result<Lexicon, Error> {
        let input: Vec<(&str, OverlayLayer)> = parts.iter().flat_map(|&(t, k)| t.lines().map(move |l| (l, k))).collect();
        let core = &self.core;
        if input.is_empty() {
            return Ok(self.core_view());
        }
        let (n, cw) = (core.n_ents(), core.pool_len() as u32);
        let mut l = Layer {
            syl_ids: HashMap::new(),
            syl_names: Vec::new(),
            key_pool: Vec::new(),
            readings: Vec::new(),
            over: Vec::new(),
            over_bits: vec![0; core.n_readings().div_ceil(64)],
            ents: Vec::new(),
            src: Vec::new(),
            words: String::new(),
            by_word: Vec::new(),
            overlay_bits: Vec::new(),
            hit: HashMap::new(),
            flags: Vec::new(),
            single: false,
            over_words: vec![0; core.n_words().div_ceil(64)],
            filter: vec![0; FILTER_BITS / 64],
        };
        let (mut rows, mut keys): (Vec<(u32, u32, Ent)>, Vec<u32>) = (Vec::new(), Vec::new());
        let (mut bad_row, mut manual, mut new_names) = (None, core.manual.clone(), Vec::new());
        let mut row_flags: Vec<u8> = Vec::new();
        let mut replaced_words: HashMap<String, u8> = HashMap::new();
        for (at, &(line, kind)) in input.iter().enumerate() {
            let Some((r, w, score, tag)) = overlay_row(line) else {
                bad_row = Some(Error::BadOverlayRow { line_len: line.chars().count() });
                break;
            };
            if tag == tone3::COLLOQ_TAG {
                return Err(Error::LayerColloqRow { row: at + 1 });
            }
            let flag = match kind {
                OverlayLayer::PackOov => ROW_PACK | ROW_EXEMPT | if tag == lm::PACK_OOV_TAG { ROW_FORCED } else { 0 },
                OverlayLayer::PackOther => ROW_PACK,
                _ => 0,
            };
            if personal_keys.get(r).is_some_and(|words| words.contains(w)) {
                if tag == MANUAL_TAG {
                    manual.push(w, r);
                }
                l.single |= !r.contains('-');
                *replaced_words.entry(w.to_owned()).or_insert(0) |= flag;
                continue;
            }
            let key_off = keys.len() as u32;
            for syl in r.split('-') {
                let id = match core.syl_ids.get(syl).or_else(|| l.syl_ids.get(syl)) {
                    Some(&i) => i,
                    None => {
                        let i = (core.syl_names.len() + new_names.len()) as u32;
                        l.syl_ids.insert(syl.to_string(), i);
                        new_names.push(syl.to_string());
                        i
                    }
                };
                keys.push(id);
            }
            rows.push((key_off, keys.len() as u32 - key_off, Ent { off: cw + l.words.len() as u32, len: w.len() as u32, score }));
            row_flags.push(flag);
            l.single |= keys.len() as u32 - key_off == 1;
            l.words.push_str(w);
            if tag == MANUAL_TAG {
                manual.push(w, r);
            }
        }
        if rows.is_empty() && replaced_words.is_empty() {
            if let Some(e) = bad_row {
                return Err(e);
            }
            return Ok(self.core_view());
        }
        let key = |i: u32| {
            let r = &rows[i as usize];
            &keys[r.0 as usize..(r.0 + r.1) as usize]
        };
        let lwords = std::mem::take(&mut l.words);
        let str_at = |e: &Ent| -> &str {
            if e.off < cw || e.len == 0 {
                core.pool_str(e.off, e.len)
            } else {
                &lwords[(e.off - cw) as usize..(e.off - cw + e.len) as usize]
            }
        };
        let mut order: Vec<u32> = (0..rows.len() as u32).collect();
        order.sort_by(|&a, &b| key(a).cmp(key(b)));
        let mut over: std::collections::BTreeMap<usize, Vec<u32>> = std::collections::BTreeMap::new();
        let mut fresh: Vec<&[u32]> = Vec::new();
        let (mut s, mut rp) = (0, 0);
        while s < order.len() {
            let mut e = s + 1;
            while e < order.len() && key(order[e]) == key(order[s]) {
                e += 1;
            }
            let k = key(order[s]);
            rp = gallop(rp, core.n_readings(), |i| core.key_of(&core.reading(i)) < k);
            if rp < core.n_readings() && core.key_of(&core.reading(rp)) == k {
                over.insert(rp, order[s..e].to_vec());
            } else {
                fresh.push(&order[s..e]);
            }
            s = e;
        }
        let word = |i: u32| str_at(&rows[i as usize].2);
        let mut by_w: Vec<u32> = (0..rows.len() as u32).collect();
        by_w.sort_by(|&a, &b| word(a).cmp(word(b)));
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut s = 0;
        while s < by_w.len() {
            let mut e = s + 1;
            while e < by_w.len() && word(by_w[e]) == word(by_w[s]) {
                e += 1;
            }
            runs.push((s, e));
            s = e;
        }
        let mut hit: HashSet<&str> = HashSet::new();
        let mut wp = 0;
        for &(s, _) in &runs {
            let w = word(by_w[s]);
            wp = gallop(wp, core.n_words(), |i| core.word_bytes(core.by_word_at(i) as usize) < w.as_bytes());
            if wp < core.n_words() && core.word_bytes(core.by_word_at(wp) as usize) == w.as_bytes() {
                hit.insert(w);
            }
        }
        for w in replaced_words.keys() {
            if core.word_index(w).is_ok() {
                hit.insert(w.as_str());
            }
        }
        if !hit.is_empty() {
            for r in 0..core.n_readings() {
                if core.range(r).any(|p| hit.contains(core.word(p))) {
                    over.entry(r).or_default();
                }
            }
        }
        let mut dup: Option<u32> = None;
        let mut row_pos = vec![0u32; rows.len()];
        let by_score = |a: &(Ent, u32, u32), b: &(Ent, u32, u32)| b.0.score.partial_cmp(&a.0.score).unwrap_or(std::cmp::Ordering::Equal);
        let mut put = |l: &mut Layer, mut list: Vec<(Ent, u32, u32)>, dup: &mut Option<u32>| {
            for q in 0..list.len() {
                let f = list[q].2;
                if f != u32::MAX && list[..q].iter().any(|x| str_at(&x.0) == str_at(&list[q].0)) {
                    *dup = Some(dup.map_or(f, |d| d.min(f)));
                    break;
                }
            }
            list.sort_by(by_score);
            for (e, src, row) in list {
                if row != u32::MAX {
                    row_pos[row as usize] = (n + l.ents.len()) as u32;
                }
                l.ents.push(e);
                l.src.push(src);
            }
        };
        for (&r, packed) in &over {
            let mut list: Vec<(Ent, u32, u32)> = core.range(r).map(|p| (core.ent(p), p as u32, u32::MAX)).collect();
            list.sort_by_key(|x| x.0.off);
            list.extend(packed.iter().map(|&i| (rows[i as usize].2, u32::MAX, i)));
            let start = l.ents.len() as u32;
            put(&mut l, list, &mut dup);
            l.over.push((r as u32, start, l.ents.len() as u32 - start));
            l.over_bits[r / 64] |= 1 << (r % 64);
        }
        let mut max_len = core.max_len;
        for g in fresh {
            let k = key(g[0]);
            l.readings.push(Reading { key_off: l.key_pool.len() as u32, key_len: k.len() as u32, start: l.ents.len() as u32 });
            l.key_pool.extend_from_slice(k);
            let h = key_hash(k);
            l.filter[h / 64] |= 1 << (h % 64);
            max_len = max_len.max(k.len());
            put(&mut l, g.iter().map(|&i| (rows[i as usize].2, u32::MAX, i)).collect(), &mut dup);
        }
        drop(put);
        if let Some(f) = dup {
            return Err(Error::OverlayDuplicate { word_len: str_at(&rows[f as usize].2).chars().count() });
        }
        if let Some(e) = bad_row {
            return Err(e);
        }
        l.flags = vec![0; l.ents.len()];
        let score_of = |i: u32| l.ents[row_pos[i as usize] as usize - n].score;
        let mut pack_winners: Vec<u32> = Vec::new();
        for &(s, e) in &runs {
            let w = word(by_w[s]);
            let base_f = replaced_words.get(w).copied().unwrap_or(0);
            let f = by_w[s..e].iter().fold(base_f, |f, &i| f | row_flags[i as usize]);
            by_w[s..e].iter().for_each(|&i| l.flags[row_pos[i as usize] as usize - n] = f);
            if hit.contains(w) {
                l.hit.insert(w.to_string(), f);
            } else {
                let best = by_w[s + 1..e].iter().fold(by_w[s], |b, &i| if score_of(i) > score_of(b) { i } else { b });
                pack_winners.push(row_pos[best as usize]);
            }
        }
        for (w, &f) in &replaced_words {
            if hit.contains(w.as_str()) {
                l.hit.entry(w.clone()).and_modify(|v| *v |= f).or_insert(f);
            }
        }
        let redo = hit;
        let mut others: Vec<u32> = Vec::new();
        let mut over_words = std::mem::take(&mut l.over_words);
        for (i, &src) in l.src.iter().enumerate().filter(|(_, &s)| s != u32::MAX) {
            let w = core.word(src as usize);
            let at = core.word_index(w).expect("a core entry's word");
            over_words[at / 64] |= 1 << (at % 64);
            if core.by_word_at(at) == src && !redo.contains(w) {
                others.push((n + i) as u32);
            }
        }
        for w in &redo {
            let at = core.word_index(w).expect("a word of both parts");
            over_words[at / 64] |= 1 << (at % 64);
        }
        l.over_words = over_words;
        if !redo.is_empty() {
            let mut all: HashMap<&str, Vec<(u32, f64, u32)>> = HashMap::new();
            for r in (0..core.n_readings()).filter(|&r| !bit(&l.over_bits, r)) {
                for p in core.range(r) {
                    if let Some(&w) = redo.get(core.word(p)) {
                        let ent = core.ent(p);
                        all.entry(w).or_default().push((ent.off, ent.score, p as u32));
                    }
                }
            }
            for (i, e) in l.ents.iter().enumerate() {
                if let Some(&w) = redo.get(str_at(e)) {
                    all.entry(w).or_default().push((e.off, e.score, (n + i) as u32));
                }
            }
            for v in all.values_mut() {
                v.sort_by_key(|x| x.0);
                let mut cur = v[0];
                for x in &v[1..] {
                    if x.1 > cur.1 {
                        cur = *x;
                    }
                }
                others.push(cur.2);
            }
        }
        let at = |p: u32| if (p as usize) < n { core.word(p as usize) } else { str_at(&l.ents[p as usize - n]) };
        others.sort_by(|&a, &b| at(a).cmp(at(b)));
        let mut winners: Vec<u32> = Vec::with_capacity(pack_winners.len() + others.len());
        let (mut a, mut b) = (pack_winners.iter().copied().peekable(), others.iter().copied().peekable());
        while let (Some(&x), Some(&y)) = (a.peek(), b.peek()) {
            winners.push(if at(x) < at(y) { a.next() } else { b.next() }.unwrap());
        }
        winners.extend(a);
        winners.extend(b);
        let mut obits = vec![0u64; winners.len() / 64 + 1];
        for (j, &p) in winners.iter().enumerate() {
            let w = at(p);
            let f = if p as usize >= n && l.src[p as usize - n] == u32::MAX {
                l.flags[p as usize - n]
            } else {
                l.hit.get(w).copied().unwrap_or(0)
            };
            if if f & ROW_PACK != 0 { !core.in_base(w) } else { core.is_overlay_only(w) } {
                obits[j / 64] |= 1 << (j % 64);
            }
        }
        l.overlay_bits = obits;
        l.by_word = winners;
        l.words = lwords;
        l.words.shrink_to_fit();
        if !new_names.is_empty() {
            l.syl_names = core.syl_names.iter().cloned().chain(new_names).collect();
        }
        Ok(Lexicon { max_len, core: self.core.clone(), layer: Some(l), manual: Arc::new(manual), tol: OnceLock::new() })
    }
}
