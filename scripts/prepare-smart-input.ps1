#Requires -Version 7
param([Parameter(Mandatory)][string]$CorePath)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$file = Join-Path $CorePath 'src/engine.rs'
$content = (Get-Content $file -Raw).Replace("`r`n","`n")
function Replace-SmartContract([string]$old,[string]$new) {
    if ([regex]::Matches($script:content,[regex]::Escape($old)).Count -ne 1) { throw "Upstream smart-input contract changed: $old" }
    $script:content = $script:content.Replace($old,$new)
}
Replace-SmartContract '    abbr: bool,' "    abbr: bool,`n    mixed_input: bool,`n    mixed_raw: String,`n    mixed_latin: bool,`n    mixed_explicit_english: bool,`n    mixed_shifted_end: usize,`n    run_shifted: Vec<bool>,`n    windows_shifted_boundaries: bool,`n    windows_shift_ascii: bool,`n    mixed_display_char: Option<char>,"
Replace-SmartContract '            abbr: false,' "            abbr: false,`n            mixed_input: false,`n            mixed_raw: String::new(),`n            mixed_latin: false,`n            mixed_explicit_english: false,`n            mixed_shifted_end: 0,`n            run_shifted: Vec::new(),`n            windows_shifted_boundaries: false,`n            windows_shift_ascii: false,`n            mixed_display_char: None,"
Replace-SmartContract '    pub fn key(&mut self, k: Key) -> Result<Output, EngineError> {' '    fn key_original(&mut self, k: Key) -> Result<Output, EngineError> {'
Replace-SmartContract "        if !std::mem::take(&mut self.left_fresh) && self.composition_empty() {`n            self.clear_left();`n        }" ''
Replace-SmartContract "            self.shadow_key[col] = Some(Self::shadow_entry(&self.shadow_key, ch));`n            if self.typed.len() < ENGLISH_RECORD_MAX {`n                self.typed.push(ch);`n            }" "            let display = self.mixed_display_char.filter(|display| display.eq_ignore_ascii_case(&ch)).unwrap_or(ch);`n            self.shadow_key[col] = Some(Self::shadow_entry(&self.shadow_key, display));`n            if self.typed.len() < ENGLISH_RECORD_MAX {`n                self.typed.push(display);`n            }"
Replace-SmartContract 'return self.revert_keys(Revert::Overwrite, k.ch);' 'return self.revert_keys(Revert::Overwrite, self.mixed_display_char.unwrap_or(k.ch));'
# An explicit uppercase sequence can still open an English run when ordinary
# lowercase column replacement is set to preserve Zhuyin.
Replace-SmartContract 'if occupied && self.english_overwrite {' 'if occupied && (self.english_overwrite || (self.windows_shifted_boundaries && self.mixed_display_char.is_some_and(|ch| ch.is_ascii_uppercase()) && self.shadow_key.iter().flatten().all(|(ch, _)| ch.is_ascii_uppercase()))) {'
Replace-SmartContract 'return self.revert_keys(Revert::Order, k.ch);' 'return self.revert_keys(Revert::Order, self.mixed_display_char.unwrap_or(k.ch));'
Replace-SmartContract 'return self.start_run(k.ch.to_ascii_uppercase());' 'return self.start_run(self.latin_character(k));'
# Upstream #122 separates explicit ASCII input from automatic English detection.
Replace-SmartContract 'Without a shadow (Eten, abbreviation composer, mixing off)' 'Without ASCII composition support (Eten, abbreviation composer)'
Replace-SmartContract "composition first, docs/spec/keys-and-composition.md §9.2).`n        if !self.shadow_on() {" "composition first, docs/spec/keys-and-composition.md §9.2).`n        if !self.ascii_on() {"
Replace-SmartContract "            let keep = std::mem::take(&mut self.typed);`n            self.clear_pend();`n            self.run = keep;`n            self.run_ascii = true;`n            if self.cursor < self.syls.len() {`n                self.refresh()?;`n            }" "            let mixing = self.shadow_on();`n            let keep = std::mem::take(&mut self.typed);`n            self.clear_pend();`n            if mixing {`n                self.run = keep;`n                self.run_ascii = true;`n                if self.cursor < self.syls.len() {`n                    self.refresh()?;`n                }`n            }"
Replace-SmartContract 'self.english && !self.abbr && self.layout == Layout::Standard' 'self.english && self.ascii_on()'
Replace-SmartContract 'if self.ascii && k.kind == KeyKind::Space && m == 0 && self.shadow_on()' 'if self.ascii && k.kind == KeyKind::Space && m == 0 && self.ascii_on()'
Replace-SmartContract "if self.ascii && is_char && m == 0 && ('!'..='~').contains(&k.ch) && self.shadow_on()" "if self.ascii && is_char && m == 0 && ('!'..='~').contains(&k.ch) && self.ascii_on()"
Replace-SmartContract '    pub fn reset(&mut self, mode: ResetMode) -> Output {' "    pub fn reset(&mut self, mode: ResetMode) -> Output {`n        if std::mem::take(&mut self.windows_shift_ascii) { self.ascii = false; }"
Replace-SmartContract '        let word = std::mem::take(&mut self.run);' "        let keep = std::mem::take(&mut self.run_ascii) || self.windows_keep_run_writing();`n        let word = std::mem::take(&mut self.run);"
Replace-SmartContract 'let writing = if std::mem::take(&mut self.run_ascii) { word.clone() } else { english_writing(&word) };' 'let writing = if keep { word.clone() } else { english_writing(&word) };'
Replace-SmartContract 'if mode == ResetMode::Commit && !self.run.is_empty() && !self.run_ascii {' 'if mode == ResetMode::Commit && !self.run.is_empty() && !self.run_ascii && !self.windows_keep_run_writing() {'
$splitCheck = '        if !(1..=16).contains(&n) || keys.is_empty() || !keys.chars().all(|c| Layout::Standard.symbol_of(c).is_some()) {'
Replace-SmartContract $splitCheck (@'
        // Preserve the physical Shift boundary when it is known. A run reopened
        // from a token has no Shift history and uses the upstream text rule.
        if self.windows_shifted_boundaries && self.run_shifted.contains(&true)
            && self.run_shifted.iter().enumerate().any(|(i, &shifted)| shifted != (i < n))
        {
            return None;
        }
'@.Replace("`r`n","`n").TrimEnd() + "`n" + $splitCheck)
$upstreamRunSplit = @'
        if let Some((t, (u, syl))) = closing.and_then(|t| Some((t, self.mixed_split(t)?))) {
            return self.run_split(u, syl, t);
        }
'@.Replace("`r`n","`n").TrimEnd()
Replace-SmartContract $upstreamRunSplit ($upstreamRunSplit + "`n" + @'
        if let Some(tone) = closing {
            if (tone != 0 && (self.mixed_input || self.windows_shifted_boundaries))
                || (tone == 0 && self.windows_shifted_boundaries && self.run_shifted.contains(&true))
            {
                return self.windows_run_tone(if tone == 0 { ' ' } else { k.ch }, tone);
            }
        }
'@.Replace("`r`n","`n").TrimEnd())
Replace-SmartContract "        self.invalidate();`n        self.clear_left();" "        self.invalidate();`n        self.mixed_raw.clear();`n        self.mixed_explicit_english = false;`n        self.mixed_shifted_end = 0;`n        self.run_shifted.clear();`n        self.mixed_latin = false;`n        self.clear_left();"
Replace-SmartContract "        } else {`n            self.pending()`n        };" "        } else if self.mixed_input && !self.mixed_raw.is_empty() {`n            self.mixed_raw.clone()`n        } else {`n            self.pending()`n        };"
Replace-SmartContract '        text.push_str(&unfinished);' '        text.push_str(&unfinished); text.push_str(&self.pending_literal);'
Replace-SmartContract '        Output { handled, commit, preedit, cursor_utf16, candidates, selected, columns, first, total, vertical, english_run_utf16_start, english_run_utf16_len }' '        self.mixed_view(Output { handled, commit, preedit, cursor_utf16, candidates, selected, columns, first, total, vertical, english_run_utf16_start, english_run_utf16_len })'
Replace-SmartContract '    pub fn pick(&mut self, index: usize) -> Result<Option<Output>, EngineError> {' "    pub fn pick(&mut self, index: usize) -> Result<Option<Output>, EngineError> {`n        if self.is_mixed_hint() { return Ok(None); }"
# A lone digit key shows as the digit; its keys stay buffered, so later keys can still form Zhuyin.
Replace-SmartContract '        text.push_str(&unfinished); text.push_str(&self.pending_literal);' '        match self.lone_digit() { Some(digit) => text.push(digit), None => text.push_str(&unfinished) } text.push_str(&self.pending_literal);'
$content += "`n" + (Get-Content "$root/platform/smart_input_windows.rs" -Raw)
$content += "`n" + (Get-Content "$root/platform/composition_windows.rs" -Raw)
Replace-SmartContract '    mixed_input: bool,' "    mixed_input: bool,`n    mixed_tolerance: bool,`n    mixed_english_writing: bool,`n    enter_to_cursor: bool,`n    punctuation_keeps_reading: bool,`n    lone_digit_literal: bool,`n    tones_over_digits: bool,`n    space_inputs_zhuyin: bool,`n    zhuyin_only: bool,`n    windows_raw: String,`n    pending_literal: String,`n    typed_literals: HashMap<usize,String>,"
Replace-SmartContract '            mixed_input: false,' "            mixed_input: false,`n            mixed_tolerance: false,`n            mixed_english_writing: false,`n            enter_to_cursor: false,`n            punctuation_keeps_reading: false,`n            lone_digit_literal: false,`n            tones_over_digits: false,`n            space_inputs_zhuyin: true,`n            zhuyin_only: false,`n            windows_raw: String::new(),`n            pending_literal: String::new(),`n            typed_literals: HashMap::new(),"
Replace-SmartContract "            self.run = english_writing(&self.run);`n        }" "            self.run = english_writing(&self.run);`n        }`n        if mode == ResetMode::Commit && self.mixed_input && !self.mixed_raw.is_empty() {`n            self.mixed_raw = self.mixed_english_writing(&self.mixed_raw);`n        }"
Replace-SmartContract 'self.predict_on && self.cursor == n && self.cands.is_none()' '!self.zhuyin_only && self.predict_on && self.cursor == n && self.cands.is_none()'
Replace-SmartContract "        self.mixed_latin = false;`n        self.clear_left();" "        self.mixed_latin = false;`n        self.windows_raw.clear();`n        self.pending_literal.clear();`n        self.typed_literals.clear();`n        self.clear_left();"
Replace-SmartContract '        self.syls.insert(c, reading);' "        self.typed_literals = std::mem::take(&mut self.typed_literals).into_iter().map(|(i,text)| (if i >= c { i+1 } else { i },text)).collect();`n        self.syls.insert(c, reading);"
Replace-SmartContract '        self.syls.remove(i);' "        self.typed_literals = std::mem::take(&mut self.typed_literals).into_iter().filter(|(index,_)| *index != i).map(|(index,text)| (if index > i { index-1 } else { index },text)).collect();`n        self.syls.remove(i);"
Replace-SmartContract '        self.syls.splice(start..end, reading);' "        self.typed_literals = std::mem::take(&mut self.typed_literals).into_iter().filter(|(i,_)| *i < start || *i >= end).map(|(i,text)| (if i >= end { i - (end-start) + m } else { i },text)).collect();`n        self.syls.splice(start..end, reading);"
Replace-SmartContract '    fn choose(&mut self, idx: usize) -> Result<(), EngineError> {' "    fn choose(&mut self, idx: usize) -> Result<(), EngineError> {`n        if self.choose_windows_literal(idx)? { return Ok(()); }"
Replace-SmartContract '    fn forget_highlighted(&mut self) -> Result<(), EngineError> {' "    fn forget_highlighted(&mut self) -> Result<(), EngineError> {`n        if self.cands.as_ref().is_some_and(|c| c.literals.contains_key(&c.sel)) { return Ok(()); }"
Replace-SmartContract '    list: Vec<(String, usize)>,' "    list: Vec<(String, usize)>,`n    literals: HashMap<usize,WindowsLiteralCandidate>,"
Replace-SmartContract 'Cands { list, sel: 0, expanded: false, top: 0, vertical, first: 0, ms, short: None, alt: HashMap::new(), zh: None, mixed: None, rows: Vec::new(), dalt: None, digit_zhuyin: None, page_size: PAGE_SIZE }' 'Cands { list, literals: HashMap::new(), sel: 0, expanded: false, top: 0, vertical, first: 0, ms, short: None, alt: HashMap::new(), zh: None, mixed: None, rows: Vec::new(), dalt: None, digit_zhuyin: None, page_size: PAGE_SIZE }'
Set-Content $file $content -Encoding utf8NoBOM
$digitsFile = Join-Path $CorePath 'src/digits.rs'
$digitsContent = (Get-Content $digitsFile -Raw).Replace("`r`n","`n")
function Replace-DigitsContract([string]$old,[string]$new) {
    if ([regex]::Matches($script:digitsContent,[regex]::Escape($old)).Count -ne 1) { throw "Upstream digits smart-input contract changed: $old" }
    $script:digitsContent = $script:digitsContent.Replace($old,$new)
}
$mixedLegal = @'
        let s: String = keys.iter().map(|&k| symbol_of_key(k)).collect::<Option<String>>()?;
        self.has_prefix(&s).then(|| units_of(&s))
    }

    pub fn tail_units_mixed(&self, keys: &[char]) -> Option<Vec<Unit>> {
        fn ordered_cols(keys: &[char]) -> Option<[Option<char>; 3]> {
            let mut cols = [None; 3];
            for &k in keys {
                let (col, sym) = Layout::Standard.symbol_of(k)?;
                if cols[col].is_some() {
                    return None;
                }
                cols[col] = Some(sym);
            }
            Some(cols)
        }
        let last = *keys.last()?;
        if last == ' ' || tone_mark_of_key(last).is_some() {
            let body = &keys[..keys.len() - 1];
            if body.is_empty() {
                return None;
            }
            let cols = ordered_cols(body)?;
            let mut s: String = cols.into_iter().flatten().collect();
            let mark = tone_mark_of_key(last);
            let mut full = s.clone();
            full.extend(mark);
            if !self.has_han_syllable(&full) {
                return None;
            }
            s.push(mark.unwrap_or(' '));
            return Some(units_of(&s));
        }
        let cols = ordered_cols(keys)?;
        let s: String = cols.into_iter().flatten().collect();
        if self.has_prefix(&s) {
            return Some(units_of(&s));
        }
        if let [Some(c0), None, Some(c2)] = cols {
            for m in ['ㄧ', 'ㄨ', 'ㄩ'] {
                let bridged = format!("{c0}{m}{c2}");
                if self.has_prefix(&bridged) {
                    return Some(units_of(&bridged));
                }
            }
        }
        None
    }
'@
Replace-DigitsContract "        let s: String = keys.iter().map(|&k| symbol_of_key(k)).collect::<Option<String>>()?;`n        self.has_prefix(&s).then(|| units_of(&s))`n    }" $mixedLegal.Replace("`r`n","`n").TrimEnd()
Replace-DigitsContract '    pub fn decide(&self, c: &str, emitted: &[char], buf: &[char], extra: Option<char>, prev_d: Option<usize>, closing: bool, complete: bool, reorder: Option<(f64, f64)>) -> Decision {' "    pub fn decide(&self, c: &str, emitted: &[char], buf: &[char], extra: Option<char>, prev_d: Option<usize>, closing: bool, complete: bool, reorder: Option<(f64, f64)>) -> Decision {`n        self.decide_mixed(c, emitted, buf, extra, prev_d, closing, complete, reorder, false)`n    }`n`n    #[allow(clippy::too_many_arguments)]`n    pub fn decide_mixed(&self, c: &str, emitted: &[char], buf: &[char], extra: Option<char>, prev_d: Option<usize>, closing: bool, complete: bool, reorder: Option<(f64, f64)>, mixed_order: bool) -> Decision {"
Replace-DigitsContract '                if let Some(units) = self.legal.tail_units(&tail) {' '                if let Some(units) = if mixed_order { self.legal.tail_units_mixed(&tail) } else { self.legal.tail_units(&tail) } {'
Set-Content $digitsFile $digitsContent -Encoding utf8NoBOM

$digitLayerFile = Join-Path $CorePath 'src/engine/digit_layer.rs'
$digitLayerContent = (Get-Content $digitLayerFile -Raw).Replace("`r`n","`n")
function Replace-DigitLayerContract([string]$old,[string]$new,[int]$expected=1) {
    if ([regex]::Matches($script:digitLayerContent,[regex]::Escape($old)).Count -ne $expected) { throw "Upstream digit_layer contract changed: $old" }
    $script:digitLayerContent = $script:digitLayerContent.Replace($old,$new)
}
Replace-DigitLayerContract "    pub reorder: Option<(f64, f64)>,`n}" "    pub reorder: Option<(f64, f64)>,`n    pub mixed_order: bool,`n}"
Replace-DigitLayerContract "    pub fn scorer(&self) -> Scorer<'_> {`n        Scorer { table: &self.table, lm: &self.st.lm, idx: self.st.capped.predict_index(&self.st.lm), legal: &self.cache.legal, cfg: self.st.lm.scoring(self.profile) }`n    }" "    pub fn scorer(&self) -> Scorer<'_> {`n        Scorer { table: &self.table, lm: &self.st.lm, idx: self.st.capped.predict_index(&self.st.lm), legal: &self.cache.legal, cfg: self.st.lm.scoring(self.profile) }`n    }`n    #[allow(clippy::too_many_arguments)]`n    pub fn decide(&self, c: &str, emitted: &[char], buf: &[char], extra: Option<char>, prev_d: Option<usize>, closing: bool, complete: bool, reorder: Option<(f64, f64)>) -> Decision {`n        self.scorer().decide_mixed(c, emitted, buf, extra, prev_d, closing, complete, reorder, self.mixed_order)`n    }"
Replace-DigitLayerContract 'return Some(DigitEnv { st, table, cache: c, profile: self.profile, reorder });' 'return Some(DigitEnv { st, table, cache: c, profile: self.profile, reorder, mixed_order: self.mixed_input });'
Replace-DigitLayerContract 'Some(DigitEnv { st, table, cache, profile: self.profile, reorder })' 'Some(DigitEnv { st, table, cache, profile: self.profile, reorder, mixed_order: self.mixed_input })'
Replace-DigitLayerContract 'env.scorer().decide(' 'env.decide(' 5
$earlyTone = @'
        run.buf.push(c);
        if self.mixed_order_active() && run.emitted.is_empty() {
            if let [body, ending, last] = run.buf.as_slice() {
                if let Some(tone) = Layout::Standard.tone_of(*ending) {
                    let symbols = [*body, *last];
                    if self.windows_early_reading(&body.to_string(), tone, *last).is_some() {
                        return self.drun_finish(run, 0, &symbols, tone, String::new());
                    }
                }
            }
        }
        let mut flushed = Vec::new();
'@
Replace-DigitLayerContract "        run.buf.push(c);`n        let mut flushed = Vec::new();" $earlyTone.Replace("`r`n","`n").TrimEnd()
Replace-DigitLayerContract 'let Some(mut syl) = body.iter().map(|&k| Layout::Standard.symbol_of(k).map(|x| x.1)).collect::<Option<String>>() else { continue };' 'let Some(mut syl) = (if self.mixed_order_active() { self.mixed_reading_order(&body.iter().collect::<String>(), false) } else { body.iter().map(|&k| Layout::Standard.symbol_of(k).map(|x| x.1)).collect::<Option<String>>() }) else { continue };'
Set-Content $digitLayerFile $digitLayerContent -Encoding utf8NoBOM

& "$PSScriptRoot/prepare-english.ps1" | Out-Null
Copy-Item "$root/build/english-words.txt" "$CorePath/src/english-words.txt" -Force
Add-Content "$CorePath/src/ffi.rs" ("`n" + (Get-Content "$root/platform/smart_input_windows_ffi.rs" -Raw))
