//! Browser WebAssembly bindings for `mongol-font-shaper` (`ShaperPool`, `ShapeLexicon`,
//! font inspection, smart profile matching, and per-word / per-engine convergence matrix).
//!
//! `mongol-font-shaper` 纯前端 WebAssembly 绑定层：管理有状态的 `ShaperPool`、字体结构体检、
//! 智能家族配置匹配与多字重主字重优选，以及逐词多引擎收敛对比与 `ShapeLexicon` 词形表命中分析。

use std::collections::{HashMap, HashSet};

use harfrust::Font;
use mongol_font_shaper::{
    font_bytes_fingerprint, format_positioned_unit, generate_draft_profile, inspect_font,
    DiagnosticIssue, Diagnostics, FontInspectionReport, FontProfile, LexiconMatchKind,
    ShapeLexicon, Shaper, ShaperPool, WordShape, WrittenUnit,
};
use read_fonts::tables::name::NameId;
use read_fonts::FontRef;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

/// Canonical sanity probe phrase used to verify whether a heuristic built-in `FontProfile`
/// binds cleanly without unmapped glyphs or joining breaks before committing to it.
const PROFILE_SANITY_PROBE: &str = "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ ᠰᠠᠶᠢᠨ ᠪᠠᠶᠢᠨ\u{180E}ᠠ";

/// Minimum mapped Hudum base letters (`U+1820..=U+1842`, out of 35) required to treat an
/// external font file as a Unicode Hudum Mongolian font.
const MIN_HUDUM_LETTER_COUNT: usize = 20;

/// Maximum font binary size accepted in WASM (48 MiB) to guard browser memory.
const MAX_FONT_BYTES: usize = 48 * 1024 * 1024;

const BUILTIN_UTN57_ID: &str = "builtin:utn57";
const BUILTIN_NOTO1X_ID: &str = "builtin:noto-1x";
const BUILTIN_MENK_PUA_ID: &str = "builtin:menk-pua";
const BUILTIN_ZCODE_ID: &str = "builtin:zcode";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineEncoding {
    Unicode,
    MenkPua,
    ZCode,
}

impl EngineEncoding {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Unicode => "unicode",
            Self::MenkPua => "menk-pua",
            Self::ZCode => "zcode",
        }
    }
}

struct ManagedEngine {
    id: String,
    label: String,
    family_name: String,
    subfamily_name: String,
    version_string: String,
    filename: String,
    fingerprint: String,
    face_index: u32,
    builtin: bool,
    encoding: EngineEncoding,
    profile_id: String,
    recommended_profile: String,
    family_group_key: String,
    primary_weight_rank: i32,
    probe_clean: bool,
    bound_rule_count: usize,
    num_glyphs: u32,
    named_glyph_count: usize,
    outline_format: String,
    layout_tables: Vec<String>,
    css_font_family: String,
    enabled: bool,
    font_bytes: Option<Vec<u8>>,
    cached_profile: Option<FontProfile>,
    shaper: Shaper,
}

impl ManagedEngine {
    fn summary(&self) -> EngineSummary {
        EngineSummary {
            id: self.id.clone(),
            label: self.label.clone(),
            family_name: self.family_name.clone(),
            subfamily_name: self.subfamily_name.clone(),
            version_string: self.version_string.clone(),
            filename: self.filename.clone(),
            fingerprint: self.fingerprint.clone(),
            face_index: self.face_index,
            builtin: self.builtin,
            encoding: self.encoding.as_str().to_owned(),
            profile_id: self.profile_id.clone(),
            recommended_profile: self.recommended_profile.clone(),
            family_group_key: self.family_group_key.clone(),
            primary_weight_rank: self.primary_weight_rank,
            probe_clean: self.probe_clean,
            bound_rule_count: self.bound_rule_count,
            num_glyphs: self.num_glyphs,
            named_glyph_count: self.named_glyph_count,
            outline_format: self.outline_format.clone(),
            layout_tables: self.layout_tables.clone(),
            css_font_family: self.css_font_family.clone(),
            enabled: self.enabled,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineSummary {
    pub id: String,
    pub label: String,
    pub family_name: String,
    pub subfamily_name: String,
    pub version_string: String,
    pub filename: String,
    pub fingerprint: String,
    pub face_index: u32,
    pub builtin: bool,
    pub encoding: String,
    pub profile_id: String,
    pub recommended_profile: String,
    pub family_group_key: String,
    pub primary_weight_rank: i32,
    pub probe_clean: bool,
    pub bound_rule_count: usize,
    pub num_glyphs: u32,
    pub named_glyph_count: usize,
    pub outline_format: String,
    pub layout_tables: Vec<String>,
    pub css_font_family: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportFontResult {
    pub status: String,
    pub reason_code: String,
    pub filename: String,
    pub message_zh: String,
    pub message_en: String,
    pub engine: Option<EngineSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LexiconStats {
    pub word_count: usize,
    pub particle_count: usize,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PassageSegment {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normalized: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word_index: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CodepointBadge {
    pub ch: String,
    pub codepoint: u32,
    pub hex: String,
    pub tag: Option<String>,
    pub category: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlternativeShapeInfo {
    pub units: Vec<String>,
    pub units_str: String,
    pub positioned_str: String,
    pub normalized: String,
    pub lexicon_match: String,
    pub supporting_engines: Vec<String>,
    pub pruned_by_lexicon: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct LexiconEffectInfo {
    pub affected: bool,
    pub changed_primary: bool,
    pub pruned_alts: bool,
    pub with_lexicon_units_str: String,
    pub with_lexicon_normalized: String,
    pub with_lexicon_alt_count: usize,
    pub without_lexicon_units_str: String,
    pub without_lexicon_normalized: String,
    pub without_lexicon_alt_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineDiagSummary {
    pub is_clean: bool,
    pub total_defects: usize,
    pub notdef_count: usize,
    pub invalid_glyph_count: usize,
    pub unmapped_glyph_count: usize,
    pub chain_break_count: usize,
    pub normalization_error_count: usize,
    pub tags: Vec<String>,
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineWordRow {
    pub engine_id: String,
    pub label: String,
    pub builtin: bool,
    pub encoding: String,
    pub profile_id: String,
    pub css_font_family: String,
    pub applicable: bool,
    pub preview_text: String,
    pub preview_uses_normalized: bool,
    pub normalized: String,
    pub units: Vec<String>,
    pub units_str: String,
    pub positioned_str: String,
    pub matches_primary: bool,
    pub matches_alt_index: Option<usize>,
    pub diagnostics: EngineDiagSummary,
}

#[derive(Clone, Debug, Serialize)]
pub struct WordAnalysis {
    pub word_index: usize,
    pub char_start: usize,
    pub char_end: usize,
    pub raw_text: String,
    pub encoding: String,
    pub codepoints: Vec<CodepointBadge>,
    pub normalized: String,
    pub units: Vec<String>,
    pub units_str: String,
    pub positioned: Vec<String>,
    pub positioned_str: String,
    pub lexicon_match: String,
    pub supporting_engines: Vec<String>,
    pub alternatives: Vec<AlternativeShapeInfo>,
    pub lexicon_pruned_alternatives: Vec<AlternativeShapeInfo>,
    pub lexicon_effect: LexiconEffectInfo,
    pub engine_rows: Vec<EngineWordRow>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PoolAnalysisResponse {
    pub input_char_count: usize,
    pub active_engine_count: usize,
    pub lexicon_enabled: bool,
    pub normalized: String,
    pub units_str: String,
    pub positioned_str: String,
    pub total_units: usize,
    pub word_count: usize,
    pub ambiguous_word_count: usize,
    pub lexicon_affected_word_count: usize,
    pub diagnostics: EngineDiagSummary,
    pub segments: Vec<PassageSegment>,
    pub words: Vec<WordAnalysis>,
}

#[derive(Clone, Debug, Default)]
struct ExtractedFontNames {
    family: String,
    subfamily: String,
    full_name: String,
    version: String,
    postscript: String,
}

#[derive(Deserialize)]
struct BatchPolicyRequest {
    ids: Vec<String>,
}

#[wasm_bindgen]
pub struct WasmWorkbench {
    engines: Vec<ManagedEngine>,
    use_lexicon: bool,
    noto_1x_fingerprint: String,
    pool_with_lex: ShaperPool,
    pool_no_lex: ShaperPool,
    pools_dirty: bool,
}

#[wasm_bindgen]
impl WasmWorkbench {
    /// Initialize the workbench with the 4 out-of-the-box built-in engines:
    /// `utn57`, `noto-1x` (backed by bundled SIL OFL-1.1 Noto Sans Mongolian v1.04),
    /// `menk-pua`, and `zcode`.
    #[wasm_bindgen(constructor)]
    pub fn new(noto_1x_bytes: &[u8]) -> Result<Self, JsValue> {
        let utn_shaper = Shaper::builtin_utn57();
        let noto_fp = font_bytes_fingerprint(noto_1x_bytes);
        let noto_report = inspect_font(noto_1x_bytes, 0)
            .map_err(|e| JsValue::from_str(&format!("failed to inspect bundled Noto 1.x: {e}")))?;
        let noto_profile = FontProfile::builtin_noto_1x();
        let noto_shaper = Shaper::from_bytes(noto_1x_bytes.to_vec(), 0, &noto_profile)
            .map_err(|e| JsValue::from_str(&format!("failed to build Noto 1.x shaper: {e}")))?;
        let menk_pua_shaper = Shaper::builtin_menk_pua();
        let zcode_shaper = Shaper::builtin_zcode();

        let engines = vec![
            ManagedEngine {
                id: BUILTIN_UTN57_ID.to_owned(),
                label: "UTN #57 Reference (hudum.otf)".to_owned(),
                family_name: "Hudum (UTN #57)".to_owned(),
                subfamily_name: "Regular".to_owned(),
                version_string: "mongfontbuilder 0.15.4".to_owned(),
                filename: "builtin:hudum.otf".to_owned(),
                fingerprint: "d8b162c78952816a".to_owned(),
                face_index: 0,
                builtin: true,
                encoding: EngineEncoding::Unicode,
                profile_id: "utn57".to_owned(),
                recommended_profile: "utn57".to_owned(),
                family_group_key: "utn57".to_owned(),
                primary_weight_rank: 100,
                probe_clean: true,
                bound_rule_count: utn_shaper.bound_rule_count(),
                num_glyphs: 976,
                named_glyph_count: 976,
                outline_format: "none (display @font-face: Hudum)".to_owned(),
                layout_tables: vec!["GSUB".to_owned(), "GDEF".to_owned(), "cmap".to_owned()],
                css_font_family: "Hudum".to_owned(),
                enabled: true,
                font_bytes: None,
                cached_profile: None,
                shaper: utn_shaper,
            },
            ManagedEngine {
                id: BUILTIN_NOTO1X_ID.to_owned(),
                label: "Noto Sans Mongolian 1.04".to_owned(),
                family_name: "Noto Sans Mongolian".to_owned(),
                subfamily_name: "Regular".to_owned(),
                version_string: "Version 1.04 uh".to_owned(),
                filename: "NotoSansMongolian-v1.04.ttf".to_owned(),
                fingerprint: noto_fp.clone(),
                face_index: 0,
                builtin: true,
                encoding: EngineEncoding::Unicode,
                profile_id: "noto-1x".to_owned(),
                recommended_profile: "noto-1x".to_owned(),
                family_group_key: "noto-1x".to_owned(),
                primary_weight_rank: 100,
                probe_clean: true,
                bound_rule_count: noto_shaper.bound_rule_count(),
                num_glyphs: noto_report.num_glyphs,
                named_glyph_count: noto_report.named_glyph_count,
                outline_format: noto_report.outline_format,
                layout_tables: noto_report.layout_tables,
                css_font_family: "NotoSansMongolian1x".to_owned(),
                enabled: true,
                font_bytes: None,
                cached_profile: Some(noto_profile),
                shaper: noto_shaper,
            },
            ManagedEngine {
                id: BUILTIN_MENK_PUA_ID.to_owned(),
                label: "Menksoft PUA (U+E234..E34F)".to_owned(),
                family_name: "Menksoft PUA".to_owned(),
                subfamily_name: "Built-in".to_owned(),
                version_string: "Zero-font table".to_owned(),
                filename: "builtin:menk-pua".to_owned(),
                fingerprint: "builtin:menk-pua".to_owned(),
                face_index: 0,
                builtin: true,
                encoding: EngineEncoding::MenkPua,
                profile_id: "menk-pua".to_owned(),
                recommended_profile: "menk-pua".to_owned(),
                family_group_key: "menk-pua".to_owned(),
                primary_weight_rank: 100,
                probe_clean: true,
                bound_rule_count: menk_pua_shaper.bound_rule_count(),
                num_glyphs: 284,
                named_glyph_count: 284,
                outline_format: "code-table".to_owned(),
                layout_tables: vec!["PUA".to_owned()],
                css_font_family: "Hudum".to_owned(),
                enabled: true,
                font_bytes: None,
                cached_profile: None,
                shaper: menk_pua_shaper,
            },
            ManagedEngine {
                id: BUILTIN_ZCODE_ID.to_owned(),
                label: "ZCode / Z52 (U+1865..18AA)".to_owned(),
                family_name: "ZCode / Z52".to_owned(),
                subfamily_name: "Built-in".to_owned(),
                version_string: "Zero-font table".to_owned(),
                filename: "builtin:zcode".to_owned(),
                fingerprint: "builtin:zcode".to_owned(),
                face_index: 0,
                builtin: true,
                encoding: EngineEncoding::ZCode,
                profile_id: "zcode".to_owned(),
                recommended_profile: "zcode".to_owned(),
                family_group_key: "zcode".to_owned(),
                primary_weight_rank: 100,
                probe_clean: true,
                bound_rule_count: zcode_shaper.bound_rule_count(),
                num_glyphs: 73,
                named_glyph_count: 73,
                outline_format: "code-table".to_owned(),
                layout_tables: vec!["Z52".to_owned()],
                css_font_family: "Hudum".to_owned(),
                enabled: true,
                font_bytes: None,
                cached_profile: None,
                shaper: zcode_shaper,
            },
        ];

        let mut wb = Self {
            engines,
            use_lexicon: true,
            noto_1x_fingerprint: noto_fp,
            pool_with_lex: ShaperPool::new(),
            pool_no_lex: ShaperPool::new().without_lexicon(),
            pools_dirty: true,
        };
        wb.ensure_pools();
        Ok(wb)
    }

    /// Crate version string.
    pub fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }

    /// Built-in `ShapeLexicon` statistics and current toggle state as JSON.
    pub fn lexicon_stats_json(&self) -> String {
        let lex = ShapeLexicon::builtin();
        let stats = LexiconStats {
            word_count: lex.word_count(),
            particle_count: lex.particle_count(),
            enabled: self.use_lexicon,
        };
        serde_json::to_string(&stats).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Enable or disable `ShapeLexicon` disambiguation on the active `ShaperPool`.
    pub fn set_use_lexicon(&mut self, enabled: bool) {
        self.use_lexicon = enabled;
    }

    /// Return all registered engines (built-in and user-imported) as a JSON array.
    pub fn list_engines_json(&self) -> String {
        let list: Vec<EngineSummary> = self.engines.iter().map(ManagedEngine::summary).collect();
        serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Toggle an engine ON or OFF in `ShaperPool` by its ID.
    pub fn set_engine_enabled(&mut self, id: &str, enabled: bool) -> Result<String, JsValue> {
        let entry = self
            .engines
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| JsValue::from_str(&format!("unknown engine id '{id}'")))?;
        if entry.enabled != enabled {
            entry.enabled = enabled;
            self.pools_dirty = true;
        }
        serde_json::to_string(&entry.summary()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Change an imported Unicode font's `FontProfile` (`menk-gb2010`, `delehi-gb2010`,
    /// `oyun-gb2010`, `baiti`, `noto-1x`, or `auto`) and recompile its `Shaper` in place.
    pub fn set_engine_profile(&mut self, id: &str, profile_id: &str) -> Result<String, JsValue> {
        let entry = self
            .engines
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| JsValue::from_str(&format!("unknown engine id '{id}'")))?;
        if entry.builtin {
            return Err(JsValue::from_str(
                "built-in engine profile cannot be reassigned / 内置引擎不可更改配置",
            ));
        }
        let bytes = entry
            .font_bytes
            .as_ref()
            .ok_or_else(|| JsValue::from_str("missing stored font bytes"))?;
        let (shaper, profile, effective_id, probe_clean) =
            compile_user_font_shaper(bytes, entry.face_index, profile_id)
                .map_err(|e| JsValue::from_str(&e))?;
        entry.bound_rule_count = shaper.bound_rule_count();
        entry.profile_id = effective_id;
        entry.probe_clean = probe_clean;
        entry.cached_profile = Some(profile);
        entry.shaper = shaper;
        if entry.enabled {
            self.pools_dirty = true;
        }
        serde_json::to_string(&entry.summary()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Remove a single user-imported font engine by ID.
    pub fn remove_engine(&mut self, id: &str) -> bool {
        let Some(pos) = self.engines.iter().position(|e| e.id == id && !e.builtin) else {
            return false;
        };
        let was_enabled = self.engines[pos].enabled;
        self.engines.remove(pos);
        if was_enabled {
            self.pools_dirty = true;
        }
        true
    }

    /// Remove all user-imported font engines, keeping the 4 built-in engines intact.
    pub fn clear_imported_engines(&mut self) {
        let before = self.engines.len();
        self.engines.retain(|e| e.builtin);
        if self.engines.len() != before {
            self.pools_dirty = true;
        }
    }

    /// Inspect, auto-classify, deduplicate, and register an external `.ttf`/`.otf`/`.ttc` font.
    ///
    /// Non-Unicode Hudum fonts (pure Menk PUA, pure ZCode/Z52, ZvvnMod PUA, Latin-mapped fonts,
    /// non-Mongolian fonts, or corrupted files) never crash or throw; they return a structured
    /// JSON `ImportFontResult` with `status = "skipped"` or `"duplicate"`.
    pub fn import_font(
        &mut self,
        filename: &str,
        font_bytes: &[u8],
        override_profile: Option<String>,
        override_enabled: Option<bool>,
    ) -> String {
        let res = self.import_font_inner(filename, font_bytes, override_profile, override_enabled);
        serde_json::to_string(&res).unwrap_or_else(|_| {
            r#"{"status":"error","reason_code":"serialize","filename":"","message_zh":"序列化失败","message_en":"Serialization error","engine":null}"#.to_owned()
        })
    }

    /// Apply smart multi-weight default-enable rules across a newly imported batch of font IDs:
    /// - Single-font import (`ids.len() == 1`): enabled ON by default;
    /// - Multi-font / folder batch (`ids.len() > 1`):
    ///   groups newly imported fonts by family/profile, preferring the White / Qagan / Regular
    ///   primary weight (`enabled = true`) and keeping sibling weights (`enabled = false`,
    ///   toggleable in 1 click). When a mixed folder includes both owner-reviewed built-in
    ///   family profiles and unreviewed `auto` draft fonts, reviewed families are enabled ON
    ///   by default while `auto` draft fonts remain listed and 1-click toggleable.
    pub fn apply_batch_enable_policy(&mut self, batch_json: &str) -> Result<String, JsValue> {
        let req: BatchPolicyRequest = serde_json::from_str(batch_json)
            .map_err(|e| JsValue::from_str(&format!("invalid batch JSON: {e}")))?;
        if req.ids.is_empty() {
            return Ok(self.list_engines_json());
        }

        let batch_set: HashSet<&str> = req.ids.iter().map(String::as_str).collect();

        if req.ids.len() == 1 {
            let only_id = &req.ids[0];
            if let Some(eng) = self
                .engines
                .iter_mut()
                .find(|e| &e.id == only_id && !e.builtin)
            {
                eng.enabled = true;
                self.pools_dirty = true;
            }
            return Ok(self.list_engines_json());
        }

        let batch_has_reviewed_family = self.engines.iter().any(|e| {
            batch_set.contains(e.id.as_str())
                && !e.builtin
                && e.profile_id != "auto"
                && e.profile_id != "noto-1x"
        });

        // Track which family groups ALREADY had an enabled engine prior to this batch.
        let mut pre_enabled_groups: HashSet<String> = self
            .engines
            .iter()
            .filter(|e| !batch_set.contains(e.id.as_str()) && e.enabled)
            .map(|e| e.family_group_key.clone())
            .collect();

        // Group batch engine indices by `family_group_key`.
        let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, eng) in self.engines.iter().enumerate() {
            if !eng.builtin && batch_set.contains(eng.id.as_str()) {
                groups
                    .entry(eng.family_group_key.clone())
                    .or_default()
                    .push(idx);
            }
        }

        for &idx in groups.values().flatten() {
            self.engines[idx].enabled = false;
        }

        for (group_key, mut indices) in groups {
            if pre_enabled_groups.contains(&group_key) {
                continue;
            }
            let sample_profile = self.engines[indices[0]].profile_id.as_str();
            if sample_profile == "auto" && batch_has_reviewed_family {
                continue;
            }

            indices.sort_by(|&a, &b| {
                let ea = &self.engines[a];
                let eb = &self.engines[b];
                eb.probe_clean
                    .cmp(&ea.probe_clean)
                    .then_with(|| eb.primary_weight_rank.cmp(&ea.primary_weight_rank))
                    .then_with(|| eb.bound_rule_count.cmp(&ea.bound_rule_count))
                    .then_with(|| ea.filename.cmp(&eb.filename))
            });

            if let Some(&winner_idx) = indices.first() {
                if sample_profile != "auto" || self.engines[winner_idx].probe_clean {
                    self.engines[winner_idx].enabled = true;
                    pre_enabled_groups.insert(group_key);
                }
            }
        }

        self.pools_dirty = true;
        Ok(self.list_engines_json())
    }

    /// Run `ShaperPool` convergence (both with and without `ShapeLexicon` for live diffing)
    /// plus per-word, per-engine matrix evaluation, returning a single JSON payload.
    pub fn analyze(&mut self, text: &str) -> Result<String, JsValue> {
        self.ensure_pools();

        let chars: Vec<char> = text.chars().collect();
        let active_engines: Vec<&ManagedEngine> =
            self.engines.iter().filter(|e| e.enabled).collect();

        let has_menk_pua = active_engines
            .iter()
            .any(|e| e.encoding == EngineEncoding::MenkPua);
        let has_zcode = active_engines
            .iter()
            .any(|e| e.encoding == EngineEncoding::ZCode);

        let active_pool = if self.use_lexicon {
            &self.pool_with_lex
        } else {
            &self.pool_no_lex
        };

        let all_out = active_pool
            .shape_all(text)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let units_str_out = active_pool
            .shape_units_str(text)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let words_with_lex = self
            .pool_with_lex
            .shape_words(text)
            .map_err(|e| JsValue::from_str(&e.to_string()))?
            .value;
        let words_no_lex = self
            .pool_no_lex
            .shape_words(text)
            .map_err(|e| JsValue::from_str(&e.to_string()))?
            .value;

        let active_words = if self.use_lexicon {
            &words_with_lex
        } else {
            &words_no_lex
        };

        // Index counterfactual words by exact `span` for O(1) lexicon diff lookup.
        let mut with_lex_by_span: HashMap<(usize, usize), &WordShape> =
            HashMap::with_capacity(words_with_lex.len());
        for w in &words_with_lex {
            with_lex_by_span.insert((w.span.start, w.span.end), w);
        }
        let mut no_lex_by_span: HashMap<(usize, usize), &WordShape> =
            HashMap::with_capacity(words_no_lex.len());
        for w in &words_no_lex {
            no_lex_by_span.insert((w.span.start, w.span.end), w);
        }

        let lexicon = ShapeLexicon::builtin();
        let utn_ref = mongol_font_shaper::utn57_shaper();

        // Build interleaved passthrough & word segments over `chars`.
        let mut segments: Vec<PassageSegment> = Vec::new();
        let mut cursor = 0usize;
        for (word_idx, w) in active_words.iter().enumerate() {
            if cursor < w.span.start {
                let raw_pass: String = chars[cursor..w.span.start].iter().collect();
                let norm_pass =
                    map_passthrough_chars(&chars[cursor..w.span.start], has_menk_pua, has_zcode);
                segments.push(PassageSegment {
                    kind: "passthrough".to_owned(),
                    text: Some(raw_pass),
                    normalized: Some(norm_pass),
                    word_index: None,
                });
            }
            segments.push(PassageSegment {
                kind: "word".to_owned(),
                text: None,
                normalized: None,
                word_index: Some(word_idx),
            });
            cursor = w.span.end;
        }
        if cursor < chars.len() {
            let raw_pass: String = chars[cursor..].iter().collect();
            let norm_pass = map_passthrough_chars(&chars[cursor..], has_menk_pua, has_zcode);
            segments.push(PassageSegment {
                kind: "passthrough".to_owned(),
                text: Some(raw_pass),
                normalized: Some(norm_pass),
                word_index: None,
            });
        }

        let mut total_units = 0usize;
        let mut ambiguous_word_count = 0usize;
        let mut lexicon_affected_word_count = 0usize;
        let mut word_analyses: Vec<WordAnalysis> = Vec::with_capacity(active_words.len());

        for (word_idx, w) in active_words.iter().enumerate() {
            total_units += w.units.len();
            if !w.alt_units.is_empty() {
                ambiguous_word_count += 1;
            }

            let word_chars = &chars[w.span.start..w.span.end];
            let raw_text: String = word_chars.iter().collect();
            let word_encoding = classify_word_encoding(word_chars, has_menk_pua, has_zcode);

            let codepoints: Vec<CodepointBadge> =
                word_chars.iter().copied().map(describe_codepoint).collect();

            let units: Vec<String> = w.units.iter().map(|u| u.as_str().to_owned()).collect();
            let units_str = units.join("+");
            let positioned: Vec<String> = w
                .positioned
                .iter()
                .map(|p| format_positioned_unit(p.unit, p.position))
                .collect();
            let positioned_str = positioned.join(" ");
            let lexicon_match = format_lexicon_match(lexicon.matches(&w.units));

            let span_key = (w.span.start, w.span.end);
            let w_with = with_lex_by_span.get(&span_key).copied().unwrap_or(w);
            let w_without = no_lex_by_span.get(&span_key).copied().unwrap_or(w);
            let changed_primary = w_with.units != w_without.units;
            let pruned_alts = w_with.alt_units.len() < w_without.alt_units.len();
            let affected = changed_primary || pruned_alts;
            if affected {
                lexicon_affected_word_count += 1;
            }

            let lexicon_effect = LexiconEffectInfo {
                affected,
                changed_primary,
                pruned_alts,
                with_lexicon_units_str: join_units(&w_with.units),
                with_lexicon_normalized: w_with.normalized.clone(),
                with_lexicon_alt_count: w_with.alt_units.len(),
                without_lexicon_units_str: join_units(&w_without.units),
                without_lexicon_normalized: w_without.normalized.clone(),
                without_lexicon_alt_count: w_without.alt_units.len(),
            };

            // Evaluate every active engine on this word for the Per-Engine Pool Matrix.
            let mut engine_rows: Vec<EngineWordRow> = Vec::with_capacity(active_engines.len());
            for eng in &active_engines {
                let applicable = eng.encoding == word_encoding;
                if !applicable {
                    engine_rows.push(EngineWordRow {
                        engine_id: eng.id.clone(),
                        label: eng.label.clone(),
                        builtin: eng.builtin,
                        encoding: eng.encoding.as_str().to_owned(),
                        profile_id: eng.profile_id.clone(),
                        css_font_family: eng.css_font_family.clone(),
                        applicable: false,
                        preview_text: String::new(),
                        preview_uses_normalized: false,
                        normalized: String::new(),
                        units: Vec::new(),
                        units_str: String::new(),
                        positioned_str: String::new(),
                        matches_primary: false,
                        matches_alt_index: None,
                        diagnostics: summarize_diagnostics(&Diagnostics::default()),
                    });
                    continue;
                }

                match eng.shaper.shape_all(&raw_text) {
                    Ok(shaped) => {
                        let e_units: Vec<String> = shaped
                            .value
                            .units
                            .iter()
                            .map(|u| u.as_str().to_owned())
                            .collect();
                        let e_units_str = e_units.join("+");
                        let e_pos_str = shaped
                            .value
                            .positioned
                            .iter()
                            .map(|p| format_positioned_unit(p.unit, p.position))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let matches_primary = shaped.value.units == w.units;
                        let matches_alt_index = if matches_primary {
                            None
                        } else {
                            w.alt_units.iter().position(|a| a == &shaped.value.units)
                        };
                        let preview_uses_normalized = eng.encoding != EngineEncoding::Unicode;
                        let preview_text = if preview_uses_normalized {
                            shaped.value.normalized.clone()
                        } else {
                            raw_text.clone()
                        };
                        engine_rows.push(EngineWordRow {
                            engine_id: eng.id.clone(),
                            label: eng.label.clone(),
                            builtin: eng.builtin,
                            encoding: eng.encoding.as_str().to_owned(),
                            profile_id: eng.profile_id.clone(),
                            css_font_family: eng.css_font_family.clone(),
                            applicable: true,
                            preview_text,
                            preview_uses_normalized,
                            normalized: shaped.value.normalized,
                            units: e_units,
                            units_str: e_units_str,
                            positioned_str: e_pos_str,
                            matches_primary,
                            matches_alt_index,
                            diagnostics: summarize_diagnostics(&shaped.diagnostics),
                        });
                    }
                    Err(err) => {
                        let mut fail_diag = summarize_diagnostics(&Diagnostics::default());
                        fail_diag.is_clean = false;
                        fail_diag.total_defects = 1;
                        fail_diag.tags.push("ShapeError".to_owned());
                        fail_diag.issues.push(err.to_string());
                        engine_rows.push(EngineWordRow {
                            engine_id: eng.id.clone(),
                            label: eng.label.clone(),
                            builtin: eng.builtin,
                            encoding: eng.encoding.as_str().to_owned(),
                            profile_id: eng.profile_id.clone(),
                            css_font_family: eng.css_font_family.clone(),
                            applicable: true,
                            preview_text: raw_text.clone(),
                            preview_uses_normalized: false,
                            normalized: String::new(),
                            units: Vec::new(),
                            units_str: String::new(),
                            positioned_str: String::new(),
                            matches_primary: false,
                            matches_alt_index: None,
                            diagnostics: fail_diag,
                        });
                    }
                }
            }

            let build_alt_info =
                |alt: &[WrittenUnit], pruned_by_lexicon: bool| -> AlternativeShapeInfo {
                    let alt_vec: Vec<String> = alt.iter().map(|u| u.as_str().to_owned()).collect();
                    let alt_str = alt_vec.join("+");
                    let supporting_engines = collect_supporting_engines(&engine_rows, &alt_str);
                    let best_row = pick_best_supporting_row(&engine_rows, &alt_str);
                    let alt_norm = best_row
                        .map(|r| r.normalized.clone())
                        .filter(|s| !s.is_empty())
                        .or_else(|| utn_ref.normalize_written_units(alt).ok())
                        .unwrap_or_else(|| alt_str.clone());
                    let alt_pos = best_row
                        .map(|r| r.positioned_str.clone())
                        .unwrap_or_default();
                    let alt_lex = format_lexicon_match(lexicon.matches(alt));
                    AlternativeShapeInfo {
                        units: alt_vec,
                        units_str: alt_str,
                        positioned_str: alt_pos,
                        normalized: alt_norm,
                        lexicon_match: alt_lex,
                        supporting_engines,
                        pruned_by_lexicon,
                    }
                };

            let supporting_engines = collect_supporting_engines(&engine_rows, &units_str);
            let alternatives: Vec<AlternativeShapeInfo> = w
                .alt_units
                .iter()
                .map(|alt| build_alt_info(alt, false))
                .collect();

            let mut lexicon_pruned_alternatives: Vec<AlternativeShapeInfo> = Vec::new();
            if self.use_lexicon {
                for cand_units in
                    std::iter::once(&w_without.units).chain(w_without.alt_units.iter())
                {
                    if cand_units != &w.units && !w.alt_units.iter().any(|a| a == cand_units) {
                        lexicon_pruned_alternatives.push(build_alt_info(cand_units, true));
                    }
                }
            }

            word_analyses.push(WordAnalysis {
                word_index: word_idx,
                char_start: w.span.start,
                char_end: w.span.end,
                raw_text,
                encoding: word_encoding.as_str().to_owned(),
                codepoints,
                normalized: w.normalized.clone(),
                units,
                units_str,
                positioned,
                positioned_str,
                lexicon_match,
                supporting_engines,
                alternatives,
                lexicon_pruned_alternatives,
                lexicon_effect,
                engine_rows,
            });
        }

        let positioned_str = all_out
            .value
            .positioned
            .iter()
            .map(|p| format_positioned_unit(p.unit, p.position))
            .collect::<Vec<_>>()
            .join(" ");

        let response = PoolAnalysisResponse {
            input_char_count: chars.len(),
            active_engine_count: active_engines.len(),
            lexicon_enabled: self.use_lexicon,
            normalized: all_out.value.normalized,
            units_str: units_str_out.value,
            positioned_str,
            total_units,
            word_count: word_analyses.len(),
            ambiguous_word_count,
            lexicon_affected_word_count,
            diagnostics: summarize_diagnostics(&all_out.diagnostics),
            segments,
            words: word_analyses,
        };

        serde_json::to_string(&response).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

impl WasmWorkbench {
    fn ensure_pools(&mut self) {
        if !self.pools_dirty {
            return;
        }
        self.pool_with_lex = self.build_shaper_pool(true);
        self.pool_no_lex = self.build_shaper_pool(false);
        self.pools_dirty = false;
    }

    fn build_shaper_pool(&self, with_lexicon: bool) -> ShaperPool {
        let mut pool = ShaperPool::new();
        if !with_lexicon {
            pool.disable_lexicon();
        }
        for eng in &self.engines {
            if !eng.enabled {
                continue;
            }
            match eng.encoding {
                EngineEncoding::MenkPua => pool.push_menk_pua(eng.id.clone()),
                EngineEncoding::ZCode => pool.push_zcode(eng.id.clone()),
                EngineEncoding::Unicode => {
                    if eng.id == BUILTIN_UTN57_ID {
                        pool.push_utn57(eng.id.clone());
                    } else if let (Some(font), Some(profile)) =
                        (eng.shaper.font(), eng.cached_profile.as_ref())
                    {
                        if let Ok(shaper) = Shaper::from_font(font.clone(), profile) {
                            pool.push(eng.id.clone(), shaper);
                        }
                    }
                }
            }
        }
        pool
    }

    fn import_font_inner(
        &mut self,
        filename: &str,
        font_bytes: &[u8],
        override_profile: Option<String>,
        override_enabled: Option<bool>,
    ) -> ImportFontResult {
        let clean_filename = sanitize_display_filename(filename);

        if font_bytes.is_empty() {
            return ImportFontResult {
                status: "skipped".to_owned(),
                reason_code: "empty_file".to_owned(),
                filename: clean_filename,
                message_zh: "已跳过空文件".to_owned(),
                message_en: "Skipped empty file".to_owned(),
                engine: None,
            };
        }
        if font_bytes.len() > MAX_FONT_BYTES {
            return ImportFontResult {
                status: "skipped".to_owned(),
                reason_code: "file_too_large".to_owned(),
                filename: clean_filename,
                message_zh: "已跳过超大字体文件（超过 48 MB 上限）".to_owned(),
                message_en: "Skipped oversized font file (> 48 MB)".to_owned(),
                engine: None,
            };
        }

        let fingerprint = font_bytes_fingerprint(font_bytes);
        if fingerprint == self.noto_1x_fingerprint || fingerprint == "d8b162c78952816a" {
            return ImportFontResult {
                status: "duplicate".to_owned(),
                reason_code: "builtin_duplicate".to_owned(),
                filename: clean_filename,
                message_zh: "已跳过：与内置开源参考字体相同".to_owned(),
                message_en: "Skipped: identical to built-in reference font".to_owned(),
                engine: None,
            };
        }

        // Select the best face index (supports `.ttc` font collections up to 16 faces).
        let Some((face_index, report)) = select_best_hudum_face(font_bytes) else {
            return ImportFontResult {
                status: "skipped".to_owned(),
                reason_code: "invalid_sfnt".to_owned(),
                filename: clean_filename,
                message_zh: "已跳过非有效 OpenType/TrueType 字体文件".to_owned(),
                message_en: "Skipped invalid OpenType/TrueType font file".to_owned(),
                engine: None,
            };
        };

        let engine_id = format!("font:{fingerprint}:{face_index}");
        if let Some(existing) = self.engines.iter().find(|e| e.id == engine_id) {
            return ImportFontResult {
                status: "duplicate".to_owned(),
                reason_code: "already_imported".to_owned(),
                filename: clean_filename,
                message_zh: format!("已跳过重复字体：{}", existing.label),
                message_en: format!("Skipped duplicate font: {}", existing.label),
                engine: Some(existing.summary()),
            };
        }

        let names = extract_font_names(font_bytes, face_index);

        // Non-Unicode Hudum font classification (zero panic, friendly bilingual toast).
        if report.hudum_letter_count < MIN_HUDUM_LETTER_COUNT {
            let (reason_code, msg_zh, msg_en) =
                classify_non_hudum_font(&report, &names, &clean_filename);
            return ImportFontResult {
                status: "skipped".to_owned(),
                reason_code,
                filename: clean_filename,
                message_zh: msg_zh,
                message_en: msg_en,
                engine: None,
            };
        }

        let (recommended_profile, precompiled) =
            detect_recommended_profile(font_bytes, face_index, &report, &names, &clean_filename);
        let requested_profile = override_profile
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&recommended_profile);

        let (shaper, compiled_profile, effective_profile, probe_clean) =
            if let Some((s, p, eff, clean)) =
                precompiled.filter(|(_, _, eff, _)| eff == requested_profile)
            {
                (s, p, eff, clean)
            } else {
                match compile_user_font_shaper(font_bytes, face_index, requested_profile) {
                    Ok(res) => res,
                    Err(_) => match compile_user_font_shaper(font_bytes, face_index, "auto") {
                        Ok(res) => res,
                        Err(err) => {
                            return ImportFontResult {
                                status: "error".to_owned(),
                                reason_code: "compile_failed".to_owned(),
                                filename: clean_filename,
                                message_zh: format!("字体规则编译失败：{err}"),
                                message_en: format!("Failed to compile font profile: {err}"),
                                engine: None,
                            };
                        }
                    },
                }
            };

        let display_label = build_display_label(&names, &report, &clean_filename);
        let family_name = if !names.family.is_empty() {
            clean_pua_display_str(&names.family, &display_label)
        } else {
            display_label.clone()
        };
        let subfamily_name = if !names.subfamily.is_empty() {
            names.subfamily.clone()
        } else {
            "Regular".to_owned()
        };
        let family_group_key =
            compute_family_group_key(&effective_profile, &names, &clean_filename, &report);
        let primary_weight_rank = compute_primary_weight_rank(&names, &clean_filename, &report);
        let css_font_family = format!("UserFont_{fingerprint}_{face_index}");
        let enabled = override_enabled.unwrap_or(true);

        let managed = ManagedEngine {
            id: engine_id,
            label: display_label,
            family_name,
            subfamily_name,
            version_string: names.version,
            filename: clean_filename.clone(),
            fingerprint,
            face_index,
            builtin: false,
            encoding: EngineEncoding::Unicode,
            profile_id: effective_profile.clone(),
            recommended_profile,
            family_group_key,
            primary_weight_rank,
            probe_clean,
            bound_rule_count: shaper.bound_rule_count(),
            num_glyphs: report.num_glyphs,
            named_glyph_count: report.named_glyph_count,
            outline_format: report.outline_format,
            layout_tables: report.layout_tables,
            css_font_family,
            enabled,
            font_bytes: Some(font_bytes.to_vec()),
            cached_profile: Some(compiled_profile),
            shaper,
        };

        if enabled {
            self.pools_dirty = true;
        }
        let summary = managed.summary();
        self.engines.push(managed);

        ImportFontResult {
            status: "imported".to_owned(),
            reason_code: "ok".to_owned(),
            filename: clean_filename,
            message_zh: format!(
                "已导入 {}（匹配配置：{}）",
                summary.label, effective_profile
            ),
            message_en: format!(
                "Imported {} (profile: {})",
                summary.label, effective_profile
            ),
            engine: Some(summary),
        }
    }
}

// ============================================================================
// Font Inspection, Auto-Profile Matching & Weight Ranking Helpers
// ============================================================================

fn sanitize_display_filename(filename: &str) -> String {
    let base = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    if base.is_empty() {
        "imported-font.ttf".to_owned()
    } else {
        base.chars().take(128).collect()
    }
}

fn select_best_hudum_face(font_bytes: &[u8]) -> Option<(u32, FontInspectionReport)> {
    let first = inspect_font(font_bytes, 0).ok()?;
    if first.hudum_letter_count >= MIN_HUDUM_LETTER_COUNT || !font_bytes.starts_with(b"ttcf") {
        return Some((0, first));
    }
    let mut best = (0u32, first);
    for idx in 1..16u32 {
        let Ok(rep) = inspect_font(font_bytes, idx) else {
            break;
        };
        if FontRef::from_index(font_bytes, idx).is_err() {
            break;
        }
        if rep.hudum_letter_count > best.1.hudum_letter_count {
            best = (idx, rep);
            if best.1.hudum_letter_count >= MIN_HUDUM_LETTER_COUNT {
                break;
            }
        }
    }
    Some(best)
}

fn extract_font_names(font_bytes: &[u8], face_index: u32) -> ExtractedFontNames {
    let Some(font) = Font::new(font_bytes.to_vec(), face_index) else {
        return ExtractedFontNames::default();
    };
    let names = font.names();
    let get = |id: NameId| -> String {
        names
            .get(id)
            .english_or_first()
            .map(|e| e.name().to_string().trim().to_owned())
            .unwrap_or_default()
    };

    let typo_family = get(NameId::TYPOGRAPHIC_FAMILY_NAME);
    let family = if !typo_family.is_empty() {
        typo_family
    } else {
        get(NameId::FAMILY_NAME)
    };
    let typo_sub = get(NameId::TYPOGRAPHIC_SUBFAMILY_NAME);
    let subfamily = if !typo_sub.is_empty() {
        typo_sub
    } else {
        get(NameId::SUBFAMILY_NAME)
    };

    ExtractedFontNames {
        family,
        subfamily,
        full_name: get(NameId::FULL_NAME),
        version: get(NameId::VERSION_STRING),
        postscript: get(NameId::POSTSCRIPT_NAME),
    }
}

fn classify_non_hudum_font(
    report: &FontInspectionReport,
    names: &ExtractedFontNames,
    filename: &str,
) -> (String, String, String) {
    let hay = format!(
        "{} {} {} {}",
        names.family, names.full_name, names.postscript, filename
    )
    .to_ascii_lowercase();

    if report.pua_range.as_deref() == Some("U+E234..U+E34F")
        || (report.pua_codepoint_count >= 200 && (hay.contains("menk") || hay.contains("fz")))
    {
        return (
            "menk_pua".to_owned(),
            "已跳过非 Unicode 胡都木字体：蒙科立私用区字体（私用区已由内置 menk-pua 引擎直接覆盖）"
                .to_owned(),
            "Skipped non-Unicode Hudum font: Menksoft PUA font (covered by built-in menk-pua engine)"
                .to_owned(),
        );
    }
    if report.extended_mongolian_count >= 45 || hay.contains("z52") || hay.contains("zcode") {
        return (
            "zcode_only".to_owned(),
            "已跳过非 Unicode 胡都木字体：纯 ZCode / Z52 编码字体（已由内置 zcode 引擎直接覆盖）"
                .to_owned(),
            "Skipped non-Unicode Hudum font: pure ZCode/Z52 font (covered by built-in zcode engine)"
                .to_owned(),
        );
    }
    if report.pua_codepoint_count > 0 {
        return (
            "pua_only".to_owned(),
            "已跳过非 Unicode 胡都木字体（仅含私用区 PUA 字形，无 U+1820..U+1842 胡都木字母映射）"
                .to_owned(),
            "Skipped non-Unicode Hudum font (PUA-encoded font with 0 Unicode Hudum letters)"
                .to_owned(),
        );
    }
    (
        "non_hudum".to_owned(),
        "已跳过非 Unicode 胡都木字体（无 U+1820..U+1842 胡都木字母映射，如拉丁转写字体或非蒙文字体）"
            .to_owned(),
        "Skipped non-Unicode Hudum font (0 U+1820..U+1842 Hudum letters, e.g. Latin-mapped or non-Mongolian font)"
            .to_owned(),
    )
}

fn is_menk_2010_code_filename(stem_low: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "mqg", "mnr", "mng", "mhr", "msn", "mth", "mtr", "mhw", "mbj", "mbd", "mam", "mld", "mlu",
        "mmb", "mmd", "mpb", "mqd", "mqi", "mqm", "msh", "mso", "mvr", "mvy", "mwj", "myn", "mgq",
        "mbn", "mer", "mhl",
    ];
    PREFIXES.iter().any(|p| stem_low.starts_with(p))
        || stem_low.contains("8101")
        || stem_low.contains("8102")
        || stem_low.contains("8103")
        || stem_low.contains("8f02")
}

type PrecompiledShaper = (Shaper, FontProfile, String, bool);

fn detect_recommended_profile(
    font_bytes: &[u8],
    face_index: u32,
    report: &FontInspectionReport,
    names: &ExtractedFontNames,
    filename: &str,
) -> (String, Option<PrecompiledShaper>) {
    let stem_low = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename)
        .to_ascii_lowercase();
    let hay = format!(
        "{} {} {} {} {}",
        names.family, names.full_name, names.postscript, report.font_name, stem_low
    )
    .to_ascii_lowercase();
    let ver = format!("{} {}", names.version, stem_low).to_ascii_lowercase();

    let candidate: Option<&str> = if hay.contains("baiti") || hay.contains("monbaiti") {
        Some("baiti")
    } else if hay.contains("noto") {
        let is_modern_noto = ver.contains("version 2.")
            || ver.contains("version 3.")
            || ver.contains("v2.")
            || ver.contains("v3.")
            || ver.contains("utn57");
        let is_v1_noto = ver.contains("version 1.")
            || ver.contains("v1.")
            || ver.contains("1.04")
            || ver.contains("1.0");
        if is_v1_noto && !is_modern_noto {
            Some("noto-1x")
        } else {
            None
        }
    } else if hay.contains("menk") || is_menk_2010_code_filename(&stem_low) {
        let is_2023_or_legacy = hay.contains("stdex")
            || hay.contains("2023")
            || hay.contains("menksoft")
            || ver.contains("2023")
            || ver.contains("version 2.")
            || ver.contains("v2.0")
            || ver.contains("2.01")
            || report.num_glyphs < 900;
        if is_2023_or_legacy {
            None
        } else {
            Some("menk-gb2010")
        }
    } else if hay.contains("delehi")
        || stem_low.starts_with("mngl")
        || hay.contains("mongolian white")
        || hay.contains("mongolianwhite")
        || hay.contains("mongolian art")
        || hay.contains("mongolianart")
        || hay.contains("mongolian dark")
        || hay.contains("mongoliandark")
        || hay.contains("mongolian title")
        || hay.contains("mongoliantitle")
        || hay.contains("mongolian writing")
        || hay.contains("mongolianwriting")
        || hay.contains("mongolian sonin")
        || hay.contains("mongoliansonin")
    {
        let is_2023 = hay.contains("2023")
            || hay.contains("chagantegshi")
            || hay.contains("tegshi")
            || ver.contains("delehi3")
            || ver.contains("3.0.0")
            || ver.contains("2023");
        if is_2023 {
            None
        } else {
            Some("delehi-gb2010")
        }
    } else if hay.contains("oyun") || stem_low.starts_with("ld-mong") {
        let is_v2_2023 = hay.contains("2023")
            || ver.contains("2023")
            || ver.contains("version 2.")
            || ver.contains("v2.")
            || ver.contains("2.00")
            || report.extended_mongolian_count >= 50;
        if is_v2_2023 {
            None
        } else {
            Some("oyun-gb2010")
        }
    } else {
        None
    };

    if let Some(cand_id) = candidate {
        if let Ok(compiled) = compile_user_font_shaper(font_bytes, face_index, cand_id) {
            if compiled.3 {
                return (cand_id.to_owned(), Some(compiled));
            }
        }
    }

    ("auto".to_owned(), None)
}

fn compile_user_font_shaper(
    font_bytes: &[u8],
    face_index: u32,
    profile_id: &str,
) -> Result<(Shaper, FontProfile, String, bool), String> {
    let (profile, effective_id) = if profile_id == "auto" {
        let draft = generate_draft_profile(font_bytes, face_index, Some("auto"))
            .map_err(|e| e.to_string())?;
        (draft, "auto".to_owned())
    } else if let Some(builtin) = FontProfile::builtin_by_id(profile_id) {
        if builtin.required_font_fingerprint.is_some() {
            return Err(
                "utn57 profile is strictly pinned to internal hudum.otf; use 'auto' for external UTN #57 fonts"
                    .to_owned(),
            );
        }
        (builtin, profile_id.to_owned())
    } else {
        return Err(format!("unknown profile '{profile_id}'"));
    };

    let shaper =
        Shaper::from_bytes(font_bytes.to_vec(), face_index, &profile).map_err(|e| e.to_string())?;
    if shaper.bound_rule_count() == 0 {
        return Err(format!(
            "profile '{effective_id}' bound 0 glyph rules on this font"
        ));
    }

    let probe_clean = shaper
        .shape_positioned(PROFILE_SANITY_PROBE)
        .is_ok_and(|out| out.diagnostics.is_clean());

    Ok((shaper, profile, effective_id, probe_clean))
}

fn clean_pua_display_str(raw: &str, fallback: &str) -> String {
    let filtered: String = raw
        .chars()
        .filter(|&c| !('\u{E000}'..='\u{F8FF}').contains(&c) && !c.is_control())
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        fallback.to_owned()
    } else {
        collapsed
    }
}

fn build_display_label(
    names: &ExtractedFontNames,
    report: &FontInspectionReport,
    filename: &str,
) -> String {
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    for candidate in [
        &names.full_name,
        &names.family,
        &names.postscript,
        &report.font_name,
    ] {
        let cleaned = clean_pua_display_str(candidate, "");
        if !cleaned.is_empty() && cleaned != "UnknownFont" {
            return cleaned;
        }
    }
    stem.to_owned()
}

fn compute_family_group_key(
    profile_id: &str,
    names: &ExtractedFontNames,
    filename: &str,
    report: &FontInspectionReport,
) -> String {
    if profile_id != "auto" {
        return profile_id.to_owned();
    }
    let hay = format!(
        "{} {} {} {} {}",
        names.family, names.full_name, names.postscript, report.font_name, filename
    )
    .to_ascii_lowercase();
    if hay.contains("menksoft") {
        "auto:menksoft-legacy".to_owned()
    } else if hay.contains("menk") {
        "auto:menk-2023".to_owned()
    } else if hay.contains("delehi") || hay.contains("mngl") || hay.contains("tegshi") {
        "auto:delehi-2023".to_owned()
    } else if hay.contains("oyun") {
        "auto:oyun-2023".to_owned()
    } else if hay.contains("noto") {
        "auto:noto-modern".to_owned()
    } else if hay.contains("abkai") {
        "auto:abkai".to_owned()
    } else if hay.contains("onon") {
        "auto:onon".to_owned()
    } else if hay.contains("draft") {
        "auto:draftnew".to_owned()
    } else if hay.contains("z52") {
        "auto:z52-ot".to_owned()
    } else {
        let base = clean_pua_display_str(&names.family, &report.font_name).to_ascii_lowercase();
        format!("auto:{base}")
    }
}

fn compute_primary_weight_rank(
    names: &ExtractedFontNames,
    filename: &str,
    report: &FontInspectionReport,
) -> i32 {
    let hay = format!(
        "{} {} {} {}",
        names.family, names.full_name, names.postscript, filename
    )
    .to_ascii_lowercase();
    let sub = names.subfamily.to_ascii_lowercase();

    let mut score = 50i32;

    // Prefer canonical White / Qagan / Chagan / Tsagaan text weights first.
    if hay.contains("qagan")
        || hay.contains("chagan")
        || hay.contains("tsagaan")
        || hay.contains("white")
        || hay.contains("mqg")
        || hay.contains("baizheng")
    {
        score += 50;
    }

    // Prefer Regular / Normal subfamily over Bold / Italic / Display.
    if sub == "regular" || sub == "normal" || sub == "book" {
        score += 20;
    } else if sub.contains("bold") || sub.contains("italic") {
        score -= 15;
    }

    // De-prioritize display / headline / calligraphic / black sibling weights.
    for kw in [
        "hara",
        "qara",
        "dark",
        "black",
        "garqag",
        "title",
        "art",
        "meishu",
        "handwriting",
        "xingshu",
        "kongxin",
        "huihu",
        "zhubi",
        "sanguo",
        "hawang",
        "agula",
    ] {
        if hay.contains(kw) {
            score -= 35;
            break;
        }
    }

    // Prefer OpenType GSUB over AAT-only `morx` when both weights exist in the same folder.
    if report.layout_tables.iter().any(|t| t == "GSUB") {
        score += 8;
    }

    // Prefer newer Baiti v5.53 over legacy v5.01 when both exist.
    if names.version.contains("5.53") || hay.contains("5.53") {
        score += 5;
    }

    score
}

// ============================================================================
// Word & Codepoint Formatting Helpers
// ============================================================================

fn join_units(units: &[WrittenUnit]) -> String {
    units
        .iter()
        .copied()
        .map(WrittenUnit::as_str)
        .collect::<Vec<_>>()
        .join("+")
}

fn collect_supporting_engines(rows: &[EngineWordRow], target_units_str: &str) -> Vec<String> {
    let clean: Vec<String> = rows
        .iter()
        .filter(|r| r.applicable && r.diagnostics.is_clean && r.units_str == target_units_str)
        .map(|r| r.label.clone())
        .collect();
    if !clean.is_empty() {
        return clean;
    }
    rows.iter()
        .filter(|r| r.applicable && r.units_str == target_units_str)
        .map(|r| r.label.clone())
        .collect()
}

fn pick_best_supporting_row<'a>(
    rows: &'a [EngineWordRow],
    target_units_str: &str,
) -> Option<&'a EngineWordRow> {
    rows.iter()
        .find(|r| {
            r.applicable
                && r.diagnostics.is_clean
                && r.profile_id == "utn57"
                && r.units_str == target_units_str
        })
        .or_else(|| {
            rows.iter()
                .find(|r| r.applicable && r.diagnostics.is_clean && r.units_str == target_units_str)
        })
}

fn format_lexicon_match(kind: Option<LexiconMatchKind>) -> String {
    match kind {
        Some(LexiconMatchKind::WordOrParticle) => "word_or_particle".to_owned(),
        Some(LexiconMatchKind::MvsCompound) => "mvs_compound".to_owned(),
        None => "none".to_owned(),
    }
}

fn map_passthrough_chars(slice: &[char], has_menk_pua: bool, has_zcode: bool) -> String {
    let mut out = String::with_capacity(slice.len() * 3);
    for &ch in slice {
        let mapped = if has_menk_pua {
            mongol_font_shaper::menk_pua_punctuation(ch)
        } else {
            None
        }
        .or_else(|| {
            if has_zcode {
                mongol_font_shaper::zcode_punctuation(ch)
            } else {
                None
            }
        })
        .unwrap_or(ch);
        out.push(mapped);
    }
    out
}

fn classify_word_encoding(
    word_chars: &[char],
    has_menk_pua: bool,
    has_zcode: bool,
) -> EngineEncoding {
    if has_menk_pua
        && word_chars
            .iter()
            .any(|&c| ('\u{E234}'..='\u{E34F}').contains(&c))
    {
        EngineEncoding::MenkPua
    } else if has_zcode
        && word_chars
            .iter()
            .any(|&c| mongol_font_shaper::ZCodeShape::from_char(c).is_some())
    {
        EngineEncoding::ZCode
    } else {
        EngineEncoding::Unicode
    }
}

fn describe_codepoint(ch: char) -> CodepointBadge {
    let cp = ch as u32;
    let hex = format!("U+{cp:04X}");
    let (tag, category) = match cp {
        0x180A => (Some("NIRUGU".to_owned()), "control"),
        0x180B => (Some("FVS1".to_owned()), "fvs"),
        0x180C => (Some("FVS2".to_owned()), "fvs"),
        0x180D => (Some("FVS3".to_owned()), "fvs"),
        0x180E => (Some("MVS".to_owned()), "mvs"),
        0x180F => (Some("FVS4".to_owned()), "fvs"),
        0x200C => (Some("ZWNJ".to_owned()), "joiner"),
        0x200D => (Some("ZWJ".to_owned()), "joiner"),
        0x202F => (Some("NNBSP".to_owned()), "mvs"),
        0xE263 => (Some("MENK-NNBSP".to_owned()), "pua"),
        0xE234..=0xE34F => (Some("MENK-PUA".to_owned()), "pua"),
        _ if mongol_font_shaper::ZCodeShape::from_char(ch).is_some() => {
            (Some("ZCODE".to_owned()), "zcode")
        }
        0x1820..=0x1842 => (None, "letter"),
        _ => (None, "other"),
    };
    CodepointBadge {
        ch: ch.to_string(),
        codepoint: cp,
        hex,
        tag,
        category: category.to_owned(),
    }
}

fn summarize_diagnostics(diag: &Diagnostics) -> EngineDiagSummary {
    let mut tags = Vec::new();
    if diag.is_clean() {
        tags.push("Clean".to_owned());
    } else {
        if diag.invalid_glyph_count > 0 {
            tags.push(format!("InvalidGlyph×{}", diag.invalid_glyph_count));
        }
        if diag.notdef_count > 0 {
            tags.push(format!("NotDef×{}", diag.notdef_count));
        }
        if diag.unmapped_glyph_count > 0 {
            tags.push(format!("Unmapped×{}", diag.unmapped_glyph_count));
        }
        if diag.chain_break_count > 0 {
            tags.push(format!("ChainPositionBreak×{}", diag.chain_break_count));
        }
        if diag.normalization_error_count > 0 {
            tags.push(format!("NormFallback×{}", diag.normalization_error_count));
        }
    }
    let issues = diag.issues.iter().map(DiagnosticIssue::summary).collect();
    EngineDiagSummary {
        is_clean: diag.is_clean(),
        total_defects: diag.total_defects(),
        notdef_count: diag.notdef_count,
        invalid_glyph_count: diag.invalid_glyph_count,
        unmapped_glyph_count: diag.unmapped_glyph_count,
        chain_break_count: diag.chain_break_count,
        normalization_error_count: diag.normalization_error_count,
        tags,
        issues,
    }
}
