//! Font-driven shaping engine (`FontShaper`) producing `PositionedWrittenUnit`, `WrittenUnit`,
//! and canonical UTN #57 Unicode text.
//!
//! 通用字体塑形引擎（`FontShaper`），统一支持产出 `PositionedWrittenUnit`、`WrittenUnit`
//! 以及标准 UTN #57 Unicode 文本，并内建错码与位置连写自检。
//!
//! # Pipeline / 管线
//!
//! 1. **Tokenize** (`font.rs` / `builtin.rs`): each backend splits the input into passthrough
//!    text and Mongolian *runs* made of tokens — letters (four positional unit lists, a
//!    "starts a new sub-chain" flag, an optional inherent defect) and controls (`Mvs`, `Nirugu`,
//!    `Zwnj`). Backends know nothing about positions or validation.
//! 2. **Finish each run** (`run.rs`, `write_run`): merge controls → cut letters into sub-chains
//!    → decide whether each joins its neighbours (`Nirugu` next to it, or a `ZWJ` between) →
//!    pick units by position → validate → write → drop redundant / dangling `Mvs`.
//! 3. **Render** (this file, `FontShaper::render`): the four public outputs share one walk over
//!    the segments; each asks for exactly what it needs (canonical units and/or normalized text).
//!
//! 管线：① 分词（`font.rs` / `builtin.rs`）：各后端把输入切成透传文本与由 token 组成的蒙文 run，
//! 字母带四个位置的 units、“开始新子链”标志与可选的固有缺陷，控制符只有 `Mvs`、`Nirugu`、`Zwnj`，
//! 后端不涉及位置与校验。② run 收尾（`run.rs` 的 `write_run`）：合并控制符 → 切子链 → 判断左右是否相连
//! （相邻 `Nirugu` 或夹着 `ZWJ`）→ 按位置取 units → 校验 → 写出 → 清理多余或悬空的 `Mvs`。
//! ③ 输出（本文件的 `FontShaper::render`）：四种公开输出共用同一次 segments 遍历，各取所需。
//!
//! Data hierarchy: input text is split into Mongolian and non-Mongolian `Segment`s → each
//! contiguous Mongolian stretch is a `Run` → backends tokenize a `Run` into `Token`s
//! (controls + `Letter`s) → finishing groups uninterrupted `Letter`s into joined `Chain`s →
//! each `Letter`'s position in its `Chain` selects from its four-position `Slots` table to
//! emit the final UTN #57 written units.
//!
//! 整段文本先按蒙文/非蒙文切成 `Segment` → 每段连续蒙文是一个 `Run` → 后端把 `Run` 拆成一串
//! `Token`（控制符 + `Letter`）→ 结算时把连续不断笔的 `Letter` 聚成一条条 `Chain` → 按每个
//! `Letter` 在 `Chain` 里的位置去查它的 `Slots` 四格表，拿出最终的 UTN #57 字形单元。

mod builtin;
mod font;
mod run;

use std::path::Path;
use std::sync::OnceLock;

use harfrust::{Direction, Font, Language, Script, ShapePlan};
use mongol_norm::{Locale, PositionedWrittenUnit, Shaper, WrittenUnit};
use serde::{Deserialize, Serialize};

use crate::error::{DiagnosticIssue, Diagnostics, Error};
use crate::profile::{
    compile_profile_for_font, extract_font_identity_name, CompiledGlyph, EncodingClass, FontProfile,
};
use font::FontBackedShaper;
use run::{Segment, TextAnalysis};

pub(crate) use builtin::{menk_word_units, zcode_word_units};
pub(crate) use font::mongolian_buffer;

/// Shared zero-dependency `mongol-norm` rule shaper/normalizer instance.
/// 进程级共享的 `mongol-norm` 纯规则规范化器实例。
pub fn utn57_shaper() -> &'static Shaper {
    static SHAPER: OnceLock<Shaper> = OnceLock::new();
    SHAPER.get_or_init(|| Shaper::new(Locale::Mng))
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

/// Glyph-level debug record emitted by [`FontShaper::shape_glyphs`].
/// [`FontShaper::shape_glyphs`] 返回的底层单字形调试记录。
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

enum ShaperBackend {
    Font(Box<FontBackedShaper>),
    BuiltinMenkPua,
    BuiltinZCode,
}

/// Universal Mongolian shaper & UTN #57 normalizer supporting external fonts via [`FontProfile`]
/// as well as built-in zero-font Menksoft PUA and ZCode/Z52 backends (`Send + Sync`).
///
/// 通用蒙古文塑形与 UTN #57 规范化器，支持外部字体 + [`FontProfile`] 及内置免字体
/// 蒙科立私用区 / ZCode 后端（线程安全 `Send + Sync`）。
pub struct FontShaper {
    backend: ShaperBackend,
    font_name: String,
    profile_id: String,
    encoding_class: EncodingClass,
    bound_rule_count: usize,
}

impl FontShaper {
    /// Built-in zero-font Menksoft PUA (`U+E234..=U+E34F`) shaper.
    /// 内置免字体蒙科立私用区（`U+E234..=U+E34F`）直转塑形器。
    pub fn builtin_menk_pua() -> Self {
        Self {
            backend: ShaperBackend::BuiltinMenkPua,
            font_name: "builtin:menk-pua".to_owned(),
            profile_id: "menk-pua".to_owned(),
            encoding_class: EncodingClass::Pua,
            bound_rule_count: 284,
        }
    }

    /// Shorthand alias for [`FontShaper::builtin_menk_pua`].
    /// [`FontShaper::builtin_menk_pua`] 的简写别名。
    pub fn menk_pua() -> Self {
        Self::builtin_menk_pua()
    }

    /// Built-in zero-font ZCode / Z52 (`U+1865..=U+18AA` + `U+184F..=U+1863`) shaper.
    /// 内置免字体 ZCode / Z52（52 字形码位 + 21 重载标点码位）直转塑形器。
    pub fn builtin_zcode() -> Self {
        Self {
            backend: ShaperBackend::BuiltinZCode,
            font_name: "builtin:zcode".to_owned(),
            profile_id: "zcode".to_owned(),
            encoding_class: EncodingClass::Z52,
            bound_rule_count: 73,
        }
    }

    /// Alias for [`FontShaper::builtin_zcode`].
    /// [`FontShaper::builtin_zcode`] 的别名。
    pub fn builtin_z52() -> Self {
        Self::builtin_zcode()
    }

    /// Shorthand alias for [`FontShaper::builtin_zcode`].
    /// [`FontShaper::builtin_zcode`] 的简写别名。
    pub fn zcode() -> Self {
        Self::builtin_zcode()
    }

    /// Build a [`FontShaper`] from in-memory `.ttf` / `.otf` / `.ttc` bytes and a [`FontProfile`].
    /// 从内存中的 `.ttf` / `.otf` / `.ttc` 字节切片与 [`FontProfile`] 构建 [`FontShaper`]。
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

    /// Build a [`FontShaper`] from font file path and [`FontProfile`].
    /// 从磁盘字体文件路径与 [`FontProfile`] 构建 [`FontShaper`]。
    pub fn from_path(
        font_path: impl AsRef<Path>,
        face_index: u32,
        profile: &FontProfile,
    ) -> Result<Self, Error> {
        let bytes = std::fs::read(font_path)?;
        Self::from_bytes(bytes, face_index, profile)
    }

    /// Build a [`FontShaper`] from an already-parsed `harfrust::Font`.
    /// 从已解析的 `harfrust::Font` 实例构建 [`FontShaper`]。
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
            backend: ShaperBackend::Font(Box::new(FontBackedShaper { font, plan, table })),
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
        match &self.backend {
            ShaperBackend::Font(fb) => Some(&fb.font),
            ShaperBackend::BuiltinMenkPua | ShaperBackend::BuiltinZCode => None,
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
        match &self.backend {
            ShaperBackend::Font(fb) => font::glyph_records(fb, &chars),
            ShaperBackend::BuiltinMenkPua => Ok(builtin::menk_glyph_records(&chars)),
            ShaperBackend::BuiltinZCode => Ok(builtin::zcode_glyph_records(&chars)),
        }
    }

    /// Output 1: Shape `text` into [`PositionedWrittenUnit`] records (flattened across Mongolian runs).
    /// 输出格式 1：将输入文本塑形为 [`PositionedWrittenUnit`] 序列（自动拆解合字、校验词串连写位置并合并冗余控制符）。
    pub fn shape_positioned(
        &self,
        text: &str,
    ) -> Result<ShapedOutput<Vec<PositionedWrittenUnit>>, Error> {
        let analysis = self.analyze(text, true, Render::default())?;
        let value = analysis
            .segments
            .into_iter()
            .filter_map(Segment::into_run)
            .flat_map(|run| run.units)
            .collect();
        Ok(ShapedOutput {
            value,
            diagnostics: analysis.diagnostics,
        })
    }

    /// Output 2: Shape `text` into canonical [`WrittenUnit`] sequences (matching `mongol-norm`'s contract).
    /// 输出格式 2：将输入文本塑形为标准 [`WrittenUnit`] 序列（与 `mongol-norm` 输出契约对齐）。
    pub fn shape_units(&self, text: &str) -> Result<ShapedOutput<Vec<WrittenUnit>>, Error> {
        let analysis = self.analyze(text, true, Render::canonical())?;
        let value = analysis
            .segments
            .into_iter()
            .filter_map(Segment::into_run)
            .flat_map(|run| run.canonical)
            .collect();
        Ok(ShapedOutput {
            value,
            diagnostics: analysis.diagnostics,
        })
    }

    /// Convenience helper formatting [`FontShaper::shape_units`] with `+`, preserving passthrough spans.
    /// 便捷输出函数：将每个词段的 `WrittenUnit` 用 `+` 连接，多词之间保留透传片段。
    pub fn shape_units_str(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        let analysis = self.analyze(text, true, Render::canonical())?;
        let mut value = String::with_capacity(text.len() * 2);
        for segment in &analysis.segments {
            match segment {
                Segment::Passthrough(s) => value.push_str(s),
                Segment::Run(run) => {
                    for (i, unit) in run.canonical.iter().enumerate() {
                        if i > 0 {
                            value.push('+');
                        }
                        value.push_str(unit.as_str());
                    }
                }
            }
        }
        Ok(ShapedOutput {
            value,
            diagnostics: analysis.diagnostics,
        })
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
        let analysis = self.analyze(text, keep_detail, Render::text())?;
        let mut value = String::with_capacity(text.len());
        for segment in &analysis.segments {
            match segment {
                Segment::Passthrough(s) => value.push_str(s),
                Segment::Run(run) => value.push_str(&run.text),
            }
        }
        Ok(ShapedOutput {
            value,
            diagnostics: analysis.diagnostics,
        })
    }

    /// Steps 1–3 of the pipeline: tokenize with the backend, finish runs, render what `render` asks.
    /// 管线第 1–3 步：由后端分词、run 收尾、按 `render` 的要求输出。
    fn analyze(
        &self,
        text: &str,
        keep_detail: bool,
        render: Render,
    ) -> Result<TextAnalysis, Error> {
        let mut analysis = match &self.backend {
            ShaperBackend::Font(fb) => font::analyze(fb, self.encoding_class, text, keep_detail)?,
            ShaperBackend::BuiltinMenkPua => builtin::analyze_menk(text, keep_detail),
            ShaperBackend::BuiltinZCode => builtin::analyze_zcode(text, keep_detail),
        };
        analysis.render(render);
        Ok(analysis)
    }
}

/// Which outputs each Mongolian run is rendered into besides its positioned units. Asking for
/// both reuses one analysis for canonical units and normalized text.
///
/// 除带位置的 units 外，每个蒙文 run 还要输出什么。两者同时要求时，共用同一次分析得到
/// canonical units 与规范化文本。
#[derive(Clone, Copy, Default)]
struct Render {
    canonical: bool,
    text: bool,
}

impl Render {
    fn canonical() -> Self {
        Self {
            canonical: true,
            text: false,
        }
    }

    fn text() -> Self {
        Self {
            canonical: false,
            text: true,
        }
    }
}

impl TextAnalysis {
    /// The one walk over the segments shared by all outputs. Normalization failures are reported
    /// here: `canonical` reports as soon as the positioned form fails (and falls back to plain
    /// units); `text` reports only when both the positioned and the plain form fail (and falls
    /// back to the source text).
    ///
    /// 所有输出共用的唯一一次 segments 遍历，规范化失败在此报告：`canonical` 在带位置形式失败时即报告
    /// 并回退为无位置 units；`text` 仅在带位置与无位置形式都失败时报告并回退为原文。
    fn render(&mut self, render: Render) {
        let shaper = utn57_shaper();
        for segment in &mut self.segments {
            let Segment::Run(run) = segment else {
                continue;
            };
            if render.canonical {
                run.canonical = match shaper.canonical_positioned_units(&run.units) {
                    Ok(canonical) => canonical,
                    Err(err) => {
                        self.diagnostics.push(
                            DiagnosticIssue::NormalizationFallback {
                                cluster: run.start,
                                detail: err.to_string(),
                            },
                            true,
                        );
                        shaper.canonical_units(&plain_units(&run.units))
                    }
                };
            }
            if render.text {
                run.text = match shaper
                    .normalize_positioned_written_units(&run.units)
                    .or_else(|_| shaper.normalize_written_units(&plain_units(&run.units)))
                {
                    Ok(text) => text,
                    Err(err) => {
                        let detail = if self.keep_detail {
                            err.to_string()
                        } else {
                            String::new()
                        };
                        self.diagnostics.push(
                            DiagnosticIssue::NormalizationFallback {
                                cluster: run.start,
                                detail,
                            },
                            self.keep_detail,
                        );
                        self.chars[run.start..run.end].iter().collect()
                    }
                };
            }
        }
    }
}

fn plain_units(units: &[PositionedWrittenUnit]) -> Vec<WrittenUnit> {
    units.iter().map(|u| u.unit).collect()
}
