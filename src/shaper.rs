//! Font-driven shaping engine (`Shaper`) producing `PositionedWrittenUnit`, `WrittenUnit`,
//! and canonical UTN #57 Unicode text.
//!
//! 通用字体塑形引擎（`Shaper`），统一支持产出 `PositionedWrittenUnit`、`WrittenUnit`
//! 以及标准 UTN #57 Unicode 文本，并内建错码与位置连写自检。
//!
//! # Pipeline / 管线
//!
//! 1. **Tokenize** (`font.rs` / `builtin.rs` + `menk_pua.rs`, `zcode.rs`): each `Engine` splits the
//!    input into `Run`s — either `Run::Passthrough(String)` or a pending Mongolian run of `Token`s:
//!    `Letter`s (carrying `joins_left` and `joins_right`, including `Nirugu` writing
//!    `Nirugu:Control`) and `Mvs`. All three zero-width format characters (`FVS1–FVS4`, `ZWNJ`,
//!    `ZWJ`) stay silently inside the run's source `chars` range and never enter `Token`; `font.rs`
//!    folds `ZWNJ` / `ZWJ` directly into each `Letter`'s `joins_left` / `joins_right` flags.
//!    Engines know nothing about positions or validation.
//! 2. **Finish each Mongolian run** (`run.rs`, `write_mongolian_run`): walk `tokens` once — write
//!    `Mvs` as-is; for each `Letter`, pick units directly via
//!    `slot_position(joins_left, joins_right)`, report defects, run local start / adjacent-pair /
//!    end validations, and write — then drop redundant / dangling `Mvs`, yielding
//!    `Run::Mongolian { start, end, units }`.
//! 3. **Emit** (this file): each output method walks `runs` once directly, emitting positioned
//!    units, canonical units, or normalized UTN #57 text.
//!
//! 管线：① 分词（`font.rs` / `builtin.rs` + `menk_pua.rs`、`zcode.rs`）：各引擎（`Engine`）把输入切成
//! 一串 `Run`——要么是 `Run::Passthrough(String)`，要么是由 `Token` 组成的待收尾蒙文 run：`Token`
//! 只有 `Letter`（携带 `joins_left` / `joins_right`，含写出 `Nirugu:Control` 的 `Nirugu`）和 `Mvs`；
//! 三个零宽格式控制符（`FVS1–FVS4`、`ZWNJ`、`ZWJ`）均不进入 `Token`，静默保留在 run 的源 `chars`
//! 范围内，由 `font.rs` 直接折算为相邻 `Letter` 的 `joins_left` / `joins_right`。引擎不涉及位置与校验。
//! ② 蒙文 run 收尾（`run.rs` 的 `write_mongolian_run`）：单次遍历 `tokens`——`Mvs` 照写；每个 `Letter`
//! 直接按 `slot_position(joins_left, joins_right)` 查四格 `Slots` 表取 units、报告缺陷并执行局部首形 /
//! 相邻连写 / 尾形校验后写出——最后清理多余或悬空的 `Mvs`，得到 `Run::Mongolian { start, end, units }`。
//! ③ 输出（本文件）：各公开输出方法直接单次遍历 `runs`，按需产出带位置 units、标准 units 或规范化文本。
//!
//! Data hierarchy: input text is split into `Run`s where each `Run` is itself either
//! `Run::Passthrough(String)` (spaces, punctuation including Mongolian `᠀–᠉` and mapped
//! Menk/ZCode punctuation, digits including `᠐–᠙`, non-Mongolian text, detached trailing
//! `U+202F`, or `NotDef`) or `Run::Mongolian { start, end, units }` (a contiguous Mongolian
//! stretch not broken by spaces, digits, or punctuation — usually a single word, including any
//! `MVS`/`NNBSP`/`U+E263`-joined suffix, `Nirugu`, and in Unicode fonts `FVS1–FVS4`/`ZWNJ`/`ZWJ`).
//! Inside a pending Mongolian run, engines emit `Token`s (`Letter` carrying
//! `joins_left`/`joins_right`, plus `Mvs`, keeping `FVS`/`ZWNJ`/`ZWJ` out of `Token`) →
//! `write_mongolian_run` selects each `Letter`'s units directly from its four-position `Slots`
//! table via `joins_left`/`joins_right` to finish `Run::Mongolian` UTN #57 written units → each
//! output method walks `runs` once directly.
//!
//! 数据层级：整段文本切分为一串 `Run`，每个 `Run` 本身要么是 `Run::Passthrough(String)`（空格、
//! 标点含蒙文 `᠀–᠉` 及映射后的蒙科立/ZCode 标点、数字含 `᠐–᠙`、非蒙文文本、从词尾拆出的独立
//! `U+202F` 或 `NotDef`），要么是 `Run::Mongolian { start, end, units }`（不被空格、数字或标点打断的
//! 连续蒙文片段——通常对应单个词，含 `MVS`/`NNBSP`/`U+E263` 连接的后缀、`Nirugu`，以及 Unicode
//! 字体中的 `FVS1–FVS4`/`ZWNJ`/`ZWJ`）。在待收尾的蒙文 run 内，引擎产出 `Token`（带
//! `joins_left`/`joins_right` 的 `Letter` + `Mvs`，`FVS`/`ZWNJ`/`ZWJ` 均不进入 `Token`）→
//! `write_mongolian_run` 直接按 `joins_left`/`joins_right` 查每个 `Letter` 的四格 `Slots` 表，生成
//! `Run::Mongolian` 的 UTN #57 字形单元 → 各输出方法直接单次遍历 `runs`。

mod builtin;
mod font;
pub mod menk_pua;
mod run;
pub mod zcode;

use std::path::Path;
use std::sync::OnceLock;

use harfrust::{Direction, Font, Language, Script, ShapePlan};
use mongol_norm::{Locale, PositionedWrittenUnit, Shaper as Utn57Shaper, WrittenUnit};
use serde::{Deserialize, Serialize};

use crate::error::{DiagnosticIssue, Diagnostics, Error};
use crate::profile::{
    compile_profile_for_font, extract_font_identity_name, CompiledGlyph, EncodingClass, FontProfile,
};
use builtin::BuiltinTable;
use font::CompiledFont;
use menk_pua::menk_pua_punctuation;
use run::{Run, RunBuilder};
use zcode::zcode_punctuation;

pub(crate) use font::mongolian_buffer;

/// Shared zero-dependency `mongol-norm` rule shaper/normalizer instance.
/// 进程级共享的 `mongol-norm` 纯规则规范化器实例。
pub fn utn57_shaper() -> &'static Utn57Shaper {
    static SHAPER: OnceLock<Utn57Shaper> = OnceLock::new();
    SHAPER.get_or_init(|| Utn57Shaper::new(Locale::Mng))
}

/// Shared fixed BCP-47 Mongolian language tag (`"mn"` -> OpenType `MNG `) for `harfrust`.
/// 进程级共享的传统蒙古文 BCP-47 语言标签（`"mn"`，对应 OpenType `MNG `）。
pub(crate) fn mng_language() -> &'static Language {
    static LANG: OnceLock<Language> = OnceLock::new();
    LANG.get_or_init(|| Language::new("mn").expect("valid BCP-47 tag"))
}

/// Container pairing a shaped output value with its shaping [`Diagnostics`].
/// 塑形输出结果及其伴随的 [`Diagnostics`] 诊断报告。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapedOutput<T> {
    /// Primary output payload / 塑形主输出结果。
    pub value: T,
    /// Diagnostics collected during shaping / 塑形过程中收集的错码与连写诊断报告。
    pub diagnostics: Diagnostics,
}

/// Glyph-level debug record emitted by [`Shaper::shape_glyphs`].
/// [`Shaper::shape_glyphs`] 返回的底层单字形调试记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapedGlyphRecord {
    /// Glyph ID in the font / 字体中的 Glyph ID。
    pub glyph_id: u16,
    /// Optional `post` / `CFF` glyph name / 可选的字形名称。
    pub glyph_name: Option<String>,
    /// Character cluster index in the input / 对应的输入字符索引。
    pub cluster: usize,
    /// Original character at `cluster` / 该位置的原始字符。
    pub ch: char,
    /// Compiled semantic entry / 该字形编译后的语义动作。
    pub entry: CompiledGlyph,
}

enum Engine {
    Font(Box<CompiledFont>),
    MenkPua,
    ZCode,
}

/// Universal Mongolian shaper & UTN #57 normalizer supporting external fonts via [`FontProfile`]
/// as well as built-in zero-font Menksoft PUA and ZCode/Z52 engines (`Send + Sync`).
///
/// 通用蒙古文塑形与 UTN #57 规范化器，支持外部字体 + [`FontProfile`] 及内置免字体
/// 蒙科立私用区 / ZCode 引擎（线程安全 `Send + Sync`）。
pub struct Shaper {
    engine: Engine,
    font_name: String,
    profile_id: String,
    encoding_class: EncodingClass,
    bound_rule_count: usize,
}

impl Shaper {
    /// Built-in zero-font Menksoft PUA (`U+E234..=U+E34F`) shaper.
    /// 内置免字体蒙科立私用区（`U+E234..=U+E34F`）直转塑形器。
    pub fn builtin_menk_pua() -> Self {
        Self {
            engine: Engine::MenkPua,
            font_name: "builtin:menk-pua".to_owned(),
            profile_id: "menk-pua".to_owned(),
            encoding_class: EncodingClass::Pua,
            bound_rule_count: 284,
        }
    }

    /// Shorthand alias for [`Shaper::builtin_menk_pua`].
    /// [`Shaper::builtin_menk_pua`] 的简写别名。
    pub fn menk_pua() -> Self {
        Self::builtin_menk_pua()
    }

    /// Built-in zero-font ZCode / Z52 (`U+1865..=U+18AA` + `U+184F..=U+1863`) shaper.
    /// 内置免字体 ZCode / Z52（52 字形码位 + 21 重载标点码位）直转塑形器。
    pub fn builtin_zcode() -> Self {
        Self {
            engine: Engine::ZCode,
            font_name: "builtin:zcode".to_owned(),
            profile_id: "zcode".to_owned(),
            encoding_class: EncodingClass::Z52,
            bound_rule_count: 73,
        }
    }

    /// Alias for [`Shaper::builtin_zcode`].
    /// [`Shaper::builtin_zcode`] 的别名。
    pub fn builtin_z52() -> Self {
        Self::builtin_zcode()
    }

    /// Shorthand alias for [`Shaper::builtin_zcode`].
    /// [`Shaper::builtin_zcode`] 的简写别名。
    pub fn zcode() -> Self {
        Self::builtin_zcode()
    }

    /// Build a [`Shaper`] from in-memory `.ttf` / `.otf` / `.ttc` bytes and a [`FontProfile`].
    /// 从内存中的 `.ttf` / `.otf` / `.ttc` 字节切片与 [`FontProfile`] 构建 [`Shaper`]。
    pub fn from_bytes(
        font_bytes: impl Into<Vec<u8>>,
        face_index: u32,
        profile: &FontProfile,
    ) -> Result<Self, Error> {
        let bytes: Vec<u8> = font_bytes.into();
        let font = Font::new(bytes, face_index).ok_or_else(|| {
            Error::InvalidFont(format!(
                "unsupported or corrupted SFNT/TTF/OTF font at face index {face_index}"
            ))
        })?;
        Self::from_font(font, profile)
    }

    /// Build a [`Shaper`] from font file path and [`FontProfile`].
    /// 从磁盘字体文件路径与 [`FontProfile`] 构建 [`Shaper`]。
    pub fn from_path(
        font_path: impl AsRef<Path>,
        face_index: u32,
        profile: &FontProfile,
    ) -> Result<Self, Error> {
        let bytes = std::fs::read(font_path)?;
        Self::from_bytes(bytes, face_index, profile)
    }

    /// Build a [`Shaper`] from an already-parsed `harfrust::Font`.
    /// 从已解析的 `harfrust::Font` 实例构建 [`Shaper`]。
    pub fn from_font(font: Font, profile: &FontProfile) -> Result<Self, Error> {
        let font_name = extract_font_identity_name(&font);
        let (table, bound_rule_count) = compile_profile_for_font(&font, profile)?;
        let plan = ShapePlan::new(
            &font,
            Direction::LeftToRight,
            Some(Script::MONGOLIAN),
            Some(mng_language()),
            &[],
        );
        Ok(Self {
            engine: Engine::Font(Box::new(CompiledFont { font, plan, table })),
            font_name,
            profile_id: profile.id.clone(),
            encoding_class: profile.encoding_class,
            bound_rule_count,
        })
    }

    /// Font internal PostScript/family name.
    /// 字体内部标识名称。
    pub fn font_name(&self) -> &str {
        &self.font_name
    }

    /// Profile identifier bound to this shaper.
    /// 当前绑定的家族 Profile ID。
    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }

    /// Encoding class of the bound profile.
    /// 当前绑定配置的编码类别。
    pub fn encoding_class(&self) -> EncodingClass {
        self.encoding_class
    }

    /// Number of glyph/codepoint slots matched by this shaper.
    /// 当前塑形器命中绑定的字形或码位数量。
    pub fn bound_rule_count(&self) -> usize {
        self.bound_rule_count
    }

    /// Underlying `harfrust::Font` reference (`None` for built-in zero-font shapers).
    /// 底层 `harfrust::Font` 引用（内置免字体塑形器返回 `None`）。
    pub fn font(&self) -> Option<&Font> {
        match &self.engine {
            Engine::Font(cf) => Some(&cf.font),
            Engine::MenkPua | Engine::ZCode => None,
        }
    }

    /// Low-level glyph view: runs `harfrust` (or built-in codepoint inspection) and attaches
    /// compiled rules to each output item.
    ///
    /// 底层字形视图：运行 `harfrust`（或内置逐码位解析）并返回每个输出字形及其语义规则。
    pub fn shape_glyphs(&self, text: &str) -> Result<Vec<ShapedGlyphRecord>, Error> {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return Ok(Vec::new());
        }
        match &self.engine {
            Engine::Font(cf) => font::glyph_records(cf, &chars),
            Engine::MenkPua => Ok(self.builtin_glyph_records::<menk_pua::MenkPua>(&chars)),
            Engine::ZCode => Ok(self.builtin_glyph_records::<zcode::ZCode>(&chars)),
        }
    }

    /// Output 1: Shape `text` into [`PositionedWrittenUnit`] records (flattened across Mongolian runs).
    /// 输出格式 1：将输入文本塑形为 [`PositionedWrittenUnit`] 序列（自动拆解合字、校验词串连写位置并合并冗余控制符）。
    pub fn shape_positioned(
        &self,
        text: &str,
    ) -> Result<ShapedOutput<Vec<PositionedWrittenUnit>>, Error> {
        let chars: Vec<char> = text.chars().collect();
        let (runs, diagnostics) = self.runs(&chars, true)?;
        let value = runs
            .into_iter()
            .filter_map(|run| match run {
                Run::Mongolian { units, .. } => Some(units),
                Run::Passthrough(_) => None,
            })
            .flatten()
            .collect();
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Output 2: Shape `text` into canonical [`WrittenUnit`] sequences (matching `mongol-norm`'s contract).
    /// 输出格式 2：将输入文本塑形为标准 [`WrittenUnit`] 序列（与 `mongol-norm` 输出契约对齐）。
    pub fn shape_units(&self, text: &str) -> Result<ShapedOutput<Vec<WrittenUnit>>, Error> {
        let chars: Vec<char> = text.chars().collect();
        let (runs, mut diagnostics) = self.runs(&chars, true)?;
        let value = runs
            .iter()
            .filter_map(|run| match run {
                Run::Mongolian { start, units, .. } => {
                    Some(canonical_mongolian_run(*start, units, &mut diagnostics))
                }
                Run::Passthrough(_) => None,
            })
            .flatten()
            .collect();
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Convenience helper formatting [`Shaper::shape_units`] with `+`, preserving passthrough spans.
    /// 便捷输出函数：将每个词段的 `WrittenUnit` 用 `+` 连接，多词之间保留透传片段。
    pub fn shape_units_str(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        let chars: Vec<char> = text.chars().collect();
        let (runs, mut diagnostics) = self.runs(&chars, true)?;
        let mut value = String::with_capacity(text.len() * 2);
        for run in &runs {
            match run {
                Run::Passthrough(s) => value.push_str(s),
                Run::Mongolian { start, units, .. } => {
                    for (i, unit) in canonical_mongolian_run(*start, units, &mut diagnostics)
                        .iter()
                        .enumerate()
                    {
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

    /// Output 3: Convert complete text into canonical UTN #57 Mongolian Unicode text, preserving
    /// non-Mongolian spans verbatim.
    ///
    /// 输出格式 3：将完整文本转换为标准 UTN #57 蒙古文 Unicode 文本，原样保留非蒙文片段。
    pub fn normalize_text(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        self.normalize(text, true)
    }

    /// Fast defect-only evaluation used during corpus-wide batch font detection (`keep_detail = false`).
    /// 语料级批量字体探测专用的快速评估接口（仅统计各项错码计数与归一化文本）。
    pub(crate) fn evaluate_fast(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        self.normalize(text, false)
    }

    fn normalize(&self, text: &str, keep_detail: bool) -> Result<ShapedOutput<String>, Error> {
        let chars: Vec<char> = text.chars().collect();
        let (runs, mut diagnostics) = self.runs(&chars, keep_detail)?;
        let shaper = utn57_shaper();
        let mut value = String::with_capacity(text.len());
        for run in &runs {
            match run {
                Run::Passthrough(s) => value.push_str(s),
                Run::Mongolian { start, end, units } => {
                    match shaper
                        .normalize_positioned_written_units(units)
                        .or_else(|_| shaper.normalize_written_units(&plain_units(units)))
                    {
                        Ok(normalized) => value.push_str(&normalized),
                        Err(err) => {
                            let detail = if keep_detail {
                                err.to_string()
                            } else {
                                String::new()
                            };
                            diagnostics.push(
                                DiagnosticIssue::NormalizationFallback {
                                    cluster: *start,
                                    detail,
                                },
                                keep_detail,
                            );
                            value.extend(&chars[*start..*end]);
                        }
                    }
                }
            }
        }
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Steps 1–2 of the pipeline: tokenize with the engine and finish each Mongolian run.
    /// 管线第 1–2 步：由引擎分词并完成每段蒙文 run 的收尾。
    fn runs(&self, chars: &[char], keep_detail: bool) -> Result<(Vec<Run>, Diagnostics), Error> {
        if chars.is_empty() {
            return Ok((Vec::new(), Diagnostics::default()));
        }
        let mut builder = RunBuilder::new(chars, keep_detail);
        match &self.engine {
            Engine::Font(cf) => font::tokenize(cf, self.encoding_class, chars, &mut builder)?,
            Engine::MenkPua => self.tokenize_builtin::<menk_pua::MenkPua>(chars, &mut builder),
            Engine::ZCode => self.tokenize_builtin::<zcode::ZCode>(chars, &mut builder),
        }
        Ok(builder.finish())
    }

    fn tokenize_builtin<B: BuiltinTable>(&self, chars: &[char], builder: &mut RunBuilder<'_>) {
        let mut table = B::default();
        for (idx, &ch) in chars.iter().enumerate() {
            if !table.step(idx, ch, builder) {
                if is_safe_external_passthrough(ch, self.encoding_class) {
                    builder.passthrough_char(ch);
                } else {
                    builder.not_def(idx, ch);
                }
            }
        }
    }

    fn builtin_glyph_records<B: BuiltinTable>(&self, chars: &[char]) -> Vec<ShapedGlyphRecord> {
        chars
            .iter()
            .enumerate()
            .map(|(idx, &ch)| {
                let (glyph_name, entry) = B::describe(ch).unwrap_or_else(|| {
                    let entry = if is_safe_external_passthrough(ch, self.encoding_class) {
                        CompiledGlyph::Passthrough
                    } else {
                        CompiledGlyph::NotDef
                    };
                    (None, entry)
                });
                ShapedGlyphRecord {
                    glyph_id: u16::try_from(ch as u32).unwrap_or(0),
                    glyph_name,
                    cluster: idx,
                    ch,
                    entry,
                }
            })
            .collect()
    }
}

/// Returns `true` when `ch` is clearly outside the active Mongolian encoding's code space.
/// 判断字符 `ch` 是否明确属于当前蒙文编码字形空间之外的常规透传字符。
pub(super) fn is_safe_external_passthrough(ch: char, encoding: EncodingClass) -> bool {
    let cp = ch as u32;
    if ch.is_whitespace() && cp != 0x180E && cp != 0x202F {
        return true;
    }
    // Standard Mongolian punctuation & digits (`U+1800..U+1806`, `U+1808..U+1809`, `U+1810..U+1819`),
    // plus `U+1807` on Z52 (which passes through all `U+1800..=U+1809`).
    if matches!(cp, 0x1800..=0x1806 | 0x1808..=0x1809 | 0x1810..=0x1819)
        || (encoding == EncodingClass::Z52 && cp == 0x1807)
    {
        return true;
    }
    !matches!(
        cp,
        0x1800..=0x18AF | 0x200C..=0x200D | 0x202F | 0xE000..=0xF8FF | 0xFEFF
    )
}

/// Translate an encoding-specific punctuation / non-letter codepoint to standard Unicode.
/// 将特定编码的标点/非字母码位还原为标准 Unicode 字符。
pub(super) const fn mapped_punctuation(ch: char, encoding: EncodingClass) -> Option<char> {
    match encoding {
        EncodingClass::Pua => menk_pua_punctuation(ch),
        EncodingClass::Z52 => zcode_punctuation(ch),
        EncodingClass::Unicode => None,
    }
}

fn canonical_mongolian_run(
    start: usize,
    units: &[PositionedWrittenUnit],
    diagnostics: &mut Diagnostics,
) -> Vec<WrittenUnit> {
    let shaper = utn57_shaper();
    match shaper.canonical_positioned_units(units) {
        Ok(canonical) => canonical,
        Err(err) => {
            diagnostics.push(
                DiagnosticIssue::NormalizationFallback {
                    cluster: start,
                    detail: err.to_string(),
                },
                true,
            );
            shaper.canonical_units(&plain_units(units))
        }
    }
}

fn plain_units(units: &[PositionedWrittenUnit]) -> Vec<WrittenUnit> {
    units.iter().map(|u| u.unit).collect()
}
