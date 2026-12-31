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
//! Menk/ZCode punctuation, digits including `᠐–᠙`, non-Mongolian or unsupported text, detached
//! trailing `U+202F`, or font-level `.notdef`) or `Run::Mongolian { start, end, units }` (a
//! contiguous Mongolian stretch not broken by spaces, digits, or punctuation — usually a single
//! word, including any `MVS`/`NNBSP`/`U+E263`-joined suffix, `Nirugu`, and in Unicode fonts
//! `FVS1–FVS4`/`ZWNJ`/`ZWJ`). Each engine is **strictly positive**: it only claims its own
//! supported characters (recording `handled[idx] = true`) and passes everything else through
//! verbatim with zero `NotDef`; cross-encoding `NotDef` is computed by [`crate::ShaperPool`] from
//! the union of `handled` bitmaps across all candidates in the pool.
//!
//! 数据层级：整段文本切分为一串 `Run`，每个 `Run` 本身要么是 `Run::Passthrough(String)`（空格、
//! 标点含蒙文 `᠀–᠉` 及映射后的蒙科立/ZCode 标点、数字含 `᠐–᠙`、非蒙文或当前引擎不支持的文本、
//! 从词尾拆出的独立 `U+202F` 或字体级 `.notdef`），要么是 `Run::Mongolian { start, end, units }`
//! （不被空格、数字或标点打断的连续蒙文片段——通常对应单个词，含 `MVS`/`NNBSP`/`U+E263` 连接的
//! 后缀、`Nirugu`，以及 Unicode 字体中的 `FVS1–FVS4`/`ZWNJ`/`ZWJ`）。各引擎严格遵循**正向认领**
//! 原则：只认领自己支持的字符（置位 `handled[idx] = true`），其余一律原样透传且单引擎不报 `NotDef`；
//! 跨编码 `NotDef` 由 [`crate::ShaperPool`] 根据池内所有候选的 `handled` 并集统一判定。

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
    compile_profile_for_font, extract_font_identity_name, CompiledGlyph, FontProfile,
};
use builtin::BuiltinTable;
use font::CompiledFont;
use run::RunBuilder;

pub(crate) use font::{mongolian_buffer, FvsObservations};
pub(crate) use run::Run;

/// Mongolian Birga (`U+1800`, `᠀`) / 蒙古文起首符 Birga（`U+1800`）。
pub(crate) const BIRGA: char = '\u{1800}';
/// Mongolian Nirugu / spine extender (`U+180A`, `᠊`) / 蒙古文延音符 Nirugu（`U+180A`）。
pub(crate) const NIRUGU: char = '\u{180A}';
/// Mongolian Free Variation Selector One (`U+180B`) / 蒙古文自由变体选择符 FVS1（`U+180B`）。
pub(crate) const FVS1: char = '\u{180B}';
/// Mongolian Free Variation Selector Two (`U+180C`) / 蒙古文自由变体选择符 FVS2（`U+180C`）。
pub(crate) const FVS2: char = '\u{180C}';
/// Mongolian Free Variation Selector Three (`U+180D`) / 蒙古文自由变体选择符 FVS3（`U+180D`）。
pub(crate) const FVS3: char = '\u{180D}';
/// Mongolian Vowel Separator (`U+180E`) / 蒙古文元音分隔符 MVS（`U+180E`）。
pub(crate) const MVS: char = '\u{180E}';
/// Mongolian Free Variation Selector Four (`U+180F`) / 蒙古文自由变体选择符 FVS4（`U+180F`）。
pub(crate) const FVS4: char = '\u{180F}';
/// Zero Width Non-Joiner (`U+200C`) / 零宽非连接符 ZWNJ（`U+200C`）。
pub(crate) const ZWNJ: char = '\u{200C}';
/// Zero Width Joiner (`U+200D`) / 零宽连接符 ZWJ（`U+200D`）。
pub(crate) const ZWJ: char = '\u{200D}';
/// Narrow No-Break Space (`U+202F`) / 窄不断行空格 NNBSP（`U+202F`）。
pub(crate) const NNBSP: char = '\u{202F}';

/// Returns `true` for Mongolian free variation selectors `FVS1–FVS4` (`U+180B..=U+180D`, `U+180F`).
/// 判断字符是否为蒙古文自由变体选择符 `FVS1–FVS4`（`U+180B..=U+180D`、`U+180F`）。
pub(crate) const fn is_fvs(ch: char) -> bool {
    matches!(ch, FVS1 | FVS2 | FVS3 | FVS4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShaperKind {
    Font,
    MenkPua,
    ZCode,
}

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

/// All three canonical shaping outputs produced in a single pass by [`Shaper::shape_all`].
/// [`Shaper::shape_all`] 单次塑形同时产出的三种标准输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapedAll {
    /// Positioned written units (same payload as [`Shaper::shape_positioned`]) / 带位置字形单元序列。
    pub positioned: Vec<PositionedWrittenUnit>,
    /// Canonical written units (same payload as [`Shaper::shape_units`]) / 标准字形单元序列。
    pub units: Vec<WrittenUnit>,
    /// Canonical UTN #57 normalized text (same payload as [`Shaper::normalize_text`]) / 标准 UTN #57 规范化文本。
    pub normalized: String,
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

/// Universal Mongolian shaper & UTN #57 normalizer supporting external Unicode Mongolian fonts
/// via [`FontProfile`] as well as built-in zero-font Menksoft PUA and ZCode/Z52 engines
/// (`Send + Sync`).
///
/// 通用蒙古文塑形与 UTN #57 规范化器，支持外部 Unicode 蒙古文字体 + [`FontProfile`] 及内置免字体
/// 蒙科立私用区 / ZCode 引擎（线程安全 `Send + Sync`）。
pub struct Shaper {
    engine: Engine,
    font_name: String,
    profile_id: String,
    bound_rule_count: usize,
}

impl Shaper {
    /// Built-in UTN #57 shaper backed by `mongol-norm`'s bundled outline-stripped `hudum.otf`
    /// (`mongfontbuilder 0.15.4`, 976 glyphs) and [`FontProfile::builtin_utn57`].
    /// 内置 UTN #57 标准塑形器，直接加载 `mongol-norm` 内置无轮廓 `hudum.otf`
    /// （`mongfontbuilder 0.15.4`，976 字形）与 [`FontProfile::builtin_utn57`]。
    pub fn builtin_utn57() -> Self {
        let font = Font::new(mongol_norm::FontShaper::font_bytes(), 0)
            .expect("mongol-norm bundled hudum.otf must parse cleanly");
        Self::from_font(font, &FontProfile::builtin_utn57())
            .expect("built-in utn57 profile must compile against mongol-norm hudum.otf")
    }

    /// Shorthand alias for [`Shaper::builtin_utn57`].
    /// [`Shaper::builtin_utn57`] 的简写别名。
    pub fn utn57() -> Self {
        Self::builtin_utn57()
    }

    /// Built-in zero-font Menksoft PUA (`U+E234..=U+E34F`) shaper.
    /// 内置免字体蒙科立私用区（`U+E234..=U+E34F`）直转塑形器。
    pub fn builtin_menk_pua() -> Self {
        Self {
            engine: Engine::MenkPua,
            font_name: "builtin:menk-pua".to_owned(),
            profile_id: "menk-pua".to_owned(),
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

    /// Build a [`Shaper`] from in-memory `.ttf` / `.otf` / `.ttc` bytes and a Unicode [`FontProfile`].
    /// 从内存中的 `.ttf` / `.otf` / `.ttc` 字节切片与 Unicode [`FontProfile`] 构建 [`Shaper`]。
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

    /// Build a [`Shaper`] from font file path and Unicode [`FontProfile`].
    /// 从磁盘字体文件路径与 Unicode [`FontProfile`] 构建 [`Shaper`]。
    pub fn from_path(
        font_path: impl AsRef<Path>,
        face_index: u32,
        profile: &FontProfile,
    ) -> Result<Self, Error> {
        let bytes = std::fs::read(font_path)?;
        Self::from_bytes(bytes, face_index, profile)
    }

    /// Build a [`Shaper`] from an already-parsed `harfrust::Font` and Unicode [`FontProfile`].
    /// 从已解析的 `harfrust::Font` 实例与 Unicode [`FontProfile`] 构建 [`Shaper`]。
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
        let valid_fvs_gids = font::find_valid_fvs_gids(&font, profile);
        Ok(Self {
            engine: Engine::Font(Box::new(CompiledFont {
                font,
                plan,
                table,
                valid_fvs_gids,
            })),
            font_name,
            profile_id: profile.id.clone(),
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

    /// Number of glyph/codepoint slots matched by this shaper.
    /// 当前塑形器命中绑定的字形或码位数量。
    pub fn bound_rule_count(&self) -> usize {
        self.bound_rule_count
    }

    /// Underlying engine kind for [`crate::ShaperPool`] routing.
    pub(crate) fn kind(&self) -> ShaperKind {
        match &self.engine {
            Engine::Font(_) => ShaperKind::Font,
            Engine::MenkPua => ShaperKind::MenkPua,
            Engine::ZCode => ShaperKind::ZCode,
        }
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
        let (runs, diagnostics, _) = self.runs(&chars, true)?;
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
        let (runs, mut diagnostics, _) = self.runs(&chars, true)?;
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
        let (runs, mut diagnostics, _) = self.runs(&chars, true)?;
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
        let chars: Vec<char> = text.chars().collect();
        let (runs, mut diagnostics, _) = self.runs(&chars, true)?;
        let mut value = String::with_capacity(chars.len() * 3);
        for run in &runs {
            match run {
                Run::Passthrough(s) => value.push_str(s),
                Run::Mongolian { start, end, units } => {
                    normalize_mongolian_run(
                        &chars,
                        *start,
                        *end,
                        units,
                        &mut value,
                        Some(&mut diagnostics),
                        true,
                    );
                }
            }
        }
        Ok(ShapedOutput { value, diagnostics })
    }

    /// Single-pass output producing [`ShapedAll`] (`positioned`, `units`, and `normalized`)
    /// together with [`Diagnostics`] from one shaping pass.
    ///
    /// 单次塑形输出：仅执行一次底层塑形，同时产出带位置单元（`positioned`）、标准字形单元
    /// （`units`）、标准 UTN #57 文本（`normalized`）及完整 [`Diagnostics`] 诊断报告。
    pub fn shape_all(&self, text: &str) -> Result<ShapedOutput<ShapedAll>, Error> {
        let chars: Vec<char> = text.chars().collect();
        let (runs, mut diagnostics, _) = self.runs(&chars, true)?;
        let mut positioned = Vec::new();
        let mut units = Vec::new();
        let mut normalized = String::with_capacity(chars.len() * 3);
        for run in &runs {
            match run {
                Run::Passthrough(s) => normalized.push_str(s),
                Run::Mongolian {
                    start,
                    end,
                    units: run_units,
                } => {
                    positioned.extend_from_slice(run_units);
                    let fallbacks_before = diagnostics.normalization_error_count;
                    units.extend(canonical_mongolian_run(*start, run_units, &mut diagnostics));
                    let record_norm_diag = (diagnostics.normalization_error_count
                        == fallbacks_before)
                        .then_some(&mut diagnostics);
                    normalize_mongolian_run(
                        &chars,
                        *start,
                        *end,
                        run_units,
                        &mut normalized,
                        record_norm_diag,
                        true,
                    );
                }
            }
        }
        Ok(ShapedOutput {
            value: ShapedAll {
                positioned,
                units,
                normalized,
            },
            diagnostics,
        })
    }

    /// Pool evaluation helper: run steps 1–2 of the shaping pipeline with optional per-FVS
    /// observations for [`crate::ShaperPool`].
    ///
    /// 供 [`crate::ShaperPool`] 使用的单次塑形入口：执行管线第 1–2 步并按需收集逐 FVS 观测信息。
    pub(crate) fn runs_with_fvs(
        &self,
        chars: &[char],
        keep_detail: bool,
        fvs_obs: Option<&mut FvsObservations>,
    ) -> Result<(Vec<Run>, Diagnostics), Error> {
        if chars.is_empty() {
            return Ok((Vec::new(), Diagnostics::default()));
        }
        let mut builder = RunBuilder::new(chars, keep_detail);
        match &self.engine {
            Engine::Font(cf) => font::tokenize(cf, chars, &mut builder, fvs_obs)?,
            Engine::MenkPua => self.tokenize_builtin::<menk_pua::MenkPua>(chars, &mut builder),
            Engine::ZCode => self.tokenize_builtin::<zcode::ZCode>(chars, &mut builder),
        }
        let (runs, diagnostics, _) = builder.finish();
        Ok((runs, diagnostics))
    }

    /// Steps 1–2 of the pipeline: tokenize with the engine and finish each Mongolian run,
    /// returning `(runs, diagnostics, handled)`.
    /// 管线第 1–2 步：由引擎分词并完成每段蒙文 run 的收尾，返回 `(runs, diagnostics, handled)`。
    fn runs(
        &self,
        chars: &[char],
        keep_detail: bool,
    ) -> Result<(Vec<Run>, Diagnostics, Vec<bool>), Error> {
        if chars.is_empty() {
            return Ok((Vec::new(), Diagnostics::default(), Vec::new()));
        }
        let mut builder = RunBuilder::new(chars, keep_detail);
        match &self.engine {
            Engine::Font(cf) => font::tokenize(cf, chars, &mut builder, None)?,
            Engine::MenkPua => self.tokenize_builtin::<menk_pua::MenkPua>(chars, &mut builder),
            Engine::ZCode => self.tokenize_builtin::<zcode::ZCode>(chars, &mut builder),
        }
        Ok(builder.finish())
    }

    fn tokenize_builtin<B: BuiltinTable>(&self, chars: &[char], builder: &mut RunBuilder<'_>) {
        let mut table = B::default();
        for (idx, &ch) in chars.iter().enumerate() {
            table.step(idx, ch, builder);
        }
    }

    fn builtin_glyph_records<B: BuiltinTable>(&self, chars: &[char]) -> Vec<ShapedGlyphRecord> {
        chars
            .iter()
            .enumerate()
            .map(|(idx, &ch)| {
                let (glyph_name, entry) = B::describe(ch);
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

pub(crate) fn canonical_mongolian_run(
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

pub(crate) fn normalize_mongolian_run(
    chars: &[char],
    start: usize,
    end: usize,
    units: &[PositionedWrittenUnit],
    out: &mut String,
    diagnostics: Option<&mut Diagnostics>,
    keep_detail: bool,
) {
    let shaper = utn57_shaper();
    match shaper
        .normalize_positioned_written_units(units)
        .or_else(|_| shaper.normalize_written_units(&plain_units(units)))
    {
        Ok(normalized) => out.push_str(&normalized),
        Err(err) => {
            if let Some(diagnostics) = diagnostics {
                let detail = if keep_detail {
                    err.to_string()
                } else {
                    String::new()
                };
                diagnostics.push(
                    DiagnosticIssue::NormalizationFallback {
                        cluster: start,
                        detail,
                    },
                    keep_detail,
                );
            }
            out.extend(&chars[start..end]);
        }
    }
}

fn plain_units(units: &[PositionedWrittenUnit]) -> Vec<WrittenUnit> {
    units.iter().map(|u| u.unit).collect()
}
