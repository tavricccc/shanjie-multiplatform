//! Public fixtures only; no installed data or user settings.
// This module is compiled only for tests. RELEASE feeds the sealed model/data
// directory; standalone Cargo tests retain their existing dist/data default.
fn test_data_root() -> std::path::PathBuf {
    std::env::var_os("SHANJIE_TEST_DATA_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dist/data"))
}

use shanjie_core::{engine::{Engine,Layout,Key,KeyKind,ResetMode,MOD_SHIFT},lm::Profile,Lexicon};
use std::sync::Arc;

#[test]
#[ignore = "Reads shipping F32 models; the mixed-input CTest delegate runs Windows model regressions"]
fn school_word_boost_reaches_windows_models_without_changing_general_phrases() {
    let data = test_data_root();
    let rows = std::fs::read_to_string(data.join("word-boost.tsv")).unwrap();
    let schools: Vec<_> = rows.lines().filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(|line| { let fields: Vec<_> = line.split('\t').collect(); (fields[0], fields[1]) }).collect();
    let general = ["ㄋㄧˇ ㄏㄠˇ", "ㄨㄛˇ ㄒㄧㄤˇ ㄑㄩˋ", "ㄓㄜˋ ㄍㄜ˙", "ㄐㄧㄣ ㄊㄧㄢ"];
    for layout in [Layout::Standard, Layout::Eten] {
        for profile in [Profile::Chat, Profile::Formal] {
            // The ordinary constructor gives the evaluation-only off switch its own capped lexicon;
            // production sessions intentionally share their immutable default-on cached state.
            let packs = data.join("packs");
            let mut off = Engine::new_with_packs(&data, layout, Some((&packs, 29))).unwrap();
            let mut on = Engine::new_with_personal(&data, layout, None, 29).unwrap();
            for engine in [&mut off, &mut on] {
                engine.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
                engine.load_tinylm(&data.join("models/builtin/tinylm.sjtl")).unwrap();
                engine.load_colloquial(&data.join("models/builtin/colloquial.sjlm")).unwrap();
                engine.set_profile(profile).unwrap();
                engine.set_prediction(false).unwrap();
                engine.set_english(false).unwrap();
            }
            off.set_word_boost(false, shanjie_core::lm::WORD_BOOST);
            assert!(on.word_boost_loaded());
            assert!(on.word_boost_tag().starts_with("+wb:"));
            assert!(off.word_boost_tag().is_empty());
            let decode = |engine: &mut Engine, reading: &str| {
                engine.reset(ResetMode::Discard);
                for syllable in reading.split(' ') {
                    let mut toned = false;
                    for symbol in syllable.chars() {
                        let key = if let Some(tone) = layout.key_of_tone(symbol) { toned = true; tone }
                            else { layout.key_of_symbol(symbol).unwrap() };
                        engine.key(Key::ch(key, 0)).unwrap();
                    }
                    if !toned { engine.key(Key::new(KeyKind::Space)).unwrap(); }
                }
                if let Some(job) = engine.take_rerank_job() { engine.apply_rerank(job.run()).unwrap(); }
                engine.key(Key::new(KeyKind::Enter)).unwrap().commit
            };
            for rerank in [false, true] {
                off.set_rerank(rerank).unwrap();
                on.set_rerank(rerank).unwrap();
                let (mut before, mut after) = (0, 0);
                for &(word, reading) in &schools {
                    let a = decode(&mut off, reading);
                    let b = decode(&mut on, reading);
                    before += usize::from(a == word);
                    after += usize::from(b == word);
                    assert!(a != word || b == word, "school regression: {word}, {a} -> {b}");
                }
                assert!(after >= before);
                println!("WORD_BOOST layout={} profile={profile:?} rerank={rerank} top1={before}->{after}/{}", if layout == Layout::Eten {"eten"} else {"standard"}, schools.len());
                for reading in general { assert_eq!(decode(&mut off, reading), decode(&mut on, reading), "general phrase changed: {reading}"); }
            }
        }
    }
}

#[test]
#[ignore = "Reads the built lexicon in dist/data"]
fn restored_taiwanese_phrases_are_loaded_at_their_readings() {
    let lexicon = shanjie_core::engine::windows_base_lexicon(&test_data_root()).unwrap();
    for (reading, word) in [(["ㄒㄧˋ", "ㄕㄤˋ"], "系上"), (["ㄞ", "ㄉㄠˋ"], "挨到")] {
        let reading = reading.map(str::to_owned);
        assert!(
            lexicon.entries(&reading).iter().any(|(entry, _)| *entry == word),
            "{word} must be available at {}",
            reading.join(" "),
        );
    }
}

#[test]
#[ignore = "Reads the built lexicon in dist/data"]
fn pruned_overlay_readings_are_absent_from_the_runtime_lexicon() {
    let lexicon = shanjie_core::engine::windows_base_lexicon(&test_data_root()).unwrap();
    for (reading, word) in [
        (&["ㄈㄨˊ", "ㄓㄡ", "ㄓㄢˋ"][..], "福州站"),
        (&["ㄎㄚ", "ㄌㄚ"][..], "哈喇"),
        (&["ㄎㄚ", "ㄌㄚ˙"][..], "哈喇"),
    ] {
        let reading: Vec<_> = reading.iter().map(|syllable| (*syllable).to_owned()).collect();
        assert!(
            !lexicon.entries(&reading).iter().any(|(entry, _)| *entry == word),
            "{word} must not have an overlay entry at {}",
            reading.join(" "),
        );
    }
}

#[test]
#[ignore = "Reads the built lexicon in dist/data"]
fn submitted_words_are_available_only_at_the_intended_readings() {
    let lexicon = shanjie_core::engine::windows_base_lexicon(&test_data_root()).unwrap();
    let has_word = |word: &str, reading: &str| {
        let syllables: Vec<_> = reading.split_whitespace().map(str::to_owned).collect();
        lexicon.entries(&syllables).iter().any(|(entry, _)| *entry == word)
    };

    for (word, reading) in [
        ("整新機", "ㄓㄥˇ ㄒㄧㄣ ㄐㄧ"),
        ("幣托", "ㄅㄧˋ ㄊㄨㄛ"),
        ("圖奇", "ㄊㄨˊ ㄑㄧˊ"),
        ("健保快易通", "ㄐㄧㄢˋ ㄅㄠˇ ㄎㄨㄞˋ ㄧˋ ㄊㄨㄥ"),
        ("莫德納", "ㄇㄛˋ ㄉㄜˊ ㄋㄚˋ"),
        ("隱適美", "ㄧㄣˇ ㄕˋ ㄇㄟˇ"),
        ("星巴", "ㄒㄧㄥ ㄅㄚ"),
        // These additions must keep the readings already in the base lexicon.
        ("迷你", "ㄇㄧˇ ㄋㄧˇ"),
        ("迷你", "ㄇㄧˊ ㄋㄧˇ"),
        ("倒垃圾", "ㄉㄠˋ ㄌㄚ ㄐㄧ"),
        ("倒垃圾", "ㄉㄠˋ ㄌㄜˋ ㄙㄜˋ"),
        ("關係", "ㄍㄨㄢ ㄒㄧ"),
        ("關係", "ㄍㄨㄢ ㄒㄧˋ"),
        ("傾斜", "ㄑㄧㄥˇ ㄒㄧㄝˊ"),
        ("傾斜", "ㄑㄧㄥ ㄒㄧㄝˊ"),
        // 空白頁 is re-added with both the dictionary reading and the submitted reading.
        ("重開", "ㄔㄨㄥˊ ㄎㄞ"),
        ("官將首", "ㄍㄨㄢ ㄐㄧㄤˋ ㄕㄡˇ"),
        ("空白頁", "ㄎㄨㄥˋ ㄅㄞˊ ㄧㄝˋ"),
        ("空白頁", "ㄎㄨㄥ ㄅㄞˊ ㄧㄝˋ"),
        ("鑭系", "ㄌㄢˊ ㄒㄧˋ"),
        ("錒系", "ㄚ ㄒㄧˋ"),
    ] {
        assert!(has_word(word, reading), "{word} must be available at {reading}");
    }

    for (word, reading) in [
        ("重開", "ㄓㄨㄥˋ ㄎㄞ"),
        ("官將首", "ㄍㄨㄢ ㄐㄧㄤ ㄕㄡˇ"),
        ("鑭系", "ㄌㄢˋ ㄒㄧˋ"),
        ("錒系", "ㄜ ㄒㄧˋ"),
    ] {
        assert!(!has_word(word, reading), "{word} must not be available at {reading}");
    }
}

#[test]
#[ignore = "Reads the built lexicon and model in dist/data"]
fn expanded_names_are_available_at_their_readings() {
    let lexicon = shanjie_core::engine::windows_base_lexicon(&test_data_root()).unwrap();
    for (reading, word) in [
        (&["ㄈㄨˊ", "ㄓㄡ", "ㄓㄢˋ"][..], "浮洲站"),
        (&["ㄕㄢˋ", "ㄐㄧㄝˇ", "ㄕㄨ", "ㄖㄨˋ", "ㄈㄚˇ"][..], "善解輸入法"),
        (&["ㄒㄧㄠˇ", "ㄎㄨㄞˋ", "ㄒㄧ"][..], "小檜溪"),
        (&["ㄧˋ", "ㄉㄚˋ"][..], "藝大"),
    ] {
        let reading: Vec<_> = reading.iter().map(|syllable| (*syllable).to_owned()).collect();
        assert!(lexicon.entries(&reading).iter().any(|(entry, _)| *entry == word), "{word}");
    }
    for layout in [Layout::Standard, Layout::Eten] {
        for profile in [Profile::Chat, Profile::Formal] {
            let mut engine = Engine::new_with_personal(&test_data_root(), layout, None, 0).unwrap();
            engine.load_lm(&test_data_root().join("models/builtin/bigram.winmap")).unwrap();
            engine.set_profile(profile).unwrap();
            engine.set_prediction(false).unwrap();
            let mut decoded = String::new();
            for symbol in "ㄧˋㄉㄚˋ".chars() {
                let key = layout.key_of_tone(symbol).or_else(|| layout.key_of_symbol(symbol)).unwrap();
                decoded = engine.key(Key::ch(key, 0)).unwrap().preedit;
            }
            let row = engine.key(Key::new(KeyKind::Down)).unwrap();
            assert!(row.candidates.iter().any(|word| word == "藝大"), "school abbreviation must be selectable: eten={} formal={} text={} cursor={} candidates={:?}", layout == Layout::Eten, profile == Profile::Formal, row.preedit, row.cursor_utf16, row.candidates);
            let choice = row.candidates.iter().position(|word| word == "藝大").unwrap();
            assert_eq!(engine.pick(choice).unwrap().unwrap().preedit, "藝大");
            println!("school-list eten={} formal={} decoded={} candidate_first={} picked=藝大", layout == Layout::Eten, profile == Profile::Formal, decoded, row.candidates[0]);
        }
    }
}

#[test]
#[ignore = "Reads the built data and model in dist/data; the mixed-input CTest delegate runs it"]
fn raw_decimal_fuzzy_and_standalone_tone_combinations_keep_literal_input() {
    let data = test_data_root();
    for layout in [Layout::Standard, Layout::Eten] {
        for fuzzy in [0, 32] {
            for standalone in [false, true] {
                let mut e = Engine::new_with_personal(&data, layout, None, 0).unwrap();
                e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
                e.set_prediction(false).unwrap();
                e.set_windows_input_options((1 << 20) | (1 << 21) | (1 << 23) | (1 << 24) | u32::from(standalone));
                e.set_upstream_english(false, true, true, true).unwrap();
                e.set_mixed_input(true);
                e.set_fuzzy(fuzzy).unwrap();
                let press = |e: &mut Engine, keys: &str| {
                    keys.chars().map(|ch| e.key(Key::ch(ch, 0)).unwrap()).last().unwrap()
                };
                for number in ["3.14", "0.5", "13.14", "34.6", "6.7", "7.3", "3.14159", "1.3"] {
                    let out = press(&mut e, number);
                    assert_eq!(out.preedit, number, "eten={} fuzzy={fuzzy} standalone={standalone}", layout == Layout::Eten);
                    assert!(out.commit.is_empty());
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, number);
                    assert!(e.key(Key::new(KeyKind::Enter)).unwrap().commit.is_empty());
                }
                press(&mut e, "3.14");
                assert_eq!(e.key(Key::new(KeyKind::Backspace)).unwrap().preedit, "3.1");
                assert_eq!(e.key(Key::new(KeyKind::Left)).unwrap().cursor_utf16, 2);
                assert_eq!(e.key(Key::new(KeyKind::Backspace)).unwrap().preedit, "31");
                e.key(Key::new(KeyKind::End)).unwrap();
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "31");
                let ambiguous: &[(&str, &str)] = if layout == Layout::Standard {
                    &[("2.3", "抖"), ("2.4", "豆"), ("5.3", "肘")]
                } else {
                    &[("8.3", "產")]
                };
                for &(keys, word) in ambiguous {
                    let out = press(&mut e, keys);
                    assert_ne!(out.preedit, keys, "complete Zhuyin takes precedence over the decimal interpretation");
                    let row = e.key(Key::new(KeyKind::Down)).unwrap();
                    let literal = row.candidates.iter().position(|s| s == keys).expect("numeric alternative");
                    assert!(row.candidates.iter().any(|s| s == word), "{keys}: {word} remains selectable");
                    assert_eq!(e.pick(literal).unwrap().unwrap().preedit, keys);
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, keys);
                    press(&mut e, keys);
                    let row = e.key(Key::new(KeyKind::Down)).unwrap();
                    let han = row.candidates.iter().position(|s| s == word).unwrap();
                    assert_eq!(e.pick(han).unwrap().unwrap().preedit, word);
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, word);
                }
                if layout == Layout::Standard {
                    for (keys, expected) in [("184", "爸"), ("3.14su3", "3.14你"), ("su33.14", "你3.14")] {
                        assert_eq!(press(&mut e, keys).preedit, expected, "fuzzy={fuzzy} standalone={standalone} {keys}");
                        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, expected);
                    }
                }
                let tones = if layout == Layout::Standard {
                    [('3', "ˇ"), ('4', "ˋ"), ('6', "ˊ"), ('7', "˙")]
                } else {
                    [('3', "ˇ"), ('4', "ˋ"), ('2', "ˊ"), ('1', "˙")]
                };
                for (digit, tone) in tones {
                    let expected = if standalone { tone.to_string() } else { digit.to_string() };
                    assert_eq!(e.key(Key::ch(digit, 0)).unwrap().preedit, expected);
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, expected);
                }
            }
        }
    }
}

#[test]
fn raw_digit_navigation_preserves_editable_literal_and_cursor() {
    for digit in "125890".chars() {
        for (key, cursor) in [(KeyKind::Left, 0), (KeyKind::Home, 0), (KeyKind::Right, 1), (KeyKind::End, 1)] {
            let lex = Arc::new(Lexicon::parse("ㄅ ㄅ -0.5\n").unwrap());
            let mut e = Engine::with_lexicon(lex, Layout::Standard);
            e.set_mixed_input(true);
            e.set_windows_input_options(1 << 20 | 1 << 23);
            assert_eq!(e.key(Key::ch(digit, 0)).unwrap().preedit, digit.to_string());
            let out = e.key(Key::new(key)).unwrap();
            assert_eq!(out.preedit, digit.to_string());
            assert_eq!(out.cursor_utf16, cursor);
            assert!(out.commit.is_empty() && !e.windows_phonetic_pending());
            let text = if cursor == 0 { format!("x{digit}") } else { format!("{digit}x") };
            assert_eq!(e.insert_windows_literal("x").unwrap().preedit, text);
            assert_eq!(e.key(Key::new(KeyKind::Backspace)).unwrap().preedit, digit.to_string());
            assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, digit.to_string());
        }
    }
}

#[test]
fn raw_decimal_prefix_can_complete_a_han_syllable() {
    for fuzzy in [0, 32] {
        for standalone in [false, true] {
            for right in [false, true] {
                let lex = Arc::new(Lexicon::parse("ㄉㄡˇ 抖 -1\nㄉㄡˋ 豆 -1\nㄓㄡˇ 肘 -1\nㄧㄣ 音 -1\nㄉㄨㄥˋ 動 -1\n").unwrap());
                let mut e = Engine::with_lexicon(lex, Layout::Standard);
                e.set_mixed_input(true);
                e.set_candidate_anchor(right);
                e.set_windows_input_options((1 << 20) | (1 << 23) | (1 << 24) | u32::from(standalone));
                e.set_fuzzy(fuzzy).unwrap();
                let press = |e: &mut Engine, keys: &str| keys.chars().map(|ch| e.key(if ch == ' ' { Key::new(KeyKind::Space) } else { Key::ch(ch, 0) }).unwrap()).last().unwrap();
                for (keys, text) in [("2.3", "抖"), ("2.4", "豆"), ("5.3", "肘"), ("2.3up ", "抖音"), ("2.32j/4", "抖動")] {
                    assert_eq!(press(&mut e, keys).preedit, text, "{keys} fuzzy={fuzzy} standalone={standalone} right={right}");
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, text);
                }
                press(&mut e, "2.3");
                let row = e.key(Key::new(KeyKind::Down)).unwrap();
                let number = row.candidates.iter().position(|s| s == "2.3").expect("the numeric interpretation remains selectable");
                assert_eq!(e.pick(number).unwrap().unwrap().preedit, "2.3");
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "2.3");
                assert_eq!(press(&mut e, "3.14").preedit, "3.14");
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "3.14");
                for number in ["2.", "1.23"] {
                    press(&mut e, number);
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, number);
                }
            }
        }
    }
}

#[test]
fn raw_decimal_priority_requires_an_exact_han_reading() {
    for layout in [Layout::Standard, Layout::Eten] {
        for fuzzy in [0, 32] {
            for standalone in [false, true] {
                let lex = Arc::new(Lexicon::parse("ㄉㄡˇ 抖 -1\nㄔㄢˇ 產 -1\n").unwrap());
                let mut e = Engine::with_lexicon(lex, layout);
                e.set_mixed_input(true);
                e.set_windows_input_options((1 << 20) | (1 << 23) | (1 << 24) | u32::from(standalone));
                e.set_fuzzy(fuzzy).unwrap();
                for ch in "1.3".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "1.3", "fuzzy={fuzzy} standalone={standalone}");
                if layout == Layout::Eten {
                    for ch in "8.3".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
                    let row = e.key(Key::new(KeyKind::Down)).unwrap();
                    assert!(row.candidates.iter().any(|s| s == "產"));
                    let numeric = row.candidates.iter().position(|s| s == "8.3").expect("ETen numeric alternative");
                    e.pick(numeric).unwrap();
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "8.3");
                }
            }
        }
    }
}

#[test]
fn zhuyin_only_keeps_every_symbol_and_tone_in_typed_order() {
    for (layout, keys) in [
        (Layout::Standard, "1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-6347"),
        (Layout::Eten, "bpmfdtnlvkhg7c,./j;'sexuaorwiqzy890-=2341"),
    ] {
        let lex = Arc::new(Lexicon::parse("ㄋㄧˇ 你 -0.1\nㄏㄠˇ 好 -0.1\n").unwrap());
        let mut e = Engine::with_lexicon(lex, layout);
        e.set_learning(true);
        e.set_windows_input_options(1 << 25 | 1 << 23 | 1 << 24);
        e.set_upstream_english(true, true, true, true).unwrap();
        for ch in keys.chars() {
            let out = e.key(Key::ch(ch, 0)).unwrap();
            assert!(out.candidates.is_empty() && !e.windows_phonetic_pending());
        }
        e.key(Key::new(KeyKind::Space)).unwrap();
        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,
            "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦˊˇˋ˙ ");
        assert!(e.learner().records().is_empty());
    }
}

#[test]
fn zhuyin_only_edits_symbols_and_restores_normal_conversion_when_disabled() {
    let lex = Arc::new(Lexicon::parse("ㄋㄧˇ 你 -0.1\nㄏㄠˇ 好 -0.1\n").unwrap());
    let mut e = Engine::with_lexicon(lex, Layout::Standard);
    e.set_mixed_input(true);
    e.set_windows_input_options(1 << 25 | 1 << 21);
    for ch in "su3cl3".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
    for kind in [KeyKind::Up, KeyKind::Down] {
        let out = e.key(Key::new(kind)).unwrap();
        assert_eq!(out.preedit, "ㄋㄧˇㄏㄠˇ");
        assert!(out.candidates.is_empty());
    }
    e.key(Key::new(KeyKind::Home)).unwrap();
    e.key(Key::new(KeyKind::Right)).unwrap();
    assert_eq!(e.key(Key::new(KeyKind::Delete)).unwrap().preedit, "ㄋˇㄏㄠˇ");
    assert_eq!(e.key(Key::ch('u', 0)).unwrap().preedit, "ㄋㄧˇㄏㄠˇ");
    assert_eq!(e.key(Key::new(KeyKind::Backspace)).unwrap().preedit, "ㄋˇㄏㄠˇ");
    e.key(Key::new(KeyKind::Right)).unwrap();
    let out = e.key(Key::new(KeyKind::Enter)).unwrap();
    assert_eq!((out.commit.as_str(), out.preedit.as_str()), ("ㄋˇ", "ㄏㄠˇ"));
    e.reset(ResetMode::Discard);
    e.set_windows_input_options(0);
    for ch in "su3".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "你");
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn zhuyin_only_never_opens_predictions_with_builtin_data() {
    let data = test_data_root();
    for mixed in [false, true] {
        let mut e = Engine::new(&data, Layout::Standard).unwrap();
        e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
        e.set_prediction(true).unwrap();
        e.set_upstream_english(!mixed, true, true, true).unwrap();
        e.set_mixed_input(mixed);
        e.set_windows_input_options(1 << 25 | 1 << 23 | 1 << 24);
        for ch in "su3cl312347".chars() {
            let out = e.key(Key::ch(ch, 0)).unwrap();
            assert!(out.candidates.is_empty());
        }
        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "ㄋㄧˇㄏㄠˇㄅㄉˇˋ˙");
    }
}
#[test]fn incomplete_initial_digits_preserve_literals_and_valid_zhuyin(){
    let lex=Arc::new(Lexicon::parse("ㄋㄧˇ 你 -0.1\nㄐㄧˇ 己 -0.1\nㄅㄚˋ 爸 -0.1\nㄨㄛˇ 我 -0.1\nㄎㄢˋ 看 -0.1\n").unwrap());
    {
        let mut e=Engine::with_lexicon(lex.clone(),Layout::Standard);
        e.set_mixed_input(true);
        for (keys,want) in [("r3","r3"),("r4","r4"),("r6","r6"),("r7","r7"),("r3467","r3467"),("r3a","r3a"),
            ("r3su3","r3你"),("q3","q3"),("w3","w3"),("e3","e3"),("13","13"),("14","14"),("16","16"),("17","17"),
            ("13467","13467"),("1234567890","1234567890"),("13su3","13你"),("su3","你"),("ru3","己"),("ji3","我"),("ij3","我"),
            ("d04","看"),("0d4","看"),("184","爸")]{
            for c in keys.chars(){assert!(e.key(Key::ch(c,0)).unwrap().handled);}
            assert_eq!(e.reset(ResetMode::Commit).commit,want,"{keys}");
            assert!(e.reset(ResetMode::Commit).commit.is_empty());
        }
        for c in "r3".chars(){e.key(Key::ch(c,0)).unwrap();}
        e.key(Key::new(KeyKind::Backspace)).unwrap();
        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,"r");
        for c in "r4".chars(){e.key(Key::ch(c,0)).unwrap();}
        e.reset(ResetMode::Discard);
        for c in "su3".chars(){e.key(Key::ch(c,0)).unwrap();}
        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,"你");
    }
}

#[test]
fn first_tones_recover_whole_reordered_syllables_and_keep_mixed_boundaries() {
    let lex = Arc::new(
        Lexicon::parse(
            "ㄨㄛ 窩 -0.1\nㄐㄧㄥ 經 -0.1\nㄊㄚ 他 -0.1\nㄊㄞˋ 太 -0.1\nㄐㄧㄢˇ 簡 -0.1\nㄋㄧˇ 你 -0.1\nㄋㄧㄠˇ 鳥 -0.1\n",
        )
        .unwrap(),
    );
    let press = |e: &mut Engine, keys: &str| {
        let mut out = None;
        for ch in keys.chars() {
            let key = if ch == ' ' { Key::new(KeyKind::Space) } else { Key::ch(ch, 0) };
            out = Some(e.key_with_latin(key, ch.is_ascii_alphabetic().then_some(ch)).unwrap());
        }
        out.unwrap()
    };
    for symbols in [false, true] {
        let mut e = Engine::with_lexicon(lex.clone(), Layout::Standard);
        e.set_mixed_input(true);
        e.set_upstream_english(false, true, true, true).unwrap();
        e.set_windows_input_options(if symbols { 0 } else { 1 << 20 });

        for (keys, want) in [
            ("ij ", "窩"),
            ("ur/ ", "經"),
            ("8w ", "他"),
            ("9w4", "太"),
            ("u0r3", "簡"),
        ] {
            assert_eq!(press(&mut e, keys).preedit, want, "raw-key mixing symbols={symbols} {keys}");
            let down = e.key(Key::new(KeyKind::Down)).unwrap();
            let idx = down.candidates.iter().position(|c| c == keys).expect("typed literal selectable");
            assert_eq!(e.pick(idx).unwrap().unwrap().preedit, keys);
            e.reset(ResetMode::Discard);
        }

        for (keys, want) in [
            ("w4u0r3", "w4簡"),
            ("w48w ", "w4他"),
            ("r3us3", "r3你"),
            ("callsu3", "call你"),
            ("callus3", "call你"),
            ("the ", "the "),
            ("and ", "and "),
            ("not ", "not "),
            ("too ", "too "),
            ("see ", "see "),
            ("kanji ", "kanji "),
            ("input ", "input "),
            ("thorium ", "thorium "),
            ("ubuntu ", "ubuntu "),
        ] {
            assert_eq!(press(&mut e, keys).preedit, want, "raw-key mixing symbols={symbols} {keys}");
            e.reset(ResetMode::Discard);
        }
    }

}

#[test]
fn unshifted_reordered_first_tones_beat_english_words_and_keep_literal_candidates() {
    let std_lex = Arc::new(
        Lexicon::parse(
            "ㄕㄨㄛ 說 -0.1\nㄔㄨㄟ 吹 -0.1\nㄑㄧㄠ 敲 -0.1\nㄐㄧㄠ 教 -0.1\nㄐㄩㄣ 軍 -0.1\nㄨㄛ 窩 -0.1\n",
        )
        .unwrap(),
    );
    let press_latin = |e: &mut Engine, keys: &str, caps: bool, shift_first: bool, shift_all: bool| {
        let mut out = None;
        for (idx, ch) in keys.chars().enumerate() {
            if ch == ' ' {
                out = Some(e.key(Key::new(KeyKind::Space)).unwrap());
                continue;
            }
            let shifted = shift_all || (shift_first && idx == 0);
            let mods = if shifted { MOD_SHIFT } else { 0 };
            let lower = ch.to_ascii_lowercase();
            let display = if caps ^ shifted {
                lower.to_ascii_uppercase()
            } else {
                lower
            };
            out = Some(e.key_with_latin(Key::ch(lower, mods), Some(display)).unwrap());
        }
        out.unwrap()
    };

    for right_anchor in [false, true] {
        let mut e = Engine::with_lexicon(std_lex.clone(), Layout::Standard);
        e.set_mixed_input(true);
        e.set_mixed_tolerance(true);
        e.set_upstream_english(false, true, true, true).unwrap();
        e.set_candidate_anchor(right_anchor);

        for perm in ["gji ", "gij ", "jgi ", "jig ", "igj ", "ijg "] {
            let out = press_latin(&mut e, perm, false, false, false);
            assert_eq!(out.preedit, "說", "raw-key mixing right={right_anchor} {perm}");
            let down = e.key(Key::new(KeyKind::Down)).unwrap();
            let idx = down
                .candidates
                .iter()
                .position(|c| c == perm)
                .unwrap_or_else(|| panic!("missing literal {perm:?} in {:?}", down.candidates));
            assert_eq!(e.pick(idx).unwrap().unwrap().preedit, perm);
            e.reset(ResetMode::Discard);
        }

        for (keys, want) in [
            ("jot ", "吹"),
            ("flu ", "敲"),
            ("lur ", "教"),
            ("rpm ", "軍"),
        ] {
            let out = press_latin(&mut e, keys, false, false, false);
            assert_eq!(out.preedit, want, "raw-key mixing right={right_anchor} {keys}");
            let down = e.key(Key::new(KeyKind::Down)).unwrap();
            let idx = down.candidates.iter().position(|c| c == keys).expect("literal candidate");
            assert_eq!(e.pick(idx).unwrap().unwrap().preedit, keys);
            e.reset(ResetMode::Discard);
        }

        // Caps Lock without Shift still converts to Chinese while preserving uppercase literal candidate.
        let caps_out = press_latin(&mut e, "jig ", true, false, false);
        assert_eq!(caps_out.preedit, "說", "Caps Lock unshifted raw-key mixing right={right_anchor}");
        let caps_down = e.key(Key::new(KeyKind::Down)).unwrap();
        let caps_idx = caps_down
            .candidates
            .iter()
            .position(|c| c == "JIG ")
            .unwrap_or_else(|| panic!("missing uppercase literal in {:?}", caps_down.candidates));
        assert_eq!(e.pick(caps_idx).unwrap().unwrap().preedit, "JIG ");
        e.reset(ResetMode::Discard);

        // Explicit Shift keeps English (both normal Shift and Shift-lowercase under Caps Lock).
        let expected_space = " ";
        press_latin(&mut e, "jig ", false, true, false);
        assert_eq!(
            e.reset(ResetMode::Commit).commit,
            format!("Jig{expected_space}"),
            "Shift-first raw-key mixing"
        );
        press_latin(&mut e, "jig ", false, false, true);
        assert_eq!(
            e.reset(ResetMode::Commit).commit,
            format!("JIG{expected_space}"),
            "Shift-all raw-key mixing"
        );
        press_latin(&mut e, "jig ", true, false, true);
        assert_eq!(
            e.reset(ResetMode::Commit).commit,
            format!("jig{expected_space}"),
            "Caps+Shift lowercase raw-key mixing"
        );

        // Repeated-letter and suffix-trap English words stay English even with tolerance on.
        for word in ["too ", "see ", "kanji "] {
            let out = press_latin(&mut e, word, false, false, false);
            assert_eq!(out.preedit, word, "raw-key mixing right={right_anchor} {word}");
            e.reset(ResetMode::Discard);
        }
    }


    // Eten layout reordered first-tone words also convert and keep English literal candidates.
    let eten_lex = Arc::new(Lexicon::parse("ㄐㄧㄚ 家 -0.1\nㄊㄨㄛ 脫 -0.1\n").unwrap());
    for right_anchor in [false, true] {
        let mut e = Engine::with_lexicon(eten_lex.clone(), Layout::Eten);
        e.set_mixed_input(true);
        e.set_candidate_anchor(right_anchor);
        for (keys, want) in [("age ", "家"), ("tox ", "脫")] {
            let out = press_latin(&mut e, keys, false, false, false);
            assert_eq!(out.preedit, want, "eten right={right_anchor} {keys}");
            let down = e.key(Key::new(KeyKind::Down)).unwrap();
            let idx = down.candidates.iter().position(|c| c == keys).expect("eten literal candidate");
            assert_eq!(e.pick(idx).unwrap().unwrap().preedit, keys);
            e.reset(ResetMode::Discard);
        }
    }
}

#[test]
fn shifted_english_stays_literal_at_space_and_does_not_leak_to_next_reading() {
    let lex = Arc::new(
        Lexicon::parse("ㄨㄛ 窩 -0.1\nㄙㄠ 騷 -0.1\nㄇㄒ ㄇㄒ -0.9\n").unwrap(),
    );
    let mut e = Engine::with_lexicon(lex.clone(), Layout::Standard);
    e.set_mixed_input(true);
    e.set_upstream_english(false, true, true, true).unwrap();

    e.key_with_latin(Key::ch('l', MOD_SHIFT), Some('L')).unwrap();
    e.key_with_latin(Key::ch('s', 0), Some('s')).unwrap();
    e.key(Key::new(KeyKind::Space)).unwrap();
    for ch in "ij ".chars() {
        let key = if ch == ' ' { Key::new(KeyKind::Space) } else { Key::ch(ch, 0) };
        e.key_with_latin(key, ch.is_ascii_alphabetic().then_some(ch)).unwrap();
    }
    let expected = "Ls 窩";
    assert_eq!(e.reset(ResetMode::Commit).commit, expected, "raw-key mixing");

}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 and the release job run it after the build"]
fn digit_runs_hand_back_complete_readings_to_windows_mixing() {
    let data=test_data_root();
    let mut e=Engine::new(&data,Layout::Standard).unwrap();
    e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
    e.set_windows_input_options((1<<20)|(1<<21)|(1<<22)|(1<<23));
    // The mixing mode is one choice: upstream English, raw-key mixing or off.
    for (mixed,english) in [(false,true),(true,false),(false,false)] {
        e.set_mixed_input(mixed);e.set_upstream_english(english,true,true,true).unwrap();
        // Shift+5 and the other TSF symbol paths call the direct punctuation API.
        for keep_reading in [false, true] {
            if mixed || english {
                e.set_windows_input_options((1<<20)|(1<<23)|if keep_reading {1<<22} else {0});
                for prefix in ["", "su3"] {
                    for (digits,mark) in [("99.9","%"),("99.9","％"),("99.9","，"),("99.9","［"),
                        ("1","%"),("99.9","!"),("99.9","("),("99.9","$")] {
                        let before = {
                            let mut out = e.key(Key::new(KeyKind::Esc)).unwrap();
                            for ch in format!("{prefix}{digits}").chars() {
                                out = e.key(Key::ch(ch, 0)).unwrap();
                            }
                            out
                        };
                        if english { assert!(e.digits_typed().is_some()); }
                        let want = format!("{}{digits}{mark}", if prefix.is_empty() {""} else {"你"});
                        let out = e.insert_windows_punctuation(mark).unwrap();
                        assert!(out.commit.is_empty(), "{mixed}/{english} {want}: remains editable");
                        assert_eq!(out.preedit, want, "mixed={mixed}, english={english}, keep_reading={keep_reading}, before={}", before.preedit);
                        assert!(e.digits_typed().is_none());
                        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, want);
                    }
                    for ch in format!("{prefix}99.9").chars() {
                        e.key(Key::ch(ch, 0)).unwrap();
                    }
                    let want_space = format!("{}99.9 ", if prefix.is_empty() {""} else {"你"});
                    let out = e.insert_literal_space().unwrap();
                    assert!(out.commit.is_empty());
                    assert_eq!(out.preedit, want_space);
                    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, want_space);
                }
            }
        }
        e.set_windows_input_options((1<<20)|(1<<21)|(1<<22)|(1<<23));
        if english {
            let out=e.key(Key::ch('9',0)).unwrap();
            assert!(e.digits_typed().is_some(),"the real digit table and model must be active");
            assert!(e.is_mixed_pending(),"Space must reach the open digit run");
            assert_eq!(out.preedit,"9","a buffered key is shown only once");
            e.reset(ResetMode::Discard);
            let press=|e:&mut Engine,keys:&str|{
                let mut out=None;
                for ch in keys.chars() {
                    let key=if ch==' ' {Key::new(KeyKind::Space)} else {Key::ch(ch,0)};
                    out=Some(e.key_with_latin(key,ch.is_ascii_alphabetic().then_some(ch)).unwrap());
                }
                out.unwrap()
            };
            // A lone digit shows as the digit, uncommitted, and Enter sends it; Space keeps composing.
            for digit in ["1","2","5","8","0"] {
                let shown=press(&mut e,digit);
                assert!(shown.commit.is_empty(),"{mixed} {digit}: not committed early");
                assert_eq!(shown.preedit,digit,"{mixed} {digit}");
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,digit,"{mixed} {digit} Enter");
                assert!(e.reset(ResetMode::Commit).commit.is_empty());
                let spaced=press(&mut e,&format!("{digit} "));
                assert!(spaced.commit.is_empty());
                // 5, 8 and 0 alone are whole syllables (ㄓ, ㄚ, ㄢ): Space converts them, as 9 Space does for 哎呦.
                if ["1","2"].contains(&digit) {assert_eq!(spaced.preedit,format!("{digit} "),"{mixed} {digit} Space");}
                e.reset(ResetMode::Discard);
                press(&mut e,digit);
                assert!(e.key(Key::new(KeyKind::Esc)).unwrap().commit.is_empty(),"{mixed} {digit} cancel");
                e.reset(ResetMode::Discard);
            }
            // The keys stay available: later keys still form readings and numbers, also behind a composition.
            for (keys,want) in [("184","爸"),("3.14","3.14"),("2026","2026"),("su31","你1")] {
                assert_eq!(press(&mut e,keys).preedit,want,"{mixed} {keys}");
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,want,"{mixed} {keys} Enter");
                assert!(e.reset(ResetMode::Commit).commit.is_empty());
            }
            press(&mut e,"1");
            assert!(!e.key(Key::new(KeyKind::Down)).unwrap().candidates.is_empty(),"Down still opens the list of the reading");
            e.reset(ResetMode::Discard);
        }
        for (keys,want) in [("9 u. ","哎呦"),("gk42u/4","設定"),
            ("13","13"),("14","14"),("16","16"),("17","17"),("13467","13467"),
            ("r3","r3"),("r4","r4"),("r6","r6"),("r7","r7"),("r3467","r3467")]
        {
            // Literal initial+digit handling is a Windows mixed policy.
            if (!mixed && keys.starts_with('r')) || (!mixed && !english && keys.bytes().all(|c| c.is_ascii_digit())) { continue; }
            let mut shown=String::new();
            for ch in keys.chars() {
                let key=if ch==' ' {Key::new(KeyKind::Space)} else {Key::ch(ch,0)};
                let out=e.key_with_latin(key,ch.is_ascii_alphabetic().then_some(ch)).unwrap();
                assert!(out.commit.is_empty(),"{mixed}/{english} {keys}: no early submission");
                shown=out.preedit;
            }
            assert_eq!(shown,want,"{mixed}/{english} {keys}");
            assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,want);
            assert!(e.reset(ResetMode::Commit).commit.is_empty());
        }
        for (keys,want) in [("9 u. ","哎呦"),("gk42u/4","設定")] {
            for ch in keys.chars() {
                let key=if ch==' ' {Key::new(KeyKind::Space)} else {Key::ch(ch,0)};
                e.key_with_latin(key,ch.is_ascii_alphabetic().then_some(ch.to_ascii_uppercase())).unwrap();
            }
            assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit,want,"Caps display {mixed}/{english}");
        }
    }
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 and the release job run it after the build"]
fn sessions_on_one_model_share_the_digit_tables() {
    let data=test_data_root();
    let model=data.join("models/builtin/bigram.winmap");
    let open=|packs:u32|{
        let mut e=Engine::new_with_personal(&data,Layout::Standard,None,packs).unwrap();
        e.load_lm(&model).unwrap();
        e
    };
    let (mut first,mut second)=(open(0),open(0));
    assert!(first.windows_shares_digit_cache(&second),"a session on the same lexicon and model reuses the tables");
    assert!(!first.windows_shares_digit_cache(&open(shanjie_core::engine::PACK_IT)),"another lexicon builds its own");
    for e in [&mut first,&mut second] {e.set_mixed_input(false);e.set_upstream_english(true,true,true,true).unwrap();}
    for ch in "2026su3".chars() {
        let (a,b)=(first.key(Key::ch(ch,0)).unwrap(),second.key(Key::ch(ch,0)).unwrap());
        assert_eq!((a.preedit,a.candidates),(b.preedit,b.candidates),"after {ch}");
    }
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 and the release job run it after the build"]
fn shifted_caps_tail_refreshes_predictions_in_upstream_english_mode() {
    let data = test_data_root();
    let mut e = Engine::new(&data, Layout::Standard).unwrap();
    e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
    e.set_windows_input_options(0);
    e.set_upstream_english(true, true, true, true).unwrap();
    e.set_prediction(true).unwrap();
    for ch in "gemini".chars() {
        e.key_with_latin(Key::ch(ch, shanjie_core::engine::MOD_SHIFT), Some(ch)).unwrap();
    }
    let mut out = None;
    for ch in "CL3".chars() {
        out = Some(e.key_with_latin(Key::ch(ch.to_ascii_lowercase(), 0), ch.is_ascii_alphabetic().then_some(ch)).unwrap());
    }
    let out = out.unwrap();
    assert_eq!(out.preedit, "Gemini好");
    assert!(!out.candidates.is_empty(), "the restored Chinese syllable must refresh its prediction row");
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 and the release job run it after the build"]
fn mixed_sentences_recover_reordered_syllables() {
    let data = test_data_root();
    let mut e = Engine::new(&data, Layout::Standard).unwrap();
    e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
    let colloquial = data.join("models/builtin/colloquial.sjlm");
    if colloquial.exists() {
        e.load_colloquial(&colloquial).unwrap();
    }
    e.set_mixed_input(true);

    let press = |e: &mut Engine, keys: &str| {
        let mut out = None;
        for ch in keys.chars() {
            let key = if ch == ' ' { Key::new(KeyKind::Space) } else { Key::ch(ch, 0) };
            out = Some(e.key_with_latin(key, ch.is_ascii_alphabetic().then_some(ch)).unwrap());
        }
        out.unwrap()
    };

    e.set_upstream_english(false, true, true, true).unwrap();
    for profile in [Profile::Chat, Profile::Formal] {
        e.set_profile(profile).unwrap();
        for space_symbols in [false, true] {
            let base_opts = (1 << 21) | (1 << 22) | (1 << 23) | if space_symbols { 0 } else { 1 << 20 };
            e.set_windows_input_options(base_opts);

            let want_think_de = if matches!(profile, Profile::Chat) {
                "把他想得太簡單"
            } else {
                "把它想得太簡單"
            };
            let want_think_di = if matches!(profile, Profile::Chat) {
                "把他想的太簡單"
            } else {
                "把它想得太簡單"
            };

            for (keys, want) in [
                ("1838w vu;32k69w4u0r320 ", want_think_de),
                ("8138w ;uv3k269w4u0r320 ", want_think_de),
                ("1838w vu;32k79w4u0r320 ", want_think_di),
                ("1838w ;uv3k279w4u0r320 ", want_think_di),
                ("xu06vm4823n0 h4", "連續打三次"),
                ("w4u0r3", "w4簡"),
                ("ur/ ", "經"),
                ("jig ", "說"),
                ("su3jig kg6ka7", "你說什麼"),
                ("ji3urp wu0 jig 8jc4", "我今天說話"),
                ("flu ap6", "敲門"),
                ("jot z/ ", "吹風"),
                ("ul41j4ul4jt fm4y.3y.3u8 ", "要不要出去走走呀"),
                ("ul41j4ul4jt fm4.y3.y3u8 ", "要不要出去走走呀"),
                (
                    "1j4cl3u4n ji3urp wu0 ao6u.3g6ur0 tj3xu35k4ru04g4fu/6",
                    "不好意思我今天沒有時間處理這件事情",
                ),
                ("ji3urp wu0 1u3rul4a;61l4fu04", "我今天比較忙抱歉"),
                (
                    "xu3194u eo3ji35k4zp4jp6ru041j4ul4jwi u06g6u0r ",
                    "禮拜一給我這份文件不要拖延時間",
                ),
                (
                    "xu3914u eo3ji35k4zp4jp6ru041j4ul4jwi u06g6u0r ",
                    "禮拜一給我這份文件不要拖延時間",
                ),
            ] {
                let out = press(&mut e, keys);
                assert_eq!(
                    out.preedit, want,
                    "profile={profile:?} raw-key mixing space_symbols={space_symbols} keys={keys}"
                );
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, want);
            }

            for tail in ["CL3M/4A87", "LC3M/4A87"] {
                for ch in "gemini".chars() {
                    e.key_with_latin(Key::ch(ch, MOD_SHIFT), Some(ch)).unwrap();
                }
                for ch in tail.chars() {
                    let lower = ch.to_ascii_lowercase();
                    let display = ch.is_ascii_alphabetic().then_some(ch);
                    e.key_with_latin(Key::ch(lower, 0), display).unwrap();
                }
                let out = e.key(Key::new(KeyKind::Enter)).unwrap();
                assert_eq!(
                    out.commit, "gemini好用嗎",
                    "profile={profile:?} raw-key mixing space_symbols={space_symbols} tail={tail}"
                );
            }


        }
    }

}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 runs it after the build"]
fn selected_unlisted_phrase_is_remembered_across_partial_enters() {
    let data = test_data_root();
    // The supplemental dictionary contains 楓之谷, so learn its unlisted homophone.
    let word = "豐之谷";
    let reading = ["ㄈㄥ".into(), "ㄓ".into(), "ㄍㄨˇ".into()];
    let lexicon = shanjie_core::engine::windows_base_lexicon(&data).unwrap();
    assert!(lexicon.entries(&reading).iter().all(|(entry, _)| *entry != word), "learning fixture {word} must be absent from the shipped lexicon");
    for profile in [shanjie_core::lm::Profile::Chat, shanjie_core::lm::Profile::Formal] {
        let mut e = Engine::new_with_personal(&data, Layout::Standard, None, shanjie_core::engine::PACK_ALL).unwrap();
        e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
        e.set_profile(profile).unwrap();
        e.set_prediction(false).unwrap();
        e.set_windows_input_options(1 << 21);
        e.set_candidate_anchor(true);
        e.set_learning(true);
        let type_word = |e: &mut Engine| {
            let mut text = String::new();
            for ch in "z/ 5 ej3".chars() {
                text = e.key(if ch == ' ' { Key::new(KeyKind::Space) } else { Key::ch(ch, 0) }).unwrap().preedit;
            }
            text
        };
        assert_eq!(type_word(&mut e), "風之谷");
        e.key(Key::new(KeyKind::Home)).unwrap();
        let mut out = e.key(Key::new(KeyKind::Down)).unwrap();
        loop {
            if let Some(index) = out.candidates.iter().position(|w| w == "豐") {
                e.pick(index).unwrap().unwrap();
                break;
            }
            assert!(out.first as usize + out.candidates.len() < out.total as usize, "豐 must be selectable");
            out = e.key(Key::new(KeyKind::Space)).unwrap();
        }
        assert!(e.learner().new_word_day(&reading, word).is_some());
        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "豐");
        e.key(Key::new(KeyKind::End)).unwrap();
        assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "之谷");
        assert_eq!(type_word(&mut e), word);
    }
}

fn check_upstream_english_digit_candidates(right: bool, prediction: bool) {
    let data = test_data_root();
    let model = data.join("models/builtin/bigram.winmap");
    let mut e = Engine::new(&data, Layout::Standard).unwrap();
    e.load_lm(&model).unwrap();
    e.set_windows_input_options(1 << 23);
    e.set_candidate_anchor(right);
    e.set_prediction(prediction).unwrap();
    e.set_mixed_input(false);
    e.set_upstream_english(true, true, true, true).unwrap();

    // A lone digit key (1 -> ㄅ, 5 -> ㄓ) opens digit candidates via Down, chooses the Zhuyin
    // symbol as a real reading, and keeps later kanji reselection and composition working.
    assert_eq!(e.key(Key::ch('1', 0)).unwrap().preedit, "1");
    let mut out = e.key(Key::new(KeyKind::Down)).unwrap();
    while !out.candidates.iter().any(|w| w == "ㄅ") {
        assert!((out.first as usize + out.candidates.len()) < out.total as usize, "ㄅ must appear in digit list");
        out = e.key(Key::new(KeyKind::Space)).unwrap();
    }
    let full = out.candidates.iter().position(|w| w == "１").unwrap();
    let zhuyin = out.candidates.iter().position(|w| w == "ㄅ").unwrap();
    assert_eq!(zhuyin, full + 1, "right={right} prediction={prediction} cands={:?}", out.candidates);
    let picked = e.pick(zhuyin).unwrap().unwrap();
    assert_eq!(picked.preedit, "ㄅ");
    for ch in "cl3".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "ㄅ好");

    // Reselecting ㄅ opens its reading window and allows picking a homophone kanji after ㄓ.
    assert_eq!(e.key(Key::ch('1', 0)).unwrap().preedit, "1");
    let mut out = e.key(Key::new(KeyKind::Down)).unwrap();
    while !out.candidates.iter().any(|w| w == "ㄅ") {
        out = e.key(Key::new(KeyKind::Space)).unwrap();
    }
    let zhuyin = out.candidates.iter().position(|w| w == "ㄅ").unwrap();
    e.pick(zhuyin).unwrap().unwrap();
    let down_reading = e.key(Key::new(KeyKind::Down)).unwrap();
    assert!(down_reading.candidates.iter().any(|w| w == "ㄅ"));
    assert_eq!(e.candidate_reading(), "ㄅ");
    e.reset(ResetMode::Discard);

    assert_eq!(e.key(Key::ch('5', 0)).unwrap().preedit, "5");
    let mut out = e.key(Key::new(KeyKind::Down)).unwrap();
    while !out.candidates.iter().any(|w| w == "ㄓ") {
        assert!((out.first as usize + out.candidates.len()) < out.total as usize, "ㄓ must appear in digit list");
        out = e.key(Key::new(KeyKind::Space)).unwrap();
    }
    let zhi = out.candidates.iter().position(|w| w == "ㄓ").unwrap();
    assert_eq!(e.pick(zhi).unwrap().unwrap().preedit, "ㄓ");
    let mut kanji = e.key(Key::new(KeyKind::Down)).unwrap();
    while !kanji.candidates.iter().any(|w| w == "之") {
        assert!((kanji.first as usize + kanji.candidates.len()) < kanji.total as usize, "之 must be selectable from ㄓ");
        kanji = e.key(Key::new(KeyKind::Space)).unwrap();
    }
    let zhi_han = kanji.candidates.iter().position(|w| w == "之").unwrap();
    assert_eq!(e.pick(zhi_han).unwrap().unwrap().preedit, "之");
    for ch in "cl3".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "之好");

    // Every key of digits::ALPHABET exposes its Standard layout Zhuyin symbol in both anchors.
    let cases: [(&str, usize, &str, &str); 13] = [
        ("1", 0, "1", "ㄅ"),
        ("2", 0, "2", "ㄉ"),
        ("5", 0, "5", "ㄓ"),
        ("8", 0, "8", "ㄚ"),
        ("9", 0, "9", "ㄞ"),
        ("0", 0, "0", "ㄢ"),
        ("13", 1, "3", "ˇ"),
        ("14", 1, "4", "ˋ"),
        ("16", 1, "6", "ˊ"),
        ("17", 1, "7", "˙"),
        ("3.14", 1, ".", "ㄡ"),
        ("2026-10", 4, "-", "ㄦ"),
        ("2026/10", 4, "/", "ㄥ"),
    ];
    for (keys, pos, raw, sym) in cases {
        e.reset(ResetMode::Discard);
        let mut last_out = None;
        for ch in keys.chars() {
            last_out = Some(e.key(Key::ch(ch, 0)).unwrap());
        }
        let mut out = last_out.unwrap();
        assert_eq!(out.preedit, keys, "digit sequence stayed literal: {keys}");
        let target_cursor = if right { pos } else { pos + 1 };
        while out.cursor_utf16 as usize > target_cursor {
            out = e.key(Key::new(KeyKind::Left)).unwrap();
        }
        let mut out = e.key(Key::new(KeyKind::Down)).unwrap();
        while !out.candidates.iter().any(|w| w == sym) {
            assert!((out.first as usize + out.candidates.len()) < out.total as usize, "{keys} missing {sym}");
            out = e.key(Key::new(KeyKind::Space)).unwrap();
        }
        let raw_pos = out.candidates.iter().position(|w| w == raw).unwrap();
        let sym_pos = out.candidates.iter().position(|w| w == sym).unwrap();
        assert_eq!(sym_pos, raw_pos + 2, "{keys} order around {raw}/{sym}: {:?}", out.candidates);
        let chosen = e.pick(sym_pos).unwrap().unwrap().preedit;
        let expected: String = keys.chars().enumerate().map(|(i, ch)| if i == pos { sym.chars().next().unwrap() } else { ch }).collect();
        assert_eq!(chosen, expected, "right={right} prediction={prediction} keys={keys}");
    }

    // Up-cycling on a materialized digit steps 1 -> １ -> ㄅ without moving the cursor.
    if !prediction {
        e.reset(ResetMode::Discard);
        for ch in "12".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
        e.key(Key::new(KeyKind::Home)).unwrap();
        let first_cycle = e.cycle_windows_candidate().unwrap();
        assert_eq!((first_cycle.preedit.as_str(), first_cycle.cursor_utf16), ("１2", 0));
        let second_cycle = e.cycle_windows_candidate().unwrap();
        assert_eq!((second_cycle.preedit.as_str(), second_cycle.cursor_utf16), ("ㄅ2", 0));
    }

    // 1 + Space, 1 + Enter and 184 keep their existing upstream-English behavior.
    e.reset(ResetMode::Discard);
    e.key(Key::ch('1', 0)).unwrap();
    assert_eq!(e.key(Key::new(KeyKind::Space)).unwrap().preedit, "1 ");
    e.reset(ResetMode::Discard);
    e.key(Key::ch('1', 0)).unwrap();
    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "1");
    e.reset(ResetMode::Discard);
    for ch in "184".chars() { e.key(Key::ch(ch, 0)).unwrap(); }
    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "爸");
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 runs it after the build"]
fn upstream_english_digits_left_anchor_prediction_off() {
    check_upstream_english_digit_candidates(false, false);
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 runs it after the build"]
fn upstream_english_digits_left_anchor_prediction_on() {
    check_upstream_english_digit_candidates(false, true);
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 runs it after the build"]
fn upstream_english_digits_right_anchor_prediction_off() {
    check_upstream_english_digit_candidates(true, false);
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 runs it after the build"]
fn upstream_english_digits_right_anchor_prediction_on() {
    check_upstream_english_digit_candidates(true, true);
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 and the release job run it after the build"]
fn fast_typing_digits_recover_reordered_syllables_in_upstream_english_mode() {
    let data = test_data_root();
    let mut e = Engine::new_with_personal(&data, Layout::Standard, None, shanjie_core::engine::PACK_ALL).unwrap();
    e.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
    e.set_profile(shanjie_core::lm::Profile::Chat).unwrap();
    e.set_prediction(true).unwrap();
    e.set_windows_input_options(1 << 21);
    e.set_upstream_english(true, true, true, true).unwrap();
    e.set_mixed_input(false);

    for (keys, want) in [
        ("9x6", "來"),
        ("8d ", "咖"),
        ("8e ", "嘎"),
        ("8w ", "他"),
        ("9w4", "太"),
    ] {
        e.reset(shanjie_core::engine::ResetMode::Discard);
        let mut preedit = String::new();
        for ch in keys.chars() {
            let out = if ch == ' ' { e.key(Key::new(KeyKind::Space)).unwrap() } else { e.key(Key::ch(ch, 0)).unwrap() };
            preedit = out.preedit;
        }
        assert_eq!(preedit, want, "keys={keys}");
    }
    // Upstream PR #80 (english.tsv) reads context-free reversed "o1 " as English "o1"
    // at the closing key (Revert::Auto) with Esc restoring "杯"; with auto-English off it stays "杯".
    e.reset(shanjie_core::engine::ResetMode::Discard);
    e.key(Key::ch('o', 0)).unwrap();
    e.key(Key::ch('1', 0)).unwrap();
    assert_eq!(e.key(Key::new(KeyKind::Space)).unwrap().preedit, "o1", "keys=o1  (auto-English on)");
    assert_eq!(e.key(Key::new(KeyKind::Esc)).unwrap().preedit, "杯", "Esc restores o1  to 杯");
    e.set_english_auto(false).unwrap();
    e.reset(shanjie_core::engine::ResetMode::Discard);
    e.key(Key::ch('o', 0)).unwrap();
    e.key(Key::ch('1', 0)).unwrap();
    assert_eq!(e.key(Key::new(KeyKind::Space)).unwrap().preedit, "杯", "keys=o1  (auto-English off)");
    e.set_english_auto(true).unwrap();

    // 連續快打整句測試：倒序按鍵流是否能正確辨識為中文，而非退化為英數字串
    e.reset(shanjie_core::engine::ResetMode::Discard);
    let mut sentence_preedit = String::new();
    let sentence_keys = "g4z.3vm ul49x6o1 8d zo wu6gp6";
    for ch in sentence_keys.chars() {
        let out = if ch == ' ' { e.key(Key::new(KeyKind::Space)).unwrap() } else { e.key(Key::ch(ch, 0)).unwrap() };
        sentence_preedit = out.preedit;
    }
    assert_eq!(sentence_preedit, "是否需要來杯咖啡提神", "fast typing whole sentence");

    // A stored guard setting must not change digit candidates while mixing is off.
    e.set_prediction(false).unwrap();
    for (upstream, guard) in [(false, false), (false, true), (true, false), (true, true)] {
        e.reset(shanjie_core::engine::ResetMode::Discard);
        e.set_upstream_english(upstream, true, true, guard).unwrap();
        e.set_mixed_input(false);
        e.insert_windows_literal("823").unwrap();
        let out = e.key(Key::new(KeyKind::Down)).unwrap();
        assert_eq!(out.candidates.iter().any(|word| word == "打"), upstream && guard,
            "upstream={upstream} guard={guard}: {:?}", out.candidates);
    }
    e.reset(shanjie_core::engine::ResetMode::Discard);
    e.set_upstream_english(false, true, true, false).unwrap();
    e.set_mixed_input(true);
    e.insert_windows_literal("823").unwrap();
    assert!(e.key(Key::new(KeyKind::Down)).unwrap().candidates.iter().any(|word| word == "打"));

    e.reset(shanjie_core::engine::ResetMode::Discard);
    e.set_mixed_input(false);
    e.set_upstream_english(true, true, true, true).unwrap();
    for digits in ["1234567890", "3.14", "2026/11/08", "2026-11-08"] {
        let commits = [false, true].map(|guard| {
            e.reset(shanjie_core::engine::ResetMode::Discard);
            e.set_upstream_english(true, true, true, guard).unwrap();
            for ch in digits.chars() { e.key(Key::ch(ch, 0)).unwrap(); }
            e.key(Key::new(KeyKind::Enter)).unwrap().commit
        });
        assert_eq!(commits[1], commits[0], "digit scoring must stay consistent: {digits}");
    }
    e.reset(shanjie_core::engine::ResetMode::Discard);
    for ch in "RTX4090".chars() {
        let modifiers = if ch.is_ascii_uppercase() { MOD_SHIFT } else { 0 };
        e.key(Key::ch(ch, modifiers)).unwrap();
    }
    assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, "RTX4090");
}

#[test]
#[ignore = "Reads the built data and model in dist/data; scripts/verify.ps1 and the release job run it after the build"]
fn tone3_sandhi_and_auto_english_coexist_with_windows_modes() {
    let data = test_data_root();
    let model = data.join("models/builtin/bigram.winmap");
    let press = |e: &mut Engine, keys: &str| {
        let mut out = None;
        for ch in keys.chars() {
            let key = if ch == ' ' { Key::new(KeyKind::Space) } else { Key::ch(ch, 0) };
            out = Some(e.key_with_latin(key, ch.is_ascii_alphabetic().then_some(ch)).unwrap());
        }
        out.unwrap()
    };
    let all_candidates = |e: &mut Engine| {
        let mut out = e.key(Key::new(KeyKind::Down)).unwrap();
        let total = out.total as usize;
        let mut items = Vec::with_capacity(total);
        let mut last_page_len = out.candidates.len();
        while items.len() < total {
            last_page_len = out.candidates.len();
            for cand in &out.candidates {
                if items.len() < total { items.push(cand.clone()); }
            }
            if items.len() < total {
                out = e.key(Key::new(KeyKind::Space)).unwrap();
            }
        }
        (items, last_page_len)
    };

    for right in [false, true] {
        for mixed in [false, true] {
            let mut e = Engine::new_with_personal(&data, Layout::Standard, None, shanjie_core::engine::PACK_ALL).unwrap();
            e.load_lm(&model).unwrap();
            e.set_windows_input_options((1 << 21) | (1 << 23));
            e.set_candidate_anchor(right);
            e.set_mixed_input(mixed);
            e.set_upstream_english(!mixed, false, true, true).unwrap();
            assert!(e.tone3());
            assert!(e.auto_table_loaded(), "english.tsv must load through Windows resident cache");

            for (keys, want) in [
                ("ji6vu;3", "我想"),
                ("vul6ru,7", "小姐"),
                ("xu4c97", "厲害"),
                ("5 2l7", "知道"),
                ("bk4w/ w/ ", "熱騰騰"),
            ] {
                e.reset(ResetMode::Discard);
                let out = press(&mut e, keys);
                assert_eq!(out.preedit, want, "right={right} mixed={mixed} keys={keys}");
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, want);
            }

            // 506 and 107 stay literal digits in both the upstream digit layer and raw-key mixing.
            for digits in ["506", "107"] {
                e.reset(ResetMode::Discard);
                assert_eq!(press(&mut e, digits).preedit, digits, "right={right} mixed={mixed}");
                assert_eq!(e.key(Key::new(KeyKind::Enter)).unwrap().commit, digits);
            }

            // Turning tone3 off stops third-tone sandhi, colloquial neutral syllables, and `colloq` rows.
            e.set_tone3(false).unwrap();
            for (keys, blocked) in [("ji6vu;3", "我想"), ("xu4c97", "厲害"), ("bk4w/ w/ ", "熱騰騰")] {
                e.reset(ResetMode::Discard);
                assert_ne!(press(&mut e, keys).preedit, blocked, "tone3 off right={right} mixed={mixed} keys={keys}");
            }
            e.set_tone3(true).unwrap();
            e.reset(ResetMode::Discard);

            // Closing-key auto-English runs in upstream English mode (overwrite=0) and stays out of raw-key mixing.
            let speech = press(&mut e, "speech ");
            if !mixed {
                assert_eq!(speech.preedit, "speech", "right={right}");
                assert_eq!(speech.english_run_utf16_len, 0, "Space auto-English produces a finished token");
                let speech_snapshot = shanjie_shell::protocol::Snapshot {
                    preedit: speech.preedit.clone(),
                    english_run_utf16_start: speech.english_run_utf16_start,
                    english_run_utf16_len: speech.english_run_utf16_len,
                    ..Default::default()
                };
                assert_eq!(shanjie_shell::input::panel_view(speech_snapshot.clone(), false, true).english_run_utf16_len, 0);
                assert_eq!(shanjie_shell::input::panel_view(speech_snapshot, false, false).english_run_utf16_len, 0);
                let token_cands = e.key(Key::new(KeyKind::Down)).unwrap().candidates;
                assert_eq!(token_cands[0], "speech", "right={right} token_cands={token_cands:?}");
                assert!(token_cands.iter().any(|w| w == "SPEECH") && token_cands.len() >= 4, "right={right} token_cands={token_cands:?}");
                let picked_upper = token_cands.iter().position(|w| w == "SPEECH").unwrap();
                assert_eq!(e.pick(picked_upper).unwrap().unwrap().preedit, "SPEECH", "right={right}");
                let token_cands2 = e.key(Key::new(KeyKind::Down)).unwrap().candidates;
                let zh_idx = token_cands2.len() - 1;
                let picked_zh = e.pick(zh_idx).unwrap().unwrap();
                assert_eq!(picked_zh.preedit, token_cands2[zh_idx], "right={right} zh fallback");
                assert_ne!(picked_zh.preedit, "SPEECH", "right={right}");

                e.reset(ResetMode::Discard);
                assert_eq!(press(&mut e, "speech ").preedit, "speech", "right={right}");
                let undone = e.key(Key::new(KeyKind::Esc)).unwrap();
                assert!(!undone.preedit.is_empty() && undone.preedit != "speech", "Esc undoes Space auto-English");
                let (cands, last_page_len) = all_candidates(&mut e);
                assert!(cands.len() >= 2 && cands[cands.len() - 2..] == ["speech", "SPEECH"], "right={right} cands={cands:?}");
                let upper_idx = last_page_len - 1;
                assert_eq!(e.pick(upper_idx).unwrap().unwrap().preedit, "SPEECH", "right={right}");

                // Tone-key auto-English opens an English run; PR #121 english_hint controls only the panel hint
                // without altering the run underline or Esc replay.
                e.reset(ResetMode::Discard);
                let tone_run = press(&mut e, "ps4");
                assert_eq!(tone_run.preedit, "ps4", "right={right}");
                assert_eq!(tone_run.english_run_utf16_len, 3, "right={right}");
                let run_snapshot = shanjie_shell::protocol::Snapshot {
                    preedit: tone_run.preedit.clone(),
                    english_run_utf16_start: tone_run.english_run_utf16_start,
                    english_run_utf16_len: tone_run.english_run_utf16_len,
                    ..Default::default()
                };
                assert_eq!(shanjie_shell::input::panel_view(run_snapshot.clone(), false, true).english_run_utf16_len, 3);
                let hidden = shanjie_shell::input::panel_view(run_snapshot.clone(), false, false);
                assert!(hidden.preedit.is_empty() && hidden.english_run_utf16_len == 0);
                let underlined = shanjie_shell::input::panel_view(run_snapshot, true, false);
                assert!(underlined.preedit == "ps4" && underlined.english_run_utf16_len == 3);
                let replayed = e.key(Key::new(KeyKind::Esc)).unwrap();
                assert!(replayed.english_run_utf16_len == 0 && !replayed.preedit.is_empty() && replayed.preedit != "ps4", "right={right} replayed={}", replayed.preedit);
            } else {
                assert_eq!(speech.preedit, "speech ", "raw-key mixing keeps its own literal space");
            }
        }
    }
}

fn check_one_symbol_typo(layout: Layout, mixed: bool, right: bool) {
    let data = test_data_root();
    for profile in [Profile::Chat, Profile::Formal] {
        let mut engine = Engine::new_with_personal(&data, layout, None, 0).unwrap();
        engine.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
        engine.set_profile(profile).unwrap();
        engine.set_windows_input_options(1 << 23);
        engine.set_candidate_anchor(right);
        engine.set_upstream_english(!mixed, true, true, true).unwrap();
        engine.set_mixed_input(mixed);
        engine.set_fuzzy(32).unwrap();
        engine.set_learning(true);
        for action in 0..3 {
            let target = if action == 0 { "想" } else { "小" };
            let expected = format!("我{target}去");
            engine.set_left_context("測試");
            for syllable in ["ㄨㄛˇ", "ㄒㄧㄟˇ", "ㄑㄩˋ"] {
                for symbol in syllable.chars() {
                    let key = layout.key_of_tone(symbol).or_else(|| layout.key_of_symbol(symbol)).unwrap();
                    engine.key(Key::ch(key, 0)).unwrap();
                }
            }
            engine.key(Key::new(KeyKind::Home)).unwrap();
            engine.key(Key::new(KeyKind::Right)).unwrap();
            if !right { engine.key(Key::new(KeyKind::Right)).unwrap(); }
            let opened = engine.key(Key::new(KeyKind::Down)).unwrap();
            let selected = opened.candidates.iter().position(|word| word == target)
                .unwrap_or_else(|| panic!("eten={} mixed={mixed} right={right}: {:?}", layout == Layout::Eten, opened.candidates));
            if action == 2 {
                for _ in 0..selected { engine.key(Key::new(KeyKind::Right)).unwrap(); }
                engine.key(Key { modifiers: shanjie_core::engine::MOD_COMMAND, ..Key::new(KeyKind::Backspace) }).unwrap();
                assert!(engine.learner().records().iter().all(|record| record.word != target));
                engine.reset(ResetMode::Discard);
            } else {
                let picked = engine.pick(selected).unwrap().unwrap();
                assert_eq!(picked.preedit, expected, "mixed={mixed} right={right}");
                engine.key(Key::new(KeyKind::End)).unwrap();
                assert_eq!(engine.key(Key::new(KeyKind::Enter)).unwrap().commit, expected);
                if action == 1 {
                    let learned: Vec<_> = engine.learner().records().iter().map(|record| (&record.reading, &record.word)).collect();
                    assert!(engine.learner().records().iter().any(|record| record.word == target),
                        "mixed={mixed} right={right} target={target} learned={learned:?}");
                }
            }
            assert!(engine.learner().records().iter().all(|record| record.reading.iter().all(|reading| reading != "ㄒㄧㄟˇ")));
        }
        engine.set_fuzzy(0).unwrap();
    }
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_standard_upstream_english_left_anchor() {
    check_one_symbol_typo(Layout::Standard, false, false);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_standard_upstream_english_right_anchor() {
    check_one_symbol_typo(Layout::Standard, false, true);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_standard_raw_mixing_left_anchor() {
    check_one_symbol_typo(Layout::Standard, true, false);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_standard_raw_mixing_right_anchor() {
    check_one_symbol_typo(Layout::Standard, true, true);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_eten_upstream_english_left_anchor() {
    check_one_symbol_typo(Layout::Eten, false, false);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_eten_upstream_english_right_anchor() {
    check_one_symbol_typo(Layout::Eten, false, true);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_eten_raw_mixing_left_anchor() {
    check_one_symbol_typo(Layout::Eten, true, false);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn one_symbol_typo_eten_raw_mixing_right_anchor() {
    check_one_symbol_typo(Layout::Eten, true, true);
}

#[test]
#[ignore = "Reads the built data and model in dist/data"]
fn abbreviation_uses_r3_predictions_without_raw_key_mixing() {
    let data = test_data_root();
    for layout in [Layout::Standard, Layout::Eten] {
        let mut engine = Engine::new_with_personal(&data, layout, None,
            shanjie_core::engine::PACK_ACG | shanjie_core::engine::PACK_IT
                | shanjie_core::engine::PACK_MEME | shanjie_core::engine::PACK_BEAUTY).unwrap();
        engine.load_lm(&data.join("models/builtin/bigram.winmap")).unwrap();
        engine.set_prediction(true).unwrap();
        for mixed in [false, true] {
            engine.set_abbreviation(true).unwrap();
            engine.set_upstream_english(!mixed, false, true, true).unwrap();
            engine.set_mixed_input(mixed);
            for (symbols, expected) in [("ㄇㄊ", "明天"), ("ㄇㄅㄈ", "沒辦法"), ("ㄗㄨㄟㄐㄧㄣ", "最近")] {
                engine.reset(ResetMode::Discard);
                let mut snapshot = engine.set_prediction(true).unwrap();
                for symbol in symbols.chars() {
                    snapshot = engine.key(Key::ch(layout.key_of_symbol(symbol).unwrap(), 0)).unwrap();
                }
                assert_eq!(snapshot.candidates.first().map(String::as_str), Some(expected),
                    "eten={} mixed={mixed} symbols={symbols}", layout == Layout::Eten);
                let picked = engine.pick(0).unwrap().unwrap();
                assert_eq!(picked.preedit, expected);
                engine.key(Key::new(KeyKind::End)).unwrap();
                assert_eq!(engine.key(Key::new(KeyKind::Enter)).unwrap().commit, expected);
            }
            engine.set_abbreviation(false).unwrap();
            engine.set_mixed_input(mixed);
        }
    }
}
