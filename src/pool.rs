//! Multi-shaper pool (`ShaperPool`) for unified word-by-word canonical `Shape` convergence across
//! arbitrary Mongolian encodings and Unicode font conventions.
//!
//! Given any input Mongolian string (a single word, short phrase, full article, or mixed-encoding /
//! mixed-standard passage), `ShaperPool` segments the text into passthrough spans and atomic
//! Mongolian word spans, routes `MenkPua` and `ZCode` words directly to their built-in engines,
//! and converges each Unicode word across all registered Unicode shapers using **visible shaping
//! defects**, **final rendered canonical `WrittenUnit` shapes**, and optional conservative
//! [`ShapeLexicon`](crate::ShapeLexicon) disambiguation:
//!
//! 1. **Zero-defect filtering and canonical `Shape` deduplication**: runs each registered Unicode
//!    shaper once, retains zero-defect shapers (or lowest-defect/penalty fallback), and groups
//!    identical canonical `WrittenUnit` sequences — resolving single-shape words with zero extra
//!    shaping calls;
//! 2. **Zero-risk intra-word pruning and calibrated soft tie-breakers**: prunes empirically
//!    zero-risk divergences (UTN #57 canonical-only variation selector patterns and unanimous
//!    multi-family single-font outlier bugs), then ranks remaining multi-candidate shapes via
//!    final-shape FVS responsiveness (comparing against FVS-stripped text only when multiple
//!    zero-defect shapes remain) and calibrated orthographic priors — never deleting plausible
//!    alternatives from `alt_units`;
//! 3. **Sliding-window and passage context propagation with stray-FVS and mixed-standard guards**:
//!    suppresses context anchor votes on universal no-effect stray-FVS typos (where every font
//!    yields the same final shape despite defects on strict profiles), and detects mixed-standard
//!    passages via mutual hard-defect conflicts across strict profiles to tighten context to a
//!    `±3` local window without letting one standard overwrite another;
//! 4. **Optional conservative `ShapeLexicon` disambiguation**: when active (enabled by default with
//!    the `lexicon` Cargo feature, opt-out via [`ShaperPool::without_lexicon`] or
//!    [`ShaperPool::disable_lexicon`]), inspects only remaining multi-candidate words
//!    (`candidates.len() >= 2`), prioritizing word/particle matches over `Mvs`-joined ordinary
//!    word compounds while preserving context-propagated ordering among multiple matching
//!    homographs and leaving single-candidate and unseen out-of-vocabulary words untouched.
//!
//! 多字体池（`ShaperPool`）：面向任意蒙古文输入（单词、短句、整篇文章或混排多编码/多标准文本）的
//! 逐词标准字形（`Shape`）收敛引擎。将蒙科立私用区与 ZCode 词段直通内置引擎，并对每个 Unicode
//! 词段依次执行零错码过滤与标准字形去重、零风险词内剪枝与软先验排序、带孤立错标 FVS 防护与
//! 混合标准冲突保护的上下文传播，以及可选的保守词形表消歧（启用默认 `lexicon` 特性时自动挂载）。

use std::ops::Range;

use mongol_norm::{PositionedWrittenUnit, WrittenUnit};

use crate::error::{DiagnosticIssue, Diagnostics, Error};
use crate::lexicon::{LexiconMatchKind, ShapeLexicon};
use crate::shaper::menk_pua::{is_menk_pua_nnbsp, menk_char_shapes, menk_pua_punctuation};
use crate::shaper::zcode::{zcode_punctuation, ZCodeShape};
use crate::shaper::{
    canonical_mongolian_run, is_fvs, normalize_mongolian_run, Run, ShapedAll, ShapedOutput, Shaper,
    ShaperKind, BIRGA, FVS1, FVS2, FVS3, FVS4, MVS, NIRUGU, NNBSP, ZWJ, ZWNJ,
};

// Named Mongolian Hudum letter constants used in intra-word orthographic rules.
const LETTER_I: char = '\u{1822}'; // ᠢ
const LETTER_O: char = '\u{1823}'; // ᠣ
const LETTER_U: char = '\u{1824}'; // ᠤ
const LETTER_OE: char = '\u{1825}'; // ᠥ
const LETTER_UE: char = '\u{1826}'; // ᠦ
const LETTER_NA: char = '\u{1828}'; // ᠨ
const LETTER_ANG: char = '\u{1829}'; // ᠩ
const LETTER_BA: char = '\u{182A}'; // ᠪ
const LETTER_GA: char = '\u{182D}'; // ᠭ
const LETTER_SA: char = '\u{1830}'; // ᠰ
const LETTER_SHA: char = '\u{1831}'; // ᠱ
const LETTER_TA: char = '\u{1832}'; // ᠲ
const LETTER_DA: char = '\u{1833}'; // ᠳ
const LETTER_YA: char = '\u{1836}'; // ᠶ
const LETTER_WA: char = '\u{1838}'; // ᠸ

/// Default local context window radius (in Mongolian words) for single-standard passages.
const DEFAULT_CONTEXT_WINDOW_RADIUS: usize = 12;
/// Tightened local context window radius when mixed-standard hard-defect conflicts are detected.
const MIXED_CONTEXT_WINDOW_RADIUS: usize = 3;

/// Converged canonical shaping result for a single Mongolian word returned by
/// [`ShaperPool::shape_words`].
///
/// 由 [`ShaperPool::shape_words`] 返回的单个蒙古文词段收敛结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordShape {
    /// Character-index range (`start..end` over `text.chars()`, matching [`DiagnosticIssue`]
    /// cluster indices) of this Mongolian word in the input text.
    ///
    /// 该蒙古文词段在输入文本中的字符下标范围（基于 `text.chars()`，与 [`DiagnosticIssue`]
    /// 的 `cluster` 语义一致）。
    pub span: Range<usize>,
    /// Primary converged canonical [`WrittenUnit`] sequence for this word.
    /// 该词段收敛后的主标准 [`WrittenUnit`] 序列。
    pub units: Vec<WrittenUnit>,
    /// Primary converged [`PositionedWrittenUnit`] sequence for this word.
    /// 该词段收敛后的主带位置 [`PositionedWrittenUnit`] 序列。
    pub positioned: Vec<PositionedWrittenUnit>,
    /// Canonical UTN #57 normalized string for this word.
    /// 该词段对应的标准 UTN #57 规范化文本。
    pub normalized: String,
    /// Remaining ranked plausible alternative canonical [`WrittenUnit`] sequences
    /// (empty when this word converged unambiguously to a single shape).
    ///
    /// 其余按优先级排序的合理备选 [`WrittenUnit`] 序列（若该词已无歧义收敛至单一字形则为空）。
    pub alt_units: Vec<Vec<WrittenUnit>>,
}

struct PoolEntry {
    label: String,
    shaper: Shaper,
}

enum PoolLexicon {
    #[cfg(feature = "lexicon")]
    Builtin,
    Custom(Box<ShapeLexicon>),
}

impl PoolLexicon {
    fn as_ref(&self) -> &ShapeLexicon {
        match self {
            #[cfg(feature = "lexicon")]
            Self::Builtin => ShapeLexicon::builtin(),
            Self::Custom(lex) => lex,
        }
    }
}

/// A collection of [`Shaper`] instances representing Unicode font families and built-in
/// zero-font encodings (`utn57`, `noto-1x`, `baiti`, `menk-gb2010`, `delehi-gb2010`,
/// `oyun-gb2010`, `menk-pua`, `zcode`, or user-supplied custom [`FontProfile`](crate::FontProfile)s)
/// that converges arbitrary Mongolian text word-by-word directly to canonical UTN #57 shapes.
///
/// 多字体池（[`ShaperPool`]）：统一管理多款 Unicode 字体流派及内置免字体编码（`utn57`、`noto-1x`、
/// `baiti`、`menk-gb2010`、`delehi-gb2010`、`oyun-gb2010`、`menk-pua`、`zcode` 或自定义配置），
/// 将任意传统蒙古文文本逐词收敛为标准 UTN #57 字形输出。
pub struct ShaperPool {
    entries: Vec<PoolEntry>,
    lexicon: Option<PoolLexicon>,
}

impl Default for ShaperPool {
    fn default() -> Self {
        Self::new()
    }
}

impl ShaperPool {
    /// Create an empty [`ShaperPool`].
    ///
    /// When the `lexicon` Cargo feature is enabled (the default), the built-in [`ShapeLexicon`]
    /// is attached automatically; call [`ShaperPool::without_lexicon`] or
    /// [`ShaperPool::disable_lexicon`] to run pure lexicon-free convergence.
    ///
    /// 创建一个空的 [`ShaperPool`]。启用默认 `lexicon` 特性时自动挂载内置 [`ShapeLexicon`]；
    /// 可调用 [`ShaperPool::without_lexicon`] 或 [`ShaperPool::disable_lexicon`] 关闭词表消歧。
    pub fn new() -> Self {
        #[cfg(feature = "lexicon")]
        let lexicon = Some(PoolLexicon::Builtin);
        #[cfg(not(feature = "lexicon"))]
        let lexicon = None;
        Self {
            entries: Vec::new(),
            lexicon,
        }
    }

    /// Builder helper returning this pool with lexicon disambiguation disabled (pure lexicon-free
    /// word-by-word convergence).
    /// 链式构建辅助方法：禁用词形表消歧，仅执行纯免词库逐词收敛。
    pub fn without_lexicon(mut self) -> Self {
        self.lexicon = None;
        self
    }

    /// Disable lexicon disambiguation on this pool.
    /// 关闭当前字体池的词形表消歧。
    pub fn disable_lexicon(&mut self) {
        self.lexicon = None;
    }

    /// Attach a custom [`ShapeLexicon`], or pass `None` to disable lexicon disambiguation.
    /// 为当前字体池设置自定义 [`ShapeLexicon`]，传入 `None` 表示禁用。
    pub fn set_lexicon(&mut self, lexicon: Option<ShapeLexicon>) {
        self.lexicon = lexicon.map(|l| PoolLexicon::Custom(Box::new(l)));
    }

    /// Attach the built-in [`ShapeLexicon`] (`ShapeLexicon::builtin()`).
    /// 挂载内置的 [`ShapeLexicon`]（`ShapeLexicon::builtin()`）。
    #[cfg(feature = "lexicon")]
    pub fn use_builtin_lexicon(&mut self) {
        self.lexicon = Some(PoolLexicon::Builtin);
    }

    /// Returns `true` if a [`ShapeLexicon`] (built-in or custom) is currently active on this pool.
    /// 判断当前字体池是否已启用词形表（内置或自定义）。
    pub fn has_lexicon(&self) -> bool {
        self.lexicon.is_some()
    }

    /// Register a [`Shaper`] under a human-readable `label`.
    /// 向字体池注册一个带名称标签的 [`Shaper`]。
    pub fn push(&mut self, label: impl Into<String>, shaper: Shaper) {
        self.entries.push(PoolEntry {
            label: label.into(),
            shaper,
        });
    }

    /// Register the built-in UTN #57 shaper ([`Shaper::builtin_utn57`], backed by `mongol-norm`'s
    /// bundled `hudum.otf`) under `label`.
    /// 向字体池注册内置 UTN #57 塑形器（[`Shaper::builtin_utn57`]，基于 `mongol-norm` 内置 `hudum.otf`）。
    pub fn push_utn57(&mut self, label: impl Into<String>) {
        self.push(label, Shaper::builtin_utn57());
    }

    /// Register the built-in zero-font Menksoft PUA shaper ([`Shaper::builtin_menk_pua`]) under `label`.
    /// 向字体池注册内置免字体、免 JSON 的蒙科立私用区塑形器（[`Shaper::builtin_menk_pua`]）。
    pub fn push_menk_pua(&mut self, label: impl Into<String>) {
        self.push(label, Shaper::builtin_menk_pua());
    }

    /// Register the built-in zero-font ZCode / Z52 shaper ([`Shaper::builtin_zcode`]) under `label`.
    /// 向字体池注册内置免字体、免 JSON 的 ZCode / Z52 塑形器（[`Shaper::builtin_zcode`]）。
    pub fn push_zcode(&mut self, label: impl Into<String>) {
        self.push(label, Shaper::builtin_zcode());
    }

    /// Alias for [`ShaperPool::push_zcode`].
    /// [`ShaperPool::push_zcode`] 的别名。
    pub fn push_z52(&mut self, label: impl Into<String>) {
        self.push_zcode(label);
    }

    /// Number of registered shapers in this pool.
    /// 当前池中已注册的塑形器数量。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if the pool contains no shapers.
    /// 判断字体池是否为空。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Look up a shaper by its `label`.
    /// 按标签名查找对应的 [`Shaper`]。
    pub fn get(&self, label: &str) -> Option<&Shaper> {
        self.entries
            .iter()
            .find(|e| e.label == label)
            .map(|e| &e.shaper)
    }

    /// Output 1: Converge and shape `text` into [`PositionedWrittenUnit`] records (flattened
    /// across Mongolian words), mirroring [`Shaper::shape_positioned`].
    ///
    /// 输出格式 1：逐词收敛并输出 [`PositionedWrittenUnit`] 序列，与 [`Shaper::shape_positioned`] 对称。
    pub fn shape_positioned(
        &self,
        text: &str,
    ) -> Result<ShapedOutput<Vec<PositionedWrittenUnit>>, Error> {
        let (items, diagnostics) = self.resolve(text)?;
        let value = items
            .into_iter()
            .filter_map(|item| match item {
                ResolvedItem::Word(word) => Some(word.positioned),
                ResolvedItem::Passthrough(_) => None,
            })
            .flatten()
            .collect();
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Output 2: Converge and shape `text` into canonical [`WrittenUnit`] sequences (flattened
    /// across Mongolian words), mirroring [`Shaper::shape_units`].
    ///
    /// 输出格式 2：逐词收敛并输出标准 [`WrittenUnit`] 序列，与 [`Shaper::shape_units`] 对称。
    pub fn shape_units(&self, text: &str) -> Result<ShapedOutput<Vec<WrittenUnit>>, Error> {
        let (items, diagnostics) = self.resolve(text)?;
        let value = items
            .into_iter()
            .filter_map(|item| match item {
                ResolvedItem::Word(word) => Some(word.units),
                ResolvedItem::Passthrough(_) => None,
            })
            .flatten()
            .collect();
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Convenience helper formatting converged [`WrittenUnit`] sequences with `+` per word while
    /// preserving passthrough spans verbatim, mirroring [`Shaper::shape_units_str`].
    ///
    /// 便捷输出函数：将每个收敛词段的 `WrittenUnit` 用 `+` 连接，多词之间保留透传片段，与
    /// [`Shaper::shape_units_str`] 对称。
    pub fn shape_units_str(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        let (items, diagnostics) = self.resolve(text)?;
        let mut value = String::with_capacity(text.len() * 2);
        for item in &items {
            match item {
                ResolvedItem::Passthrough(s) => value.push_str(s),
                ResolvedItem::Word(word) => {
                    for (i, unit) in word.units.iter().enumerate() {
                        if i > 0 {
                            value.push('+');
                        }
                        value.push_str(unit.as_str());
                    }
                }
            }
        }
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Output 3: Converge complete text into canonical UTN #57 Mongolian Unicode text while
    /// preserving non-Mongolian spans (and mapped Menk PUA / ZCode punctuation) verbatim,
    /// mirroring [`Shaper::normalize_text`].
    ///
    /// 输出格式 3：将完整文本逐词收敛为标准 UTN #57 蒙古文 Unicode 文本，原样保留非蒙文片段
    /// （以及映射后的蒙科立/ZCode 标点），与 [`Shaper::normalize_text`] 对称。
    pub fn normalize_text(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        let (items, diagnostics) = self.resolve(text)?;
        let mut value = String::with_capacity(text.len() * 2);
        for item in items {
            match item {
                ResolvedItem::Passthrough(s) => value.push_str(&s),
                ResolvedItem::Word(word) => value.push_str(&word.normalized),
            }
        }
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Single-pass output producing [`ShapedAll`] (`positioned`, `units`, and `normalized`)
    /// together with [`Diagnostics`], mirroring [`Shaper::shape_all`].
    ///
    /// 单次收敛输出：同时产出 `positioned`、`units`、`normalized` 与 [`Diagnostics`]，
    /// 与 [`Shaper::shape_all`] 对称。
    pub fn shape_all(&self, text: &str) -> Result<ShapedOutput<ShapedAll>, Error> {
        let out = self.shape_all_with_words(text)?;
        Ok(ShapedOutput {
            value: out.value.0,
            diagnostics: out.diagnostics,
        })
    }

    /// Per-word convergence output returning each Mongolian word's character span, primary
    /// canonical units/positioned units/normalized text, and any remaining plausible alternative
    /// canonical unit sequences (`alt_units`).
    ///
    /// 逐词收敛视图：返回每个蒙古文词段的字符范围、主收敛字形与规范化文本，以及尚未唯一收敛时的
    /// 备选字形列表（`alt_units`）。
    pub fn shape_words(&self, text: &str) -> Result<ShapedOutput<Vec<WordShape>>, Error> {
        let (items, diagnostics) = self.resolve(text)?;
        let value = items
            .into_iter()
            .filter_map(|item| match item {
                ResolvedItem::Word(word) => Some(word),
                ResolvedItem::Passthrough(_) => None,
            })
            .collect();
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Single-pass helper returning both [`ShapedAll`] and per-word [`WordShape`]s (used by CLI
    /// structured JSON output to avoid running convergence twice).
    pub(crate) fn shape_all_with_words(
        &self,
        text: &str,
    ) -> Result<ShapedOutput<(ShapedAll, Vec<WordShape>)>, Error> {
        let (items, diagnostics) = self.resolve(text)?;
        let mut positioned = Vec::new();
        let mut units = Vec::new();
        let mut normalized = String::with_capacity(text.len() * 2);
        let mut words = Vec::new();
        for item in items {
            match item {
                ResolvedItem::Passthrough(s) => normalized.push_str(&s),
                ResolvedItem::Word(word) => {
                    positioned.extend_from_slice(&word.positioned);
                    units.extend_from_slice(&word.units);
                    normalized.push_str(&word.normalized);
                    words.push(word);
                }
            }
        }
        Ok(ShapedOutput {
            value: (
                ShapedAll {
                    positioned,
                    units,
                    normalized,
                },
                words,
            ),
            diagnostics,
        })
    }

    /// Core single-pass convergence pipeline: segment `text`, evaluate each word, propagate
    /// sliding-window and passage context across Unicode words, and assemble resolved items.
    fn resolve(&self, text: &str) -> Result<(Vec<ResolvedItem>, Diagnostics), Error> {
        if text.is_empty() {
            return Ok((Vec::new(), Diagnostics::default()));
        }
        if self.entries.is_empty() {
            return Ok((
                vec![ResolvedItem::Passthrough(text.to_owned())],
                Diagnostics::default(),
            ));
        }

        let chars: Vec<char> = text.chars().collect();
        let unicode_shapers: Vec<&Shaper> = self
            .entries
            .iter()
            .filter(|e| e.shaper.kind() == ShaperKind::Font)
            .map(|e| &e.shaper)
            .collect();
        let unicode_kinds: Vec<ProfileKind> = unicode_shapers
            .iter()
            .map(|s| ProfileKind::from_profile_id(s.profile_id()))
            .collect();
        let menk_pua_shaper = self
            .entries
            .iter()
            .find(|e| e.shaper.kind() == ShaperKind::MenkPua)
            .map(|e| &e.shaper);
        let zcode_shaper = self
            .entries
            .iter()
            .find(|e| e.shaper.kind() == ShaperKind::ZCode)
            .map(|e| &e.shaper);

        let segments = segment_text(
            &chars,
            !unicode_shapers.is_empty(),
            menk_pua_shaper.is_some(),
            zcode_shaper.is_some(),
        );

        let mut unicode_states: Vec<UnicodeWordState> = Vec::new();
        let mut slots: Vec<AssemblySlot> = Vec::with_capacity(segments.len());

        for seg in segments {
            match seg {
                Segment::Passthrough(s) => slots.push(AssemblySlot::Passthrough(s)),
                Segment::MenkPuaWord { start, end } => {
                    slots.push(AssemblySlot::DirectWord {
                        shaper: menk_pua_shaper.expect("MenkPua segment requires MenkPua shaper"),
                        start,
                        end,
                    });
                }
                Segment::ZCodeWord { start, end } => {
                    slots.push(AssemblySlot::DirectWord {
                        shaper: zcode_shaper.expect("ZCode segment requires ZCode shaper"),
                        start,
                        end,
                    });
                }
                Segment::UnicodeWord { start, end } => {
                    let word_chars = &chars[start..end];
                    let has_visible = word_chars
                        .iter()
                        .any(|&c| is_hudum_letter(c) || c == NIRUGU);
                    if !has_visible && !word_chars.iter().any(|&c| c == MVS || is_fvs(c)) {
                        slots.push(AssemblySlot::Passthrough(word_chars.iter().collect()));
                        continue;
                    }

                    // Peel trailing `NNBSP` (`U+202F`) when preceded by visible Mongolian content
                    // so `WordShape.span` excludes punctuation-adjacent narrow space and strict
                    // `utn57` does not incur a spurious trailing-`nnbsp` invalid-glyph penalty.
                    let mut core_end = end;
                    if has_visible {
                        while core_end > start && chars[core_end - 1] == NNBSP {
                            core_end -= 1;
                        }
                    }

                    let state = evaluate_unicode_word(
                        &chars[start..core_end],
                        start,
                        &unicode_shapers,
                        &unicode_kinds,
                    )?;
                    let state_idx = unicode_states.len();
                    unicode_states.push(state);
                    slots.push(AssemblySlot::UnicodeWord(state_idx));

                    if core_end < end {
                        slots.push(AssemblySlot::Passthrough(
                            chars[core_end..end].iter().collect(),
                        ));
                    }
                }
            }
        }

        if unicode_shapers.len() >= 2 && unicode_states.len() >= 2 {
            propagate_context(&mut unicode_states, &unicode_kinds);
        }

        // Conservative post-context lexicon disambiguation on remaining multi-candidate words
        // (`candidates.len() >= 2`). Single-candidate words and unseen OOV words are untouched.
        disambiguate_post_context(
            &mut unicode_states,
            self.lexicon.as_ref().map(PoolLexicon::as_ref),
        );

        let mut items: Vec<ResolvedItem> = Vec::new();
        let mut diagnostics = Diagnostics::default();

        for slot in slots {
            match slot {
                AssemblySlot::Passthrough(s) => push_passthrough(&mut items, s),
                AssemblySlot::DirectWord { shaper, start, end } => {
                    let word_chars = &chars[start..end];
                    let (runs, mut diag, _) = shaper.runs(word_chars, true)?;
                    emit_runs(word_chars, start, runs, &mut diag, Vec::new(), &mut items);
                    merge_diagnostics(&mut diagnostics, diag, start);
                }
                AssemblySlot::UnicodeWord(state_idx) => {
                    let state = &mut unicode_states[state_idx];
                    let Some(winner) = state.candidates.first_mut() else {
                        continue;
                    };
                    let runs = std::mem::take(&mut winner.runs);
                    let mut diag = std::mem::take(&mut winner.diagnostics);
                    let alt_units: Vec<Vec<WrittenUnit>> = state
                        .candidates
                        .iter()
                        .skip(1)
                        .map(|c| c.units.clone())
                        .collect();
                    let word_chars = &chars[state.start..state.end];
                    emit_runs(
                        word_chars,
                        state.start,
                        runs,
                        &mut diag,
                        alt_units,
                        &mut items,
                    );
                    merge_diagnostics(&mut diagnostics, diag, state.start);
                }
            }
        }

        Ok((items, diagnostics))
    }
}

// ============================================================================
// Segmentation / 词段切分
// ============================================================================

enum Segment {
    Passthrough(String),
    UnicodeWord { start: usize, end: usize },
    MenkPuaWord { start: usize, end: usize },
    ZCodeWord { start: usize, end: usize },
}

enum AssemblySlot<'a> {
    Passthrough(String),
    DirectWord {
        shaper: &'a Shaper,
        start: usize,
        end: usize,
    },
    UnicodeWord(usize),
}

enum ResolvedItem {
    Passthrough(String),
    Word(WordShape),
}

fn is_hudum_letter(ch: char) -> bool {
    matches!(ch, '\u{1820}'..='\u{1842}') // ᠠ..ᡂ
}

fn is_vowel(ch: char) -> bool {
    matches!(ch, '\u{1820}'..='\u{1827}') // ᠠ ᠡ ᠢ ᠣ ᠤ ᠥ ᠦ ᠧ
}

fn is_consonant(ch: char) -> bool {
    matches!(ch, '\u{1828}'..='\u{1842}') // ᠨ..ᡂ
}

fn is_bowed_consonant(ch: char) -> bool {
    matches!(
        ch,
        '\u{182A}' // ᠪ
            | '\u{182B}' // ᠫ
            | '\u{182C}' // ᠬ
            | '\u{182D}' // ᠭ
            | '\u{1839}' // ᠹ
            | '\u{183A}' // ᠺ
            | '\u{183B}' // ᠻ
    )
}

fn is_rounded_vowel(ch: char) -> bool {
    matches!(ch, LETTER_O | LETTER_U | LETTER_OE | LETTER_UE)
}

fn is_unicode_word_core(chars: &[char], idx: usize) -> bool {
    let ch = chars[idx];
    if matches!(ch, FVS1 | FVS2 | FVS3) && idx > 0 && chars[idx - 1] == BIRGA {
        return false;
    }
    matches!(
        ch,
        NIRUGU | FVS1 | FVS2 | FVS3 | MVS | FVS4 | '\u{1820}'..='\u{1842}' | ZWNJ | ZWJ
    )
}

fn is_menk_pua_word_char(ch: char) -> bool {
    menk_char_shapes(ch).is_some() || is_menk_pua_nnbsp(ch)
}

fn is_zcode_word_core(ch: char) -> bool {
    ZCodeShape::from_char(ch).is_some()
}

/// Segment `chars` into passthrough spans (with 1:1 Menk PUA / ZCode punctuation mapping when the
/// corresponding engine is present) and atomic Mongolian word spans grouped by encoding family.
fn segment_text(
    chars: &[char],
    has_unicode: bool,
    has_menk_pua: bool,
    has_zcode: bool,
) -> Vec<Segment> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ActiveWord {
        Unicode,
        MenkPua,
        ZCode,
    }

    let mut segments: Vec<Segment> = Vec::new();
    let mut passthrough = String::new();
    let mut active: Option<(ActiveWord, usize)> = None;

    let flush_passthrough = |buf: &mut String, out: &mut Vec<Segment>| {
        if !buf.is_empty() {
            out.push(Segment::Passthrough(std::mem::take(buf)));
        }
    };
    let flush_active =
        |active: &mut Option<(ActiveWord, usize)>, end: usize, out: &mut Vec<Segment>| {
            if let Some((kind, start)) = active.take() {
                if start < end {
                    out.push(match kind {
                        ActiveWord::Unicode => Segment::UnicodeWord { start, end },
                        ActiveWord::MenkPua => Segment::MenkPuaWord { start, end },
                        ActiveWord::ZCode => Segment::ZCodeWord { start, end },
                    });
                }
            }
        };

    for i in 0..chars.len() {
        let ch = chars[i];
        let target: Option<ActiveWord> = if has_unicode && is_unicode_word_core(chars, i) {
            Some(ActiveWord::Unicode)
        } else if has_menk_pua && is_menk_pua_word_char(ch) {
            Some(ActiveWord::MenkPua)
        } else if has_zcode && is_zcode_word_core(ch) {
            Some(ActiveWord::ZCode)
        } else if ch == NNBSP && (has_unicode || has_zcode) {
            let next_non_nnbsp = (i + 1..chars.len()).find(|&k| chars[k] != NNBSP);
            let next_is_zcode =
                has_zcode && next_non_nnbsp.is_some_and(|k| is_zcode_word_core(chars[k]));
            let next_is_unicode =
                has_unicode && next_non_nnbsp.is_some_and(|k| is_unicode_word_core(chars, k));
            match active.map(|(k, _)| k) {
                Some(ActiveWord::ZCode) => {
                    if next_is_unicode && !next_is_zcode {
                        Some(ActiveWord::Unicode)
                    } else {
                        Some(ActiveWord::ZCode)
                    }
                }
                Some(ActiveWord::Unicode) => {
                    if next_is_zcode && !next_is_unicode {
                        Some(ActiveWord::ZCode)
                    } else {
                        Some(ActiveWord::Unicode)
                    }
                }
                _ => {
                    if next_is_zcode {
                        Some(ActiveWord::ZCode)
                    } else if next_is_unicode {
                        Some(ActiveWord::Unicode)
                    } else {
                        None
                    }
                }
            }
        } else {
            None
        };

        if let Some(kind) = target {
            flush_passthrough(&mut passthrough, &mut segments);
            match active {
                Some((cur, _)) if cur == kind => {}
                _ => {
                    flush_active(&mut active, i, &mut segments);
                    active = Some((kind, i));
                }
            }
        } else {
            flush_active(&mut active, i, &mut segments);
            let mapped = if has_menk_pua {
                menk_pua_punctuation(ch)
            } else {
                None
            }
            .or_else(|| {
                if has_zcode {
                    zcode_punctuation(ch)
                } else {
                    None
                }
            })
            .unwrap_or(ch);
            passthrough.push(mapped);
        }
    }

    flush_active(&mut active, chars.len(), &mut segments);
    flush_passthrough(&mut passthrough, &mut segments);
    segments
}

// ============================================================================
// Profile Classification & Per-Word Convergence / 家族识别与逐词收敛
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProfileKind {
    Utn57,
    Noto1x,
    Baiti,
    MenkGb2010,
    DelehiGb2010,
    OyunGb2010,
    Custom,
}

impl ProfileKind {
    fn from_profile_id(id: &str) -> Self {
        match id {
            "utn57" => Self::Utn57,
            "noto-1x" => Self::Noto1x,
            "baiti" => Self::Baiti,
            "menk-gb2010" => Self::MenkGb2010,
            "delehi-gb2010" => Self::DelehiGb2010,
            "oyun-gb2010" => Self::OyunGb2010,
            _ => Self::Custom,
        }
    }

    /// Profiles that emit explicit defect diagnostics on invalid/unconsumed variation selectors
    /// rather than silently swallowing undefined FVS sequences.
    fn is_strict_diagnostic(self) -> bool {
        matches!(
            self,
            Self::Utn57 | Self::Noto1x | Self::Baiti | Self::MenkGb2010
        )
    }

    /// Profiles that silently swallow undefined FVS sequences without emitting error glyphs.
    fn is_silent_swallower(self) -> bool {
        matches!(self, Self::DelehiGb2010 | Self::OyunGb2010)
    }
}

struct ShaperWordEval {
    runs: Vec<Run>,
    positioned: Vec<PositionedWrittenUnit>,
    units: Vec<WrittenUnit>,
    diagnostics: Diagnostics,
    visible_glyph_defects: usize,
    other_defects: usize,
    total_defects: usize,
    penalty: usize,
}

struct CandidateShape {
    units: Vec<WrittenUnit>,
    runs: Vec<Run>,
    diagnostics: Diagnostics,
    shaper_indices: Vec<usize>,
    rep_rank: (bool, usize),
    soft_prior: f64,
    final_score: f64,
}

impl CandidateShape {
    fn has_kind(&self, kinds: &[ProfileKind], target: ProfileKind) -> bool {
        self.shaper_indices.iter().any(|&i| kinds[i] == target)
    }

    fn only_kind(&self, kinds: &[ProfileKind], target: ProfileKind) -> bool {
        !self.shaper_indices.is_empty() && self.shaper_indices.iter().all(|&i| kinds[i] == target)
    }

    fn has_any_kind(&self, kinds: &[ProfileKind], targets: &[ProfileKind]) -> bool {
        self.shaper_indices
            .iter()
            .any(|&i| targets.contains(&kinds[i]))
    }

    fn distinct_kind_count(&self, kinds: &[ProfileKind]) -> usize {
        let mut seen: Vec<ProfileKind> = Vec::with_capacity(self.shaper_indices.len());
        let mut custom_count = 0usize;
        for &idx in &self.shaper_indices {
            let k = kinds[idx];
            if k == ProfileKind::Custom {
                custom_count += 1;
            } else if !seen.contains(&k) {
                seen.push(k);
            }
        }
        seen.len() + custom_count
    }
}

struct UnicodeWordState {
    start: usize,
    end: usize,
    candidates: Vec<CandidateShape>,
    anchor_votes: Vec<f64>,
    hard_bad: Vec<bool>,
}

fn contains_seq(slice: &[char], pat: &[char]) -> bool {
    !pat.is_empty() && slice.windows(pat.len()).any(|w| w == pat)
}

/// Evaluate one Unicode Mongolian word on a single Unicode `Shaper` in one shaping pass.
fn eval_word_on_shaper(shaper: &Shaper, word_chars: &[char]) -> Result<ShaperWordEval, Error> {
    let (runs, diagnostics, _) = shaper.runs(word_chars, true)?;
    let mut norm_diag = Diagnostics::default();
    let (positioned, units) = extract_runs_units(&runs, &mut norm_diag);

    let visible_glyph_defects = diagnostics.invalid_glyph_count + diagnostics.notdef_count;
    let other_defects = diagnostics.chain_break_count
        + diagnostics.unmapped_glyph_count
        + diagnostics.normalization_error_count
        + norm_diag.normalization_error_count;
    let total_defects = visible_glyph_defects + other_defects;
    let penalty = diagnostics.penalty_score() + norm_diag.penalty_score();

    Ok(ShaperWordEval {
        runs,
        positioned,
        units,
        diagnostics,
        visible_glyph_defects,
        other_defects,
        total_defects,
        penalty,
    })
}

fn extract_runs_units(
    runs: &[Run],
    diagnostics: &mut Diagnostics,
) -> (Vec<PositionedWrittenUnit>, Vec<WrittenUnit>) {
    let mut positioned = Vec::new();
    let mut units = Vec::new();
    for run in runs {
        if let Run::Mongolian {
            start,
            units: run_units,
            ..
        } = run
        {
            positioned.extend_from_slice(run_units);
            units.extend(canonical_mongolian_run(*start, run_units, diagnostics));
        }
    }
    (positioned, units)
}

/// Evaluate one Unicode word across all registered Unicode shapers using visible defects and final
/// canonical `WrittenUnit` shapes:
/// 1. Zero-defect filtering + canonical `WrittenUnit` deduplication (single shaping pass per font);
/// 2. Zero-risk intra-word hard pruning (UTN #57 canonical-only variation selectors & unanimous
///    multi-family outlier bug pruning);
/// 3. Calibrated soft tie-breakers (final-shape FVS responsiveness + orthographic priors, never
///    deleting any surviving candidate from `alt_units`).
fn evaluate_unicode_word(
    word_chars: &[char],
    start: usize,
    shapers: &[&Shaper],
    kinds: &[ProfileKind],
) -> Result<UnicodeWordState, Error> {
    let end = start + word_chars.len();
    let num_shapers = shapers.len();

    if num_shapers == 1 {
        let eval = eval_word_on_shaper(shapers[0], word_chars)?;
        return Ok(UnicodeWordState {
            start,
            end,
            candidates: vec![CandidateShape {
                units: eval.units,
                runs: eval.runs,
                diagnostics: eval.diagnostics,
                shaper_indices: vec![0],
                rep_rank: (false, 0),
                soft_prior: 0.0,
                final_score: 0.0,
            }],
            anchor_votes: vec![0.0],
            hard_bad: vec![eval.total_defects > 0],
        });
    }

    let mut evals: Vec<ShaperWordEval> = Vec::with_capacity(num_shapers);
    for shaper in shapers {
        evals.push(eval_word_on_shaper(shaper, word_chars)?);
    }

    // 1. Pure visible-defect filtering: keep all zero-defect shapers, or minimize (defects, penalty).
    let mut survivors: Vec<usize> = Vec::with_capacity(num_shapers);
    for (i, e) in evals.iter().enumerate() {
        if e.total_defects == 0 {
            survivors.push(i);
        }
    }
    if survivors.is_empty() {
        let min_def = evals.iter().map(|e| e.total_defects).min().unwrap_or(0);
        let min_pen = evals
            .iter()
            .filter(|e| e.total_defects == min_def)
            .map(|e| e.penalty)
            .min()
            .unwrap_or(0);
        for (i, e) in evals.iter().enumerate() {
            if e.total_defects == min_def && e.penalty == min_pen {
                survivors.push(i);
            }
        }
    }

    // Deduplicate surviving shapers by canonical `WrittenUnit` sequence, preferring `utn57` as the
    // representative payload carrier for each unique candidate shape.
    let mut candidates: Vec<CandidateShape> = Vec::new();
    for &fi in &survivors {
        let rep_rank = (kinds[fi] != ProfileKind::Utn57, fi);
        if let Some(cand) = candidates.iter_mut().find(|c| c.units == evals[fi].units) {
            cand.shaper_indices.push(fi);
            if rep_rank < cand.rep_rank {
                cand.rep_rank = rep_rank;
                cand.runs = std::mem::take(&mut evals[fi].runs);
                cand.diagnostics = std::mem::take(&mut evals[fi].diagnostics);
            }
        } else {
            candidates.push(CandidateShape {
                units: evals[fi].units.clone(),
                runs: std::mem::take(&mut evals[fi].runs),
                diagnostics: std::mem::take(&mut evals[fi].diagnostics),
                shaper_indices: vec![fi],
                rep_rank,
                soft_prior: 0.0,
                final_score: 0.0,
            });
        }
    }

    // Pure final-shape guard on hard defect context votes:
    // If every Unicode shaper produced the exact same canonical `units` (or every strict profile
    // defected while every non-`noto-1x` shaper still produced the exact same canonical `units`,
    // as on stray `ᠩ᠍` or `ᠪ᠍ᠠ`), emit zero context votes so silent swallowers cannot gain fake
    // context points over strict profiles.
    let mut anchor_votes = vec![0.0f64; num_shapers];
    let hard_bad: Vec<bool> = evals.iter().map(|e| e.total_defects > 0).collect();
    let any_defect = hard_bad.iter().any(|&b| b);
    let any_clean = hard_bad.iter().any(|&b| !b);

    let all_same_shape = evals.windows(2).all(|w| w[0].units == w[1].units);
    let strict_all_bad = kinds.iter().any(|k| k.is_strict_diagnostic())
        && kinds
            .iter()
            .enumerate()
            .all(|(i, k)| !k.is_strict_diagnostic() || hard_bad[i]);
    let only_swallowers_clean = candidates.len() == 1
        && candidates[0]
            .shaper_indices
            .iter()
            .all(|&fi| kinds[fi].is_silent_swallower());
    let any_defective_matches_winner = candidates.len() == 1
        && evals
            .iter()
            .enumerate()
            .any(|(i, e)| hard_bad[i] && e.units == candidates[0].units);
    let universal_stray_fvs =
        all_same_shape || (strict_all_bad && only_swallowers_clean && any_defective_matches_winner);

    if any_defect && any_clean && !universal_stray_fvs {
        for (i, e) in evals.iter().enumerate() {
            if e.total_defects > 0 {
                anchor_votes[i] -= 12.0 * e.visible_glyph_defects as f64;
                anchor_votes[i] -= 8.0 * e.other_defects as f64;
            } else {
                anchor_votes[i] += 2.5;
            }
        }
    }

    // 2. Zero-risk intra-word pruning when >= 2 candidate shapes survive.
    if candidates.len() >= 2 {
        apply_zero_risk_pruning(
            word_chars,
            &evals,
            kinds,
            num_shapers,
            &mut candidates,
            &mut anchor_votes,
        );
    }

    // 3. Soft tie-breakers (final-shape FVS responsiveness + orthographic priors; never deletes).
    if candidates.len() >= 2 {
        let fvs_changed = compute_fvs_responsiveness(word_chars, shapers, &evals, &candidates)?;
        apply_soft_priors(
            word_chars,
            kinds,
            fvs_changed.as_deref(),
            &mut candidates,
            &mut anchor_votes,
        );
    }

    Ok(UnicodeWordState {
        start,
        end,
        candidates,
        anchor_votes,
        hard_bad,
    })
}

/// Only when `candidates.len() >= 2` AND `word_chars` contains `FVS1–FVS4`, strip all `FVS1–FVS4`
/// once and check for each surviving `CandidateShape` whether at least one supporting shaper
/// changed its final rendered canonical `units` (or `positioned`) compared to the FVS-free word.
fn compute_fvs_responsiveness(
    word_chars: &[char],
    shapers: &[&Shaper],
    evals: &[ShaperWordEval],
    candidates: &[CandidateShape],
) -> Result<Option<Vec<bool>>, Error> {
    if !word_chars.iter().any(|&c| is_fvs(c)) {
        return Ok(None);
    }
    let bare_chars: Vec<char> = word_chars.iter().copied().filter(|&c| !is_fvs(c)).collect();
    if bare_chars.is_empty() {
        return Ok(None);
    }

    let mut changed = Vec::with_capacity(candidates.len());
    for cand in candidates {
        let mut any_changed = false;
        for &fi in &cand.shaper_indices {
            let (b_runs, _, _) = shapers[fi].runs(&bare_chars, false)?;
            let mut b_diag = Diagnostics::default();
            let (b_pos, b_units) = extract_runs_units(&b_runs, &mut b_diag);
            if b_units != evals[fi].units || b_pos != evals[fi].positioned {
                any_changed = true;
                break;
            }
        }
        changed.push(any_changed);
    }
    Ok(Some(changed))
}

/// Prune empirically zero-risk intra-word divergences:
/// - UTN #57 canonical-only variation selector forms (`ᠲ+FVS2`, `ᠨ+FVS1+ᠨ+FVS1`, and non-final
///   `ᠭ+FVS2` opposed only by `baiti`);
/// - Known single-font outlier bugs (`noto-1x`, `oyun-gb2010`, and `baiti` on `ᠩᠭ+MVS` / bare
///   feminine `ᠭ`) when opposed unanimously by at least two distinct agreeing non-outlier profiles.
fn apply_zero_risk_pruning(
    word_chars: &[char],
    evals: &[ShaperWordEval],
    kinds: &[ProfileKind],
    num_shapers: usize,
    candidates: &mut Vec<CandidateShape>,
    anchor_votes: &mut [f64],
) {
    // UTN #57 canonical-only variation selector forms.
    let utn_clean = kinds
        .iter()
        .enumerate()
        .any(|(i, &k)| k == ProfileKind::Utn57 && evals[i].total_defects == 0);
    let has_utn_cand = candidates
        .iter()
        .any(|c| c.has_kind(kinds, ProfileKind::Utn57));
    if utn_clean && has_utn_cand {
        let is_utn_ta_fvs2 = contains_seq(word_chars, &[LETTER_TA, FVS2]);
        let is_utn_nn_fvs1 = contains_seq(word_chars, &[LETTER_NA, FVS1, LETTER_NA, FVS1]);
        let is_utn_medi_ga_fvs2 = contains_seq(word_chars, &[LETTER_GA, FVS2])
            && !word_chars.ends_with(&[LETTER_GA, FVS2]);

        if is_utn_ta_fvs2 || is_utn_nn_fvs1 {
            candidates.retain(|c| c.has_kind(kinds, ProfileKind::Utn57));
            for (i, &k) in kinds.iter().enumerate() {
                if k == ProfileKind::Utn57 {
                    anchor_votes[i] += 10.0;
                }
            }
        } else if is_utn_medi_ga_fvs2
            && candidates.len() == 2
            && candidates
                .iter()
                .any(|c| c.only_kind(kinds, ProfileKind::Baiti))
        {
            candidates.retain(|c| !c.only_kind(kinds, ProfileKind::Baiti));
            for (i, &k) in kinds.iter().enumerate() {
                if k == ProfileKind::Utn57 {
                    anchor_votes[i] += 6.0;
                }
            }
        }
    }

    if candidates.len() != 2 {
        return;
    }

    // Consensus single-font outlier bug pruning: require at least 2 distinct agreeing non-outlier
    // profiles opposing a lone outlier profile.
    let total_surviving = candidates[0].shaper_indices.len() + candidates[1].shaper_indices.len();
    let all_shapers_survived = total_surviving == num_shapers;

    let prune_if_lone_outlier =
        |candidates: &mut Vec<CandidateShape>, outlier: ProfileKind| -> bool {
            let Some(out_pos) = candidates.iter().position(|c| c.only_kind(kinds, outlier)) else {
                return false;
            };
            let other = &candidates[1 - out_pos];
            if other.distinct_kind_count(kinds) >= 2 {
                candidates.remove(out_pos);
                true
            } else {
                false
            }
        };

    if all_shapers_survived {
        if prune_if_lone_outlier(candidates, ProfileKind::Noto1x) {
            return;
        }
        if prune_if_lone_outlier(candidates, ProfileKind::OyunGb2010) {
            return;
        }
        let is_baiti_bug = contains_seq(word_chars, &[LETTER_ANG, LETTER_GA, MVS])
            || (word_chars.contains(&LETTER_GA)
                && !contains_seq(word_chars, &[LETTER_GA, FVS1])
                && !contains_seq(word_chars, &[LETTER_GA, FVS2])
                && !contains_seq(word_chars, &[LETTER_GA, FVS3]));
        if is_baiti_bug {
            let _ = prune_if_lone_outlier(candidates, ProfileKind::Baiti);
        }
    } else {
        // Lone `noto-1x` bug opposed by >= 2 distinct agreeing profiles including `utn57`
        // (covers `ᠬ+FVS1` and `ᠮᠥᠨ ᠬᠦ᠌`, while preserving `ᠺ᠋ᠠ` where `utn57` defects).
        if let Some(out_pos) = candidates
            .iter()
            .position(|c| c.only_kind(kinds, ProfileKind::Noto1x))
        {
            let other = &candidates[1 - out_pos];
            if other.has_kind(kinds, ProfileKind::Utn57) && other.distinct_kind_count(kinds) >= 2 {
                candidates.remove(out_pos);
                return;
            }
        }
        // Lone `oyun-gb2010` bug on `MVS+ᠲ` opposed by >= 2 distinct agreeing profiles including `utn57`.
        if contains_seq(word_chars, &[MVS, LETTER_TA]) {
            if let Some(out_pos) = candidates
                .iter()
                .position(|c| c.only_kind(kinds, ProfileKind::OyunGb2010))
            {
                let other = &candidates[1 - out_pos];
                if other.has_kind(kinds, ProfileKind::Utn57)
                    && other.distinct_kind_count(kinds) >= 2
                {
                    candidates.remove(out_pos);
                }
            }
        }
    }
}

/// Apply calibrated soft tie-breakers (final-shape FVS responsiveness + orthographic priors) solely
/// for candidate ranking and context-anchor voting. Never removes any candidate from `candidates`.
fn apply_soft_priors(
    w: &[char],
    kinds: &[ProfileKind],
    fvs_changed: Option<&[bool]>,
    candidates: &mut [CandidateShape],
    anchor_votes: &mut [f64],
) {
    let has_v_y_i = w
        .windows(3)
        .any(|s| is_vowel(s[0]) && s[1] == LETTER_YA && s[2] == LETTER_I);
    let has_v_y_c = w
        .windows(3)
        .any(|s| is_vowel(s[0]) && s[1] == LETTER_YA && is_consonant(s[2]));
    let has_v_y_fvs1_i = contains_seq(w, &[LETTER_YA, FVS1, LETTER_I]);
    let has_v_i_i = w
        .windows(3)
        .any(|s| is_vowel(s[0]) && s[1] == LETTER_I && s[2] == LETTER_I);
    let has_v_i_medi = (1..w.len().saturating_sub(1)).any(|i| {
        w[i] == LETTER_I
            && is_vowel(w[i - 1])
            && w[i - 1] != LETTER_I
            && w[i + 1] != LETTER_I
            && !matches!(w[i + 1], FVS1 | FVS2 | FVS3)
    });
    let has_sh_i = contains_seq(w, &[LETTER_SHA, LETTER_I]);
    let has_wa_bare_prec = (0..w.len()).any(|i| {
        w[i] == LETTER_WA
            && match w.get(i + 1).copied() {
                None | Some(NNBSP) => true,
                Some(c) => is_consonant(c),
            }
    });
    let has_sbd_g_v = contains_seq(w, &[LETTER_SA, LETTER_GA])
        || contains_seq(w, &[LETTER_BA, LETTER_GA])
        || contains_seq(w, &[LETTER_DA, LETTER_GA]);
    let has_init_d_v = w.len() >= 2 && w[0] == LETTER_DA && is_vowel(w[1]);
    let has_bowed_oe_ue =
        w.len() >= 2 && is_bowed_consonant(w[0]) && matches!(w[1], LETTER_OE | LETTER_UE);
    let has_g_fvs3 = contains_seq(w, &[LETTER_GA, FVS3]);
    let has_nnbsp_d_fvs1 = contains_seq(w, &[NNBSP, LETTER_DA, FVS1]);
    let has_nnbsp_du_fvs2 = contains_seq(w, &[NNBSP, LETTER_DA, LETTER_U, FVS2]);
    let is_short_cou_bare = w.len() == 2 && is_consonant(w[0]) && is_rounded_vowel(w[1]);
    let is_short_cou_fvs1 =
        w.len() == 3 && is_consonant(w[0]) && is_rounded_vowel(w[1]) && w[2] == FVS1;

    let has_fvs_diff = fvs_changed.is_some_and(|flags| {
        flags.iter().any(|&changed| changed) && flags.iter().any(|&changed| !changed)
    });
    let is_default_affirming_fvs = has_g_fvs3 || has_nnbsp_d_fvs1 || has_nnbsp_du_fvs2;
    let only_swallowers_unchanged = has_fvs_diff
        && fvs_changed.is_some_and(|flags| {
            flags.iter().enumerate().all(|(k, &ch)| {
                ch || candidates[k]
                    .shaper_indices
                    .iter()
                    .all(|&fi| kinds[fi].is_silent_swallower())
            })
        });

    let mut soft_anchor_pref: Option<(Vec<usize>, f64)> = None;

    for (cand_idx, cand) in candidates.iter_mut().enumerate() {
        let mut sc = 0.0f64;

        // Soft final-shape FVS responsiveness bonus: when the only candidates whose final shape
        // stayed unchanged from bare text are silent-swallower profiles (`delehi-gb2010`,
        // `oyun-gb2010`), prefer candidates whose final rendered shape actually responded to the
        // explicit FVS (staying weaker than calibrated default-affirming priors like ` ᠳᠤ᠌`).
        // Strict profiles that accepted an FVS with zero defects without changing the default
        // shape (e.g. UTN #57 `ᠨ᠋` / `ᠭ᠌`, Baiti/Menk `ᠭ᠍`, Menk `ᠸ᠋`) are never penalized.
        if only_swallowers_unchanged && fvs_changed.is_some_and(|flags| flags[cand_idx]) {
            sc += 1.0;
            if !is_default_affirming_fvs {
                soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.5));
            }
        }

        if has_v_y_c
            && cand.has_any_kind(kinds, &[ProfileKind::MenkGb2010, ProfileKind::Baiti])
            && !cand.has_any_kind(kinds, &[ProfileKind::DelehiGb2010, ProfileKind::Utn57])
        {
            sc += 3.2;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 2.2));
        } else if has_v_y_i
            && cand.has_any_kind(kinds, &[ProfileKind::MenkGb2010, ProfileKind::Baiti])
            && !cand.has_any_kind(kinds, &[ProfileKind::DelehiGb2010, ProfileKind::Utn57])
        {
            sc += 2.8;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.8));
        }

        if has_v_i_i
            && cand.has_any_kind(kinds, &[ProfileKind::MenkGb2010, ProfileKind::Noto1x])
            && !cand.has_any_kind(kinds, &[ProfileKind::DelehiGb2010, ProfileKind::Utn57])
        {
            sc += 3.0;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 2.0));
        } else if has_v_i_medi
            && cand.has_any_kind(
                kinds,
                &[
                    ProfileKind::DelehiGb2010,
                    ProfileKind::Baiti,
                    ProfileKind::Utn57,
                    ProfileKind::OyunGb2010,
                ],
            )
            && !cand.has_kind(kinds, ProfileKind::MenkGb2010)
        {
            sc += 1.8;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.4));
        }

        if has_sh_i
            && cand.has_any_kind(
                kinds,
                &[
                    ProfileKind::DelehiGb2010,
                    ProfileKind::Utn57,
                    ProfileKind::OyunGb2010,
                ],
            )
            && !cand.has_any_kind(kinds, &[ProfileKind::MenkGb2010, ProfileKind::Baiti])
        {
            sc += 2.0;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.6));
        }

        if has_wa_bare_prec && cand.only_kind(kinds, ProfileKind::MenkGb2010) {
            sc += 2.0;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.6));
        }

        if has_sbd_g_v
            && cand.has_any_kind(
                kinds,
                &[
                    ProfileKind::DelehiGb2010,
                    ProfileKind::Baiti,
                    ProfileKind::Utn57,
                    ProfileKind::OyunGb2010,
                ],
            )
            && !cand.has_kind(kinds, ProfileKind::MenkGb2010)
        {
            sc += 2.2;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.4));
        }

        if has_v_y_fvs1_i
            && cand.has_kind(kinds, ProfileKind::MenkGb2010)
            && !cand.has_kind(kinds, ProfileKind::DelehiGb2010)
        {
            sc += 1.2;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.0));
        }

        if has_g_fvs3
            && cand.has_any_kind(kinds, &[ProfileKind::Baiti, ProfileKind::MenkGb2010])
            && !cand.has_kind(kinds, ProfileKind::DelehiGb2010)
        {
            sc += 1.5;
            soft_anchor_pref = Some((cand.shaper_indices.clone(), 1.5));
        }

        if has_nnbsp_d_fvs1
            && cand.has_any_kind(
                kinds,
                &[
                    ProfileKind::MenkGb2010,
                    ProfileKind::Baiti,
                    ProfileKind::DelehiGb2010,
                ],
            )
            && !cand.has_kind(kinds, ProfileKind::Utn57)
        {
            sc += 1.5;
        }

        if has_nnbsp_du_fvs2
            && cand.has_any_kind(kinds, &[ProfileKind::DelehiGb2010, ProfileKind::OyunGb2010])
            && !cand.has_kind(kinds, ProfileKind::Utn57)
        {
            sc += 1.5;
        }

        if has_bowed_oe_ue
            && cand.has_kind(kinds, ProfileKind::MenkGb2010)
            && !cand.has_kind(kinds, ProfileKind::DelehiGb2010)
        {
            sc += 0.8;
        }

        if has_init_d_v
            && cand.has_any_kind(kinds, &[ProfileKind::MenkGb2010, ProfileKind::Baiti])
            && !cand.has_kind(kinds, ProfileKind::DelehiGb2010)
        {
            sc += 0.5;
        }

        if is_short_cou_bare
            && cand.has_any_kind(kinds, &[ProfileKind::MenkGb2010, ProfileKind::Baiti])
            && !cand.has_kind(kinds, ProfileKind::DelehiGb2010)
        {
            sc += 0.8;
        }

        if is_short_cou_fvs1
            && cand.has_any_kind(kinds, &[ProfileKind::Baiti, ProfileKind::Utn57])
            && !cand.has_kind(kinds, ProfileKind::MenkGb2010)
        {
            sc += 1.0;
        }

        // Deterministic tie-breaker: prefer UTN #57 canonical and broader cross-shaper agreement.
        if cand.has_kind(kinds, ProfileKind::Utn57) {
            sc += 0.05;
        }
        sc += 0.01 * (cand.shaper_indices.len() as f64);

        cand.soft_prior = sc;
        cand.final_score = sc;
    }

    if let Some((pref_indices, weight)) = soft_anchor_pref {
        for (i, vote) in anchor_votes.iter_mut().enumerate() {
            if pref_indices.contains(&i) {
                *vote += weight;
            } else {
                *vote -= weight;
            }
        }
    }

    candidates.sort_by(|a, b| {
        b.final_score
            .total_cmp(&a.final_score)
            .then_with(|| a.rep_rank.cmp(&b.rep_rank))
    });
}

// ============================================================================
// Sliding-Window + Passage Context Propagation / 局部窗口与篇章上下文传播
// ============================================================================

/// Rank multi-candidate Unicode words using distance-decayed local window votes plus normalized
/// passage-wide compatibility scores, automatically detecting mixed-standard passages via mutual
/// hard-defect conflicts across strict diagnostic profiles with a conflict ratio floor.
fn propagate_context(words: &mut [UnicodeWordState], kinds: &[ProfileKind]) {
    let n = words.len();
    let num_shapers = kinds.len();
    if n <= 1 || num_shapers <= 1 {
        return;
    }

    let strict_indices: Vec<usize> = kinds
        .iter()
        .enumerate()
        .filter_map(|(i, k)| k.is_strict_diagnostic().then_some(i))
        .collect();

    let mut hard_def_words = vec![0usize; num_shapers];
    let mut anchored_word_count = 0usize;
    let mut passage_votes = vec![0.0f64; num_shapers];

    for w in words.iter() {
        if w.anchor_votes.iter().any(|&v| v != 0.0) {
            anchored_word_count += 1;
        }
        for (pv, &av) in passage_votes.iter_mut().zip(&w.anchor_votes) {
            *pv += av;
        }
        if strict_indices.len() >= 2 {
            let strict_all_bad = strict_indices.iter().all(|&s| w.hard_bad[s]);
            let strict_any_bad = strict_indices.iter().any(|&s| w.hard_bad[s]);
            if strict_any_bad && !strict_all_bad {
                for &s in &strict_indices {
                    if w.hard_bad[s] {
                        hard_def_words[s] += 1;
                    }
                }
            }
        }
    }

    let min_conflict = strict_indices
        .iter()
        .map(|&s| hard_def_words[s])
        .min()
        .unwrap_or(0);
    let mixed_standard = strict_indices.len() >= 2
        && min_conflict > 0
        && (min_conflict * 50 >= anchored_word_count.max(1) || (n <= 100 && min_conflict >= 2));

    let eff_radius = if mixed_standard {
        MIXED_CONTEXT_WINDOW_RADIUS
    } else {
        DEFAULT_CONTEXT_WINDOW_RADIUS
    };
    let passage_scale = if mixed_standard { 0.0 } else { 1.5 };
    let vote_clamp = if mixed_standard { 2.5 } else { 20.0 };
    let prior_weight = if mixed_standard { 1.0 } else { 0.5 };
    let norm_passage = (n as f64).sqrt().max(1.0);

    let mut local_votes = vec![0.0f64; num_shapers];
    let mut total_ctx = vec![0.0f64; num_shapers];
    let mut new_scores: Vec<(usize, Vec<f64>)> = Vec::new();

    for i in 0..n {
        if words[i].candidates.len() <= 1 {
            continue;
        }
        local_votes.fill(0.0);
        let lo = i.saturating_sub(eff_radius);
        let hi = (i + eff_radius + 1).min(n);
        for (j, neighbor) in words.iter().enumerate().take(hi).skip(lo) {
            if j == i {
                continue;
            }
            let dist = i.abs_diff(j) as f64;
            let decay = 1.0 / (1.0 + dist / 6.0);
            for (lv, &nv) in local_votes.iter_mut().zip(&neighbor.anchor_votes) {
                *lv += nv.clamp(-vote_clamp, vote_clamp) * decay;
            }
        }
        for f in 0..num_shapers {
            let p_excl = (passage_votes[f] - words[i].anchor_votes[f]) / norm_passage;
            total_ctx[f] = local_votes[f] + passage_scale * p_excl;
        }

        let scores: Vec<f64> = words[i]
            .candidates
            .iter()
            .map(|c| {
                let best_ctx = c
                    .shaper_indices
                    .iter()
                    .map(|&fi| total_ctx[fi])
                    .fold(f64::NEG_INFINITY, f64::max);
                best_ctx + prior_weight * c.soft_prior
            })
            .collect();
        new_scores.push((i, scores));
    }

    for (i, scores) in new_scores {
        for (cand, score) in words[i].candidates.iter_mut().zip(scores) {
            cand.final_score = score;
        }
        words[i].candidates.sort_by(|a, b| {
            b.final_score
                .total_cmp(&a.final_score)
                .then_with(|| a.rep_rank.cmp(&b.rep_rank))
        });
    }
}

/// Conservative post-context lexicon disambiguation on remaining multi-candidate Unicode words:
/// - Single-candidate words (`candidates.len() <= 1`) are never modified;
/// - Word/particle matches ([`LexiconMatchKind::WordOrParticle`]) take priority over `Mvs`-joined
///   word compounds ([`LexiconMatchKind::MvsCompound`]);
/// - Among multiple matching candidates (true homographs), the context-propagated relative order
///   is preserved verbatim so unigram membership never overrides passage context;
/// - When zero candidates match (unseen out-of-vocabulary word), candidates and `alt_units` are
///   left completely unchanged.
fn disambiguate_post_context(words: &mut [UnicodeWordState], lexicon: Option<&ShapeLexicon>) {
    let Some(lexicon) = lexicon else {
        return;
    };
    if lexicon.is_empty() {
        return;
    }

    for word in words {
        if word.candidates.len() <= 1 {
            continue;
        }
        let matches: Vec<Option<LexiconMatchKind>> = word
            .candidates
            .iter()
            .map(|c| lexicon.matches(&c.units))
            .collect();

        let target_kind = if matches.contains(&Some(LexiconMatchKind::WordOrParticle)) {
            Some(LexiconMatchKind::WordOrParticle)
        } else if matches.contains(&Some(LexiconMatchKind::MvsCompound)) {
            Some(LexiconMatchKind::MvsCompound)
        } else {
            None
        };

        if let Some(kind) = target_kind {
            let mut idx = 0usize;
            word.candidates.retain(|_| {
                let keep = matches[idx] == Some(kind);
                idx += 1;
                keep
            });
        }
    }
}

// ============================================================================
// Output Materialization & Diagnostics Merging / 输出组装与诊断合并
// ============================================================================

fn push_passthrough(items: &mut Vec<ResolvedItem>, text: String) {
    if text.is_empty() {
        return;
    }
    if let Some(ResolvedItem::Passthrough(prev)) = items.last_mut() {
        prev.push_str(&text);
    } else {
        items.push(ResolvedItem::Passthrough(text));
    }
}

fn emit_runs(
    word_chars: &[char],
    global_offset: usize,
    runs: Vec<Run>,
    diagnostics: &mut Diagnostics,
    mut alt_units: Vec<Vec<WrittenUnit>>,
    items: &mut Vec<ResolvedItem>,
) {
    for run in runs {
        match run {
            Run::Passthrough(s) => push_passthrough(items, s),
            Run::Mongolian {
                start,
                end,
                units: positioned,
            } => {
                let fallbacks_before = diagnostics.normalization_error_count;
                let units = canonical_mongolian_run(start, &positioned, diagnostics);
                let mut normalized = String::with_capacity((end - start) * 3);
                let record_norm_diag = (diagnostics.normalization_error_count == fallbacks_before)
                    .then_some(&mut *diagnostics);
                normalize_mongolian_run(
                    word_chars,
                    start,
                    end,
                    &positioned,
                    &mut normalized,
                    record_norm_diag,
                    true,
                );
                items.push(ResolvedItem::Word(WordShape {
                    span: (global_offset + start)..(global_offset + end),
                    units,
                    positioned,
                    normalized,
                    alt_units: std::mem::take(&mut alt_units),
                }));
            }
        }
    }
}

fn merge_diagnostics(dst: &mut Diagnostics, src: Diagnostics, cluster_offset: usize) {
    dst.accumulate(&src);
    for mut issue in src.issues {
        match &mut issue {
            DiagnosticIssue::NotDef { cluster, .. }
            | DiagnosticIssue::InvalidGlyph { cluster, .. }
            | DiagnosticIssue::UnmappedGlyph { cluster, .. }
            | DiagnosticIssue::ChainPositionBreak { cluster, .. }
            | DiagnosticIssue::NormalizationFallback { cluster, .. } => {
                *cluster += cluster_offset;
            }
        }
        dst.issues.push(issue);
    }
}
