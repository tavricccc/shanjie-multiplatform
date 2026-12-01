use serde::{Deserialize, Serialize};

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    pub handled: bool,
    pub associated: bool,
    pub prediction: bool,
    pub reading_hint: bool,
    #[serde(default)]
    pub phonetic_pending: bool,
    pub commit: String,
    pub preedit: String,
    pub cursor: u32,
    /// One editable word in the composed sentence, measured in UTF-16 units.
    #[serde(default)]
    pub active_segment: Option<[u32; 2]>,
    #[serde(default)]
    pub english_run_utf16_start: u32,
    #[serde(default)]
    pub english_run_utf16_len: u32,
    pub columns: u32,
    pub first: u32,
    pub total: u32,
    pub selected: Option<usize>,
    pub candidates: Vec<String>,
    /// The core is reranking this output in the background; `Op::Rerank` applies the result once it is ready.
    #[serde(default)]
    pub rerank: bool,
    /// A prediction row is being computed for the current composition.
    #[serde(default)]
    pub prediction_pending: bool,
    /// Last learning-file rewrite failed; input itself remains usable.
    #[serde(default)]
    pub learning_unavailable: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Failure {
    Busy,
    Disconnected,
    Timeout,
    Ambiguous,
    Failed,
}
/// Everything an engine is built with. Fields added later default to upstream's defaults, so an older
/// sender still gets a working engine.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub model: String,
    pub layout: u32,
    pub ranking: u32,
    pub right: bool,
    pub learning: bool,
    pub dictionary: String,
    pub prediction: bool,
    #[serde(default = "on")]
    pub acg: bool,
    #[serde(default = "on")]
    pub it: bool,
    #[serde(default = "on")]
    pub beauty: bool,
    #[serde(default = "on")]
    pub meme: bool,
    /// 語意校正, used when the model has a small model beside it.
    #[serde(default = "on")]
    pub rerank: bool,
    /// shanjie_engine_set_rerank_level: 0 conservative, 1 standard, 2 aggressive.
    #[serde(default = "standard")]
    pub rerank_level: u32,
    /// shanjie_engine_set_fuzzy bits: the four sound pairs, adjacent keys, then a one-symbol typo.
    #[serde(default)]
    pub fuzzy: u32,
    #[serde(default)]
    pub abbreviation: bool,
    /// shanjie_engine_set_tone3: third-tone sandhi, default on as upstream.
    #[serde(default = "on")]
    pub tone3: bool,
    #[serde(default)]
    pub quotes: bool,
}
fn on() -> bool { true }
fn standard() -> u32 { 1 }
pub const PACK_ACG: u32 = 1;
pub const PACK_QUOTES: u32 = 2;
pub const PACK_IT: u32 = 4;
pub const PACK_MEME: u32 = 8;
pub const PACK_BEAUTY: u32 = 16;
impl Default for Config {
    /// The built-in model with upstream's defaults, Standard layout, chat profile.
    fn default() -> Self {
        Self {
            model: String::new(),
            layout: 0,
            ranking: 0,
            right: true,
            learning: false,
            dictionary: "dictionary.tsv".into(),
            prediction: true,
            acg: true,
            it: true,
            beauty: true,
            meme: true,
            rerank: true,
            rerank_level: standard(),
            fuzzy: 0,
            abbreviation: false,
            tone3: true,
            quotes: false,
        }
    }
}
impl Config {
    pub fn packs(&self) -> u32 {
        (if self.acg { PACK_ACG } else { 0 }) | (if self.quotes { PACK_QUOTES } else { 0 }) | (if self.it { PACK_IT } else { 0 }) | (if self.meme { PACK_MEME } else { 0 }) | (if self.beauty { PACK_BEAUTY } else { 0 })
    }
    /// The engine settings of a profile; the platform decides the layout from its keyboard choice.
    pub fn from_profile(p: &crate::profile::Document, layout: u32) -> Self {
        Self {
            model: p.model_id(),
            layout,
            ranking: p.ranking(None),
            right: p.get("candidates", "anchor", "right") == "right",
            learning: p.flag("input", "learning", true),
            dictionary: p.get("input", "dictionary", "dictionary.tsv").to_owned(),
            prediction: p.flag("engine", "prediction", true) || p.abbreviation(),
            acg: p.flag("engine", "acg_pack", true),
            it: p.flag("engine", "it_pack", true),
            beauty: p.flag("engine", "beauty_pack", true),
            meme: p.flag("engine", "meme_pack", true),
            rerank: p.flag("engine", "rerank", true),
            rerank_level: crate::profile::RERANK_LEVELS.iter().position(|l| *l == p.get("engine", "rerank_level", "standard")).unwrap_or(1) as u32,
            fuzzy: if p.number("input", "keyboard", 0) < 3 { p.fuzzy() } else { p.fuzzy() & 31 },
            abbreviation: p.abbreviation(),
            tone3: p.flag("engine", "tone3_sandhi", true),
            quotes: p.flag("engine", "quote_pack", false),
        }
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Op {
    Key {
        kind: u32,
        ch: u32,
        modifiers: u32,
        latin: Option<char>,
    },
    Reset(bool),
    /// A mode switch caused by tapping Shift, ordered with the composition's input.
    ShiftMode { to_english: bool },
    Pick(u32),
    Associate(String),
    Reading,
    Prediction(bool),
    /// Per-engine prediction worker opt-in. Older callers keep synchronous prediction.
    PredictionAsync(bool),
    /// Window in the requesting process, for a registered prediction-completion message.
    PredictionNotify(u64),
    Demote(bool),
    Punctuation(String),
    Cycle,
    /// Page Up／Page Down in an open candidate window: whole pages, cycling at the ends when `wrap`.
    Page { forward: bool, wrap: bool },
    Space,
    Context(String),
    /// Per-document privacy gate. The user's learning preference remains unchanged.
    Privacy(bool),
    Options(u32),
    HalfPunct(u32),
    Mixed(bool),
    Tolerance(bool),
    MixedEnglishWriting(bool),
    English(u32),
    /// Applies the rerank of the last output, waiting for it if it is still running. The shell sends it only once the
    /// core says the job is done, so replaying it after a restart gives what was shown.
    Rerank,
    /// Applies a completed prediction result, guarded by the core's prediction generation.
    PredictionApply,
}

#[cfg(test)]
mod pack_tests {
    use super::*;

    #[test]
    fn learning_health_is_backwards_compatible_and_crosses_json_without_text_changes() {
        let state=Snapshot{learning_unavailable:true,commit:"隔離測試".into(),..Snapshot::default()};
        let mut value=serde_json::to_value(&state).unwrap();
        assert!(serde_json::from_value::<Snapshot>(value.clone()).unwrap().learning_unavailable);
        value.as_object_mut().unwrap().remove("learning_unavailable");
        let old=serde_json::from_value::<Snapshot>(value).unwrap();
        assert!(!old.learning_unavailable);assert_eq!(old.commit,state.commit);
        for allowed in [false,true] {
            assert!(serde_json::from_str::<Op>(&serde_json::to_string(&Op::Privacy(allowed)).unwrap()).unwrap()==Op::Privacy(allowed));
        }
        let state = Snapshot { prediction_pending: true, ..Snapshot::default() };
        let mut old = serde_json::to_value(&state).unwrap();
        assert!(serde_json::from_value::<Snapshot>(old.clone()).unwrap().prediction_pending);
        old.as_object_mut().unwrap().remove("prediction_pending");
        assert!(!serde_json::from_value::<Snapshot>(old).unwrap().prediction_pending);
        assert!(serde_json::from_str::<Op>(&serde_json::to_string(&Op::PredictionAsync(true)).unwrap()).unwrap() == Op::PredictionAsync(true));
    }

    #[test]
    fn added_packs_default_on_and_keep_personal_opt_outs() {
        for (key, bit) in [("beauty_pack", PACK_BEAUTY), ("meme_pack", PACK_MEME)] {
            let mut profile = crate::profile::Document::parse("[profile]\nschema=9\n").unwrap();
            assert_ne!(Config::from_profile(&profile, 0).packs() & bit, 0);
            profile.set("engine", key, 0);
            let config = Config::from_profile(&profile, 0);
            assert_eq!(config.packs() & bit, 0);
            assert_eq!(config.packs() & PACK_IT, PACK_IT);
            assert!(crate::profile::REBUILD.contains(&("engine", key)));
            let json = serde_json::to_string(&config).unwrap();
            assert_eq!(serde_json::from_str::<Config>(&json).unwrap().packs() & bit, 0);
            let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
            legacy.as_object_mut().unwrap().remove("meme");
            legacy.as_object_mut().unwrap().remove("beauty");
            assert_eq!(serde_json::from_value::<Config>(legacy).unwrap().packs() & (PACK_MEME | PACK_BEAUTY), PACK_MEME | PACK_BEAUTY);
            let preset = crate::profile::preset(&profile.content(), true).unwrap();
            assert!(!crate::profile::Document::parse(&preset).unwrap().flag("engine", key, true));
        }
    }

    #[test]
    fn tone3_config_defaults_on_and_preserves_opt_out() {
        let mut profile = crate::profile::Document::parse("[profile]\nschema=9\n").unwrap();
        assert!(Config::from_profile(&profile, 0).tone3);
        profile.set("engine", "tone3_sandhi", 0);
        let config = Config::from_profile(&profile, 0);
        assert!(!config.tone3);
        let json = serde_json::to_string(&config).unwrap();
        assert!(!serde_json::from_str::<Config>(&json).unwrap().tone3);
        let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
        legacy.as_object_mut().unwrap().remove("tone3");
        assert!(serde_json::from_value::<Config>(legacy).unwrap().tone3);
    }
    #[test]
    fn abbreviation_defaults_off_and_restores_the_stored_mixing_and_prediction() {
        let mut profile = crate::profile::Document::parse(
            "[profile]\nschema=9\n[engine]\nprediction=0\n[input]\nmixed_input=1\nupstream_english=1\n"
        ).unwrap();
        assert!(!Config::from_profile(&profile, 0).abbreviation);
        assert!(profile.raw_key_mixing());
        profile.set("engine", "abbreviation", 1);
        let active = Config::from_profile(&profile, 0);
        assert!(active.abbreviation && active.prediction);
        assert!(!profile.raw_key_mixing());
        assert!(profile.flag("input", "mixed_input", false));
        for keyboard in [3, 4] {
            profile.set("input", "keyboard", keyboard);
            assert!(!Config::from_profile(&profile, 0).abbreviation);
        }
        profile.set("input", "keyboard", 0);
        profile.set("input", "zhuyin_only", 1);
        assert!(!Config::from_profile(&profile, 0).abbreviation);
        profile.set("input", "zhuyin_only", 0);
        let exported = crate::profile::export_preset(&profile.content(), "縮寫").unwrap();
        let imported = crate::profile::import_preset("[profile]\nschema=9\n", &exported).unwrap();
        assert!(crate::profile::Document::parse(&imported).unwrap().abbreviation());
        profile.set("engine", "abbreviation", 0);
        let inactive = Config::from_profile(&profile, 0);
        assert!(!inactive.abbreviation && !inactive.prediction && profile.raw_key_mixing());
        let mut legacy = serde_json::to_value(active).unwrap();
        legacy.as_object_mut().unwrap().remove("abbreviation");
        assert!(!serde_json::from_value::<Config>(legacy).unwrap().abbreviation);
    }
}
