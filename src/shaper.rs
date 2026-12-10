//! Font-driven shaping engine (`FontShaper`) producing `PositionedWrittenUnit`, `WrittenUnit`,
//! and canonical UTN #57 Unicode text.
//!
//! 通用字体塑形引擎（`FontShaper`），统一支持产出 `PositionedWrittenUnit`、`WrittenUnit`
//! 以及标准 UTN #57 Unicode 文本，并内建错码与位置连写自检。

use std::path::Path;
use std::sync::OnceLock;

use harfrust::{
    shape, Buffer, BufferFlags, ClusterLevel, Direction, Font, Language, Script, ShapeOptions,
    ShapePlan, ShaperFont,
};
use mongol_norm::{Locale, Position, PositionedWrittenUnit, Shaper, UnitPosition, WrittenUnit};
use serde::{Deserialize, Serialize};

use crate::error::{DiagnosticIssue, Diagnostics, Error};
use crate::menk_pua::{
    is_menk_pua_nirugu, is_menk_pua_passthrough, menk_char_shapes, split_menk_char_subchains,
    MenkShape,
};
use crate::profile::{
    compile_profile_for_font, extract_font_identity_name, CompiledGlyph, EncodingClass, FontProfile,
};
use crate::zcode::{
    is_zcode_nirugu, is_zcode_punctuation, split_zcode_shape_subchains, zcode_punctuation,
    ZCodeChainItem, ZCodeShape,
};

/// Shared zero-dependency `mongol-norm` rule shaper/normalizer instance (`font` feature disabled).
/// 进程级共享的 `mongol-norm` 纯规则规范化器实例（不启用其内置 `font` 特性）。
pub fn utn57_shaper() -> &'static Shaper {
    static SHAPER: OnceLock<Shaper> = OnceLock::new();
    SHAPER.get_or_init(|| Shaper::new(Locale::Mng))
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

struct FontBackedShaper {
    font: Font,
    language: Option<Language>,
    plan: ShapePlan,
    table: Vec<CompiledGlyph>,
}

enum ShaperBackend {
    Font(Box<FontBackedShaper>),
    BuiltinMenkPua,
    BuiltinZCode,
}

/// Universal Mongolian shaper & UTN #57 normalizer (supporting both arbitrary `.ttf`/`.otf`/`.ttc`
/// external fonts via [`FontProfile`] and built-in zero-font Menksoft PUA conversion via
/// [`FontShaper::builtin_menk_pua`]).
///
/// Safe to share across threads (`Send + Sync`); cloning is cheap (`Arc`-backed `Font`).
///
/// 通用蒙古文塑形与 UTN #57 规范化器（同时支持任意外部字体 + [`FontProfile`] 以及无需字体/JSON 的内置蒙科立私用区 [`FontShaper::builtin_menk_pua`]）。
/// 线程安全（`Send + Sync`），底层共享字体表缓存。
pub struct FontShaper {
    backend: ShaperBackend,
    font_name: String,
    profile_id: String,
    encoding_class: EncodingClass,
    bound_rule_count: usize,
}

impl FontShaper {
    /// Built-in zero-font, zero-JSON Menksoft PUA (`U+E234..=U+E34F`) shaper powered directly by
    /// the [`menk_pua`](crate::menk_pua) (`menk-to-utn57`) conversion rules.
    ///
    /// 内置免字体、免 JSON 的蒙科立私用区（`U+E234..=U+E34F`）直转塑形器（基于 [`menk_pua`](crate::menk_pua) / `menk-to-utn57` 算法）。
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

    /// Built-in zero-font, zero-JSON ZCode / Z52 (`U+1865..=U+18AA` + `U+184F..=U+1863`) shaper
    /// powered directly by the [`zcode`](crate::zcode) 52-shape conversion rules.
    ///
    /// 内置免字体、免 JSON 的 ZCode / Z52（52 字形码位 + 21 重载标点码位）直转塑形器（基于 [`zcode`](crate::zcode) 模块）。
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
        let language = Language::new(&profile.language);
        let plan = ShapePlan::new(
            &font,
            Direction::LeftToRight,
            Some(Script::MONGOLIAN),
            language.as_ref(),
            &[],
        );
        Ok(Self {
            backend: ShaperBackend::Font(Box::new(FontBackedShaper {
                font,
                language,
                plan,
                table,
            })),
            font_name,
            profile_id: profile.id.clone(),
            encoding_class: profile.encoding_class,
            bound_rule_count,
        })
    }

    /// Font internal PostScript/family name (`"builtin:menk-pua"` for [`FontShaper::builtin_menk_pua`]).
    /// 字体内部标识名称（内置免字体蒙科立私用区返回 `"builtin:menk-pua"`）。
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
    /// 当前塑形器命中绑定的字形或私用区码位数量。
    pub fn bound_rule_count(&self) -> usize {
        self.bound_rule_count
    }

    /// Underlying `harfrust::Font` reference (`None` for [`FontShaper::builtin_menk_pua`]).
    /// 底层 `harfrust::Font` 引用（内置免字体蒙科立私用区返回 `None`）。
    pub fn font(&self) -> Option<&Font> {
        match &self.backend {
            ShaperBackend::Font(fb) => Some(&fb.font),
            ShaperBackend::BuiltinMenkPua | ShaperBackend::BuiltinZCode => None,
        }
    }

    /// Low-level glyph view: runs `harfrust` on `text` (or inspects per-codepoint Menk PUA shapes
    /// on [`FontShaper::builtin_menk_pua`]) and attaches compiled rules to each output item.
    ///
    /// 底层字形视图：使用 `harfrust`（或内置蒙科立 PUA 逐码位解析）返回每个输出字形及其语义规则。
    pub fn shape_glyphs(&self, text: &str) -> Result<Vec<ShapedGlyphRecord>, Error> {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return Ok(Vec::new());
        }
        match &self.backend {
            ShaperBackend::Font(fb) => {
                let raw_infos = Self::run_harfrust(fb, &chars)?;
                let mut out = Vec::with_capacity(raw_infos.len());
                for (gid, cluster) in raw_infos {
                    let idx = (cluster as usize).min(chars.len() - 1);
                    let ch = chars[idx];
                    let entry = fb
                        .table
                        .get(gid as usize)
                        .cloned()
                        .unwrap_or(CompiledGlyph::NotDef);
                    let glyph_name = fb
                        .font
                        .glyph_name(read_fonts::types::GlyphId::new(u32::from(gid)))
                        .filter(|n| !n.is_synthesized())
                        .map(|n| n.as_str().to_owned());
                    out.push(ShapedGlyphRecord {
                        glyph_id: gid,
                        glyph_name,
                        cluster: idx,
                        ch,
                        entry,
                    });
                }
                Ok(out)
            }
            ShaperBackend::BuiltinMenkPua => {
                let mut out = Vec::with_capacity(chars.len());
                for (idx, &ch) in chars.iter().enumerate() {
                    let gid = u16::try_from(ch as u32).unwrap_or(0);
                    let (glyph_name, entry) = if let Some(shapes) = menk_char_shapes(ch) {
                        let name = shapes
                            .iter()
                            .map(|s| s.name())
                            .collect::<Vec<_>>()
                            .join("+");
                        let to_box = |pos: Position| -> Box<[PositionedWrittenUnit]> {
                            shapes
                                .iter()
                                .enumerate()
                                .map(|(i, &s)| {
                                    let p = if shapes.len() == 1 {
                                        pos
                                    } else if i == 0 {
                                        match pos {
                                            Position::Isol | Position::Init => Position::Init,
                                            _ => Position::Medi,
                                        }
                                    } else if i + 1 == shapes.len() {
                                        match pos {
                                            Position::Isol | Position::Fina => Position::Fina,
                                            _ => Position::Medi,
                                        }
                                    } else {
                                        Position::Medi
                                    };
                                    s.to_utn57(p)
                                })
                                .collect::<Vec<_>>()
                                .into_boxed_slice()
                        };
                        (
                            Some(name),
                            CompiledGlyph::Units {
                                isol: to_box(Position::Isol),
                                init: to_box(Position::Init),
                                medi: to_box(Position::Medi),
                                fina: to_box(Position::Fina),
                            },
                        )
                    } else if is_menk_pua_nirugu(ch) || ch == '\u{180A}' {
                        (
                            Some("Nirugu".to_owned()),
                            CompiledGlyph::Control(WrittenUnit::Nirugu),
                        )
                    } else if matches!(ch, '\u{180E}' | '\u{202F}') {
                        (
                            Some("Mvs".to_owned()),
                            CompiledGlyph::Control(WrittenUnit::Mvs),
                        )
                    } else if matches!(ch, '\u{200C}' | '\u{200D}' | '\u{FEFF}') {
                        (None, CompiledGlyph::Silent)
                    } else if is_menk_pua_passthrough(ch)
                        || is_safe_external_passthrough(ch, EncodingClass::Pua)
                    {
                        (None, CompiledGlyph::Passthrough)
                    } else {
                        (None, CompiledGlyph::NotDef)
                    };
                    out.push(ShapedGlyphRecord {
                        glyph_id: gid,
                        glyph_name,
                        cluster: idx,
                        ch,
                        entry,
                    });
                }
                Ok(out)
            }
            ShaperBackend::BuiltinZCode => {
                let mut out = Vec::with_capacity(chars.len());
                for (idx, &ch) in chars.iter().enumerate() {
                    let gid = u16::try_from(ch as u32).unwrap_or(0);
                    let (glyph_name, entry) = if is_zcode_nirugu(ch) || ch == '\u{180A}' {
                        (
                            Some("Nirugu".to_owned()),
                            CompiledGlyph::Control(WrittenUnit::Nirugu),
                        )
                    } else if let Some(shape) = ZCodeShape::from_char(ch) {
                        let to_box = |pos: Position| -> Box<[PositionedWrittenUnit]> {
                            vec![shape.to_utn57(pos)].into_boxed_slice()
                        };
                        (
                            Some(shape.name().to_owned()),
                            CompiledGlyph::Units {
                                isol: to_box(Position::Isol),
                                init: to_box(Position::Init),
                                medi: to_box(Position::Medi),
                                fina: to_box(Position::Fina),
                            },
                        )
                    } else if matches!(ch, '\u{180E}' | '\u{202F}') {
                        (
                            Some("Mvs".to_owned()),
                            CompiledGlyph::Control(WrittenUnit::Mvs),
                        )
                    } else if matches!(ch, '\u{200C}' | '\u{200D}' | '\u{FEFF}') {
                        (None, CompiledGlyph::Silent)
                    } else if is_zcode_punctuation(ch)
                        || ch == '\u{1807}'
                        || is_safe_external_passthrough(ch, EncodingClass::Z52)
                    {
                        (None, CompiledGlyph::Passthrough)
                    } else {
                        (None, CompiledGlyph::NotDef)
                    };
                    out.push(ShapedGlyphRecord {
                        glyph_id: gid,
                        glyph_name,
                        cluster: idx,
                        ch,
                        entry,
                    });
                }
                Ok(out)
            }
        }
    }

    /// Output 1: Shape `text` into [`PositionedWrittenUnit`] records (per Mongolian word/run, flattened).
    /// Non-Mongolian separators between words split runs; within each word, ligatures expand to their
    /// constituent positioned units and `Mvs` / `Nirugu` controls are deduplicated cleanly.
    ///
    /// 输出格式 1：将输入文本塑形为 [`PositionedWrittenUnit`] 序列（自动拆解合字、校验词串连写位置并合并冗余控制符）。
    pub fn shape_positioned(
        &self,
        text: &str,
    ) -> Result<ShapedOutput<Vec<PositionedWrittenUnit>>, Error> {
        let plan = self.analyze_text(text, true)?;
        let mut all_units = Vec::new();
        for seg in plan.segments {
            if let Segment::MongolianRun { units, .. } = seg {
                all_units.extend(units);
            }
        }
        Ok(ShapedOutput {
            value: all_units,
            diagnostics: plan.diagnostics,
        })
    }

    /// Output 2: Shape `text` into canonical [`WrittenUnit`] sequences (matching `mongol-norm`'s
    /// [`Shaper::shape`] contract: duplicate encodings unified and redundant controls removed).
    ///
    /// 输出格式 2：将输入文本塑形为标准 [`WrittenUnit`] 序列（与 `mongol-norm` 的 [`Shaper::shape`]
    /// 输出契约完全对齐：统一同形异码并消除冗余控制符）。
    pub fn shape_units(&self, text: &str) -> Result<ShapedOutput<Vec<WrittenUnit>>, Error> {
        let mut plan = self.analyze_text(text, true)?;
        let shaper = utn57_shaper();
        let mut out_units = Vec::new();
        for seg in plan.segments {
            if let Segment::MongolianRun {
                start_cluster,
                units,
                zwnj_segments,
                ..
            } = seg
            {
                match canonical_units_for_run(shaper, &units, &zwnj_segments) {
                    Ok(canonical) => {
                        out_units.extend(canonical);
                    }
                    Err(err) => {
                        plan.diagnostics.push(
                            DiagnosticIssue::NormalizationFallback {
                                cluster: start_cluster,
                                detail: err.to_string(),
                            },
                            true,
                        );
                        let plain: Vec<WrittenUnit> = units.iter().map(|u| u.unit).collect();
                        out_units.extend(shaper.canonical_units(&plain));
                    }
                }
            }
        }
        Ok(ShapedOutput {
            value: out_units,
            diagnostics: plan.diagnostics,
        })
    }

    /// Convenience helper formatting [`FontShaper::shape_units`] with `+` (`"S+I+N+Mvs+Aa"`),
    /// separating multiple words in a sentence with spaces.
    ///
    /// 便捷输出函数：将每个词段的 `WrittenUnit` 用 `+` 连接（如 `"S+I+N+Mvs+Aa"`），多词之间保留空格。
    pub fn shape_units_str(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        let mut plan = self.analyze_text(text, true)?;
        let shaper = utn57_shaper();
        let mut out = String::with_capacity(text.len() * 2);
        for seg in plan.segments {
            match seg {
                Segment::Passthrough(s) => out.push_str(&s),
                Segment::MongolianRun {
                    start_cluster,
                    units,
                    zwnj_segments,
                    ..
                } => {
                    let word_units: Vec<WrittenUnit> =
                        match canonical_units_for_run(shaper, &units, &zwnj_segments) {
                            Ok(canonical) => canonical,
                            Err(err) => {
                                plan.diagnostics.push(
                                    DiagnosticIssue::NormalizationFallback {
                                        cluster: start_cluster,
                                        detail: err.to_string(),
                                    },
                                    true,
                                );
                                let plain: Vec<WrittenUnit> =
                                    units.iter().map(|u| u.unit).collect();
                                shaper.canonical_units(&plain)
                            }
                        };
                    for (i, u) in word_units.iter().enumerate() {
                        if i > 0 {
                            out.push('+');
                        }
                        out.push_str(u.as_str());
                    }
                }
            }
        }
        Ok(ShapedOutput {
            value: out,
            diagnostics: plan.diagnostics,
        })
    }

    /// Output 3: Convert complete text (words, phrases, dictionary entries, mixed sentences) into
    /// canonical UTN #57 Mongolian Unicode text via `mongol-norm`, preserving passthrough punctuation,
    /// whitespace, digits, CJK, Cyrillic, and Latin spans verbatim.
    ///
    /// 输出格式 3：将完整文本（单词、词典词头、双语例句）转换为标准 UTN #57 蒙古文 Unicode 文本，
    /// 自动原样保留空格、标点、数字以及汉/西里尔/拉丁等非蒙文片段。
    pub fn normalize_text(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        self.normalize_text_internal(text, true)
    }

    /// Fast defect-only evaluation used during corpus-wide batch font detection (`keep_detail = false`).
    /// 语料级批量字体探测专用的快速评估接口（不分配详细异常字符串，仅统计各项错码计数与归一化文本）。
    pub(crate) fn evaluate_fast(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        self.normalize_text_internal(text, false)
    }

    fn normalize_text_internal(
        &self,
        text: &str,
        keep_detail: bool,
    ) -> Result<ShapedOutput<String>, Error> {
        let mut plan = self.analyze_text(text, keep_detail)?;
        let shaper = utn57_shaper();
        let mut out = String::with_capacity(text.len());
        for seg in plan.segments {
            match seg {
                Segment::Passthrough(s) => out.push_str(&s),
                Segment::MongolianRun {
                    start_cluster,
                    raw_slice,
                    units,
                    zwnj_segments,
                } => match normalize_positioned_run(shaper, &units, &zwnj_segments) {
                    Ok(canonical) => out.push_str(&canonical),
                    Err(err) => {
                        plan.diagnostics.push(
                            DiagnosticIssue::NormalizationFallback {
                                cluster: start_cluster,
                                detail: if keep_detail {
                                    err.to_string()
                                } else {
                                    String::new()
                                },
                            },
                            keep_detail,
                        );
                        out.push_str(&raw_slice);
                    }
                },
            }
        }
        Ok(ShapedOutput {
            value: out,
            diagnostics: plan.diagnostics,
        })
    }

    fn run_harfrust(fb: &FontBackedShaper, chars: &[char]) -> Result<Vec<(u16, u32)>, Error> {
        let mut buffer = Buffer::new();
        buffer.set_cluster_level(ClusterLevel::MonotoneCharacters);
        buffer.set_flags(
            BufferFlags::BEGINNING_OF_TEXT
                | BufferFlags::END_OF_TEXT
                | BufferFlags::PRESERVE_DEFAULT_IGNORABLES,
        );
        for (idx, &ch) in chars.iter().enumerate() {
            buffer.push(ch as u32, idx as u32);
        }
        buffer.set_direction(Direction::LeftToRight);
        buffer.set_script(Some(Script::MONGOLIAN));
        buffer.set_language(fb.language.clone());

        let shaper_font = ShaperFont::new(&fb.font);
        shape(
            &shaper_font,
            &mut buffer,
            ShapeOptions::new().plan(Some(&fb.plan)),
        )
        .map_err(|e| Error::ShapeFailure(format!("{e:?}")))?;

        Ok(buffer
            .glyph_infos()
            .iter()
            .map(|info| (info.glyph_id as u16, info.cluster))
            .collect())
    }

    fn analyze_text(&self, text: &str, keep_detail: bool) -> Result<TextAnalysis, Error> {
        let fb = match &self.backend {
            ShaperBackend::Font(fb) => fb.as_ref(),
            ShaperBackend::BuiltinMenkPua => return Ok(analyze_menk_pua_text(text, keep_detail)),
            ShaperBackend::BuiltinZCode => return Ok(analyze_zcode_text(text, keep_detail)),
        };

        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return Ok(TextAnalysis::default());
        }

        let raw_infos = Self::run_harfrust(fb, &chars)?;
        let mut diagnostics = Diagnostics::default();

        // Group consecutive glyphs by monotone character cluster ranges `[c_start, c_end)`.
        // 按单调递增的 `cluster` 将输出字形分组到对应的输入字符半开区间 `[c_start, c_end)`。
        let mut groups: Vec<ClusterGroup> = Vec::new();
        let mut i = 0;
        while i < raw_infos.len() {
            let c_start = (raw_infos[i].1 as usize).min(chars.len() - 1);
            let mut j = i + 1;
            while j < raw_infos.len() && (raw_infos[j].1 as usize) <= c_start {
                j += 1;
            }
            let c_end = if j < raw_infos.len() {
                (raw_infos[j].1 as usize).min(chars.len()).max(c_start + 1)
            } else {
                chars.len()
            };
            groups.push(ClusterGroup {
                c_start,
                c_end,
                glyphs: &raw_infos[i..j],
            });
            i = j;
        }

        // Handle any leading characters before the first cluster (defensive guard).
        let mut segments: Vec<Segment> = Vec::new();
        let mut current_run: Option<ActiveRun> = None;

        if let Some(first) = groups.first() {
            if first.c_start > 0 {
                let prefix: String = chars[..first.c_start].iter().collect();
                push_passthrough(&mut segments, &prefix);
            }
        }

        for (g_idx, group) in groups.iter().enumerate() {
            let slice_chars = &chars[group.c_start..group.c_end];
            let first_ch = slice_chars[0];
            let next_group_has_mapped_items = groups.get(g_idx + 1).is_some_and(|ng| {
                ng.glyphs.iter().any(|&(ngid, _)| {
                    matches!(
                        fb.table.get(ngid as usize),
                        Some(CompiledGlyph::Units { .. } | CompiledGlyph::Control(_))
                    )
                })
            });
            let pua_mvs_bridge = self.encoding_class == EncodingClass::Pua
                && slice_chars.len() == 1
                && matches!(first_ch, '\u{180E}' | '\u{202F}')
                && (current_run.is_some() || next_group_has_mapped_items);
            let non_unicode_joiner = self.encoding_class != EncodingClass::Unicode
                && slice_chars.len() == 1
                && matches!(first_ch, '\u{200C}' | '\u{200D}' | '\u{FEFF}');

            // Classify the glyphs produced by this cluster group.
            let mut group_items: Vec<RunItem> = Vec::new();
            let mut is_pure_silent = true;

            for &(gid, _) in group.glyphs {
                let entry = fb.table.get(gid as usize).unwrap_or(&CompiledGlyph::NotDef);

                match entry {
                    CompiledGlyph::Units {
                        isol,
                        init,
                        medi,
                        fina,
                    } => {
                        is_pure_silent = false;
                        group_items.push(RunItem::LetterGlyph {
                            cluster: group.c_start,
                            isol: isol.clone(),
                            init: init.clone(),
                            medi: medi.clone(),
                            fina: fina.clone(),
                        });
                    }
                    CompiledGlyph::Control(ctrl_unit) => {
                        is_pure_silent = false;
                        group_items.push(RunItem::Control {
                            cluster: group.c_start,
                            unit: *ctrl_unit,
                        });
                    }
                    CompiledGlyph::Silent => {}
                    CompiledGlyph::Passthrough => {
                        is_pure_silent = false;
                    }
                    CompiledGlyph::VisibleFvs => {
                        is_pure_silent = false;
                        diagnostics.push(
                            DiagnosticIssue::VisibleFvs {
                                cluster: group.c_start,
                                glyph_id: gid,
                            },
                            keep_detail,
                        );
                    }
                    CompiledGlyph::NotDef => {
                        if non_unicode_joiner && matches!(first_ch, '\u{200D}' | '\u{FEFF}') {
                            // Zero-width joiner / BOM absent from PUA/Z52/LatinMapped cmap -> treat as silent joiner.
                        } else if pua_mvs_bridge || non_unicode_joiner {
                            is_pure_silent = false;
                        } else {
                            is_pure_silent = false;
                            if slice_chars
                                .iter()
                                .all(|&c| is_safe_external_passthrough(c, self.encoding_class))
                            {
                                // Preserve external punctuation/CJK/ASCII missing from Mongolian-only fonts.
                            } else {
                                diagnostics.push(
                                    DiagnosticIssue::NotDef {
                                        cluster: group.c_start,
                                        codepoint: first_ch as u32,
                                    },
                                    keep_detail,
                                );
                            }
                        }
                    }
                    CompiledGlyph::Unmapped { has_ink } => {
                        is_pure_silent = false;
                        if pua_mvs_bridge || (!*has_ink && is_ignorable_mongolian_control(first_ch))
                        {
                            // Zero-ink unmapped variation selector / joiner or PUA MVS/NNBSP bridge -> no defect.
                        } else if slice_chars
                            .iter()
                            .all(|&c| is_safe_external_passthrough(c, self.encoding_class))
                        {
                            // Ordinary punctuation / whitespace / CJK / Latin / Cyrillic -> passthrough.
                        } else {
                            diagnostics.push(
                                DiagnosticIssue::UnmappedGlyph {
                                    cluster: group.c_start,
                                    glyph_id: gid,
                                    codepoint: first_ch as u32,
                                },
                                keep_detail,
                            );
                        }
                    }
                }
            }

            // Legacy Menk2010 / Baiti / Oyun2010 / Menk-PUA often map `U+180E` / `U+202F` to `space`
            // (Passthrough) or lack it in `cmap` (`NotDef` on PUA-only fonts) before `Aa:isol` or a case suffix.
            // Preserve `U+180E` / `U+202F` as a structural `Mvs` control inside/leading a Mongolian run.
            if matches!(first_ch, '\u{180E}' | '\u{202F}')
                && (current_run.is_some() || pua_mvs_bridge)
            {
                if group_items.is_empty() {
                    group_items.push(RunItem::Control {
                        cluster: group.c_start,
                        unit: WrittenUnit::Mvs,
                    });
                } else if !matches!(
                    group_items.first(),
                    Some(RunItem::Control {
                        unit: WrittenUnit::Mvs,
                        ..
                    })
                ) {
                    group_items.insert(
                        0,
                        RunItem::Control {
                            cluster: group.c_start,
                            unit: WrittenUnit::Mvs,
                        },
                    );
                }
            } else if first_ch == '\u{200C}' && current_run.is_some() {
                if group_items.is_empty() {
                    group_items.push(RunItem::Control {
                        cluster: group.c_start,
                        unit: WrittenUnit::Zwnj,
                    });
                } else if !matches!(
                    group_items.first(),
                    Some(RunItem::Control {
                        unit: WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    group_items.insert(
                        0,
                        RunItem::Control {
                            cluster: group.c_start,
                            unit: WrittenUnit::Zwnj,
                        },
                    );
                }
            }

            if !group_items.is_empty() {
                let run = current_run.get_or_insert_with(|| ActiveRun {
                    start_cluster: group.c_start,
                    end_cluster: group.c_end,
                    raw_slice: String::new(),
                    items: Vec::new(),
                });
                run.end_cluster = group.c_end;
                run.raw_slice.extend(slice_chars.iter());
                run.items.extend(group_items);
            } else if is_pure_silent && (current_run.is_some() || first_ch == '\u{200D}') {
                let run = current_run.get_or_insert_with(|| ActiveRun {
                    start_cluster: group.c_start,
                    end_cluster: group.c_end,
                    raw_slice: String::new(),
                    items: Vec::new(),
                });
                run.end_cluster = group.c_end;
                run.raw_slice.extend(slice_chars.iter());
            } else {
                if let Some(finished) = current_run.take() {
                    finalize_run(
                        &chars,
                        self.encoding_class,
                        finished,
                        &mut segments,
                        &mut diagnostics,
                        keep_detail,
                    );
                }
                let raw: String = slice_chars.iter().collect();
                push_passthrough(&mut segments, &raw);
            }
        }

        if let Some(finished) = current_run.take() {
            finalize_run(
                &chars,
                self.encoding_class,
                finished,
                &mut segments,
                &mut diagnostics,
                keep_detail,
            );
        }

        Ok(TextAnalysis {
            segments,
            diagnostics,
        })
    }
}

struct ClusterGroup<'a> {
    c_start: usize,
    c_end: usize,
    glyphs: &'a [(u16, u32)],
}

#[derive(Clone)]
enum RunItem {
    LetterGlyph {
        cluster: usize,
        isol: Box<[PositionedWrittenUnit]>,
        init: Box<[PositionedWrittenUnit]>,
        medi: Box<[PositionedWrittenUnit]>,
        fina: Box<[PositionedWrittenUnit]>,
    },
    Control {
        cluster: usize,
        unit: WrittenUnit,
    },
}

impl RunItem {
    fn cluster(&self) -> usize {
        match self {
            Self::LetterGlyph { cluster, .. } | Self::Control { cluster, .. } => *cluster,
        }
    }
}

struct ActiveRun {
    start_cluster: usize,
    end_cluster: usize,
    raw_slice: String,
    items: Vec<RunItem>,
}

enum Segment {
    Passthrough(String),
    MongolianRun {
        start_cluster: usize,
        raw_slice: String,
        units: Vec<PositionedWrittenUnit>,
        zwnj_segments: Vec<Vec<PositionedWrittenUnit>>,
    },
}

#[derive(Default)]
struct TextAnalysis {
    segments: Vec<Segment>,
    diagnostics: Diagnostics,
}

fn push_passthrough(segments: &mut Vec<Segment>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Segment::Passthrough(prev)) = segments.last_mut() {
        prev.push_str(text);
    } else {
        segments.push(Segment::Passthrough(text.to_owned()));
    }
}

/// Finalize one continuous Mongolian run using the 4-slot positional model (`isol`, `init`, `medi`, `fina`)
/// and `mongol-norm 0.5.0`'s strict positioned-record contracts:
/// 1. Merge consecutive `Mvs` / `Zwnj` controls and drop redundant `Zwnj` directly adjacent to `Mvs`;
/// 2. Partition into connected letter-glyph subchains (split by `Mvs` / `Zwnj`; joined across `Nirugu` and explicit `ZWJ`),
///    selecting each glyph's exact `(connects_left, connects_right)` slot (`isol` / `init` / `medi` / `fina`);
/// 3. Validate subchain boundary and interior positions for `ChainPositionBreak` diagnostics;
/// 4. Normalize chachlag `Aa:isol` (dropping redundant preceding `Mvs:control`, or remapping non-MVS isolated `Aa`
///    to `Aa:fina` so `0.5.0` never invents a phantom `Mvs`), guard dangling `Mvs:control` tokens, and keep
///    `Zwnj` purely as a subchain/segment break (`ExplicitZwnj`-free).
fn pua_breaks_subchain_between(
    prev_is_sub_start: bool,
    prev_init: &[PositionedWrittenUnit],
    prev_medi: &[PositionedWrittenUnit],
    curr_isol: &[PositionedWrittenUnit],
    curr_medi: &[PositionedWrittenUnit],
    curr_fina: &[PositionedWrittenUnit],
) -> bool {
    // 1. Previous PUA glyph is strictly right-closed (`only_fina`: its medial slot ends in `Fina` or `Isol`).
    if prev_medi
        .last()
        .is_some_and(|u| matches!(u.position, UnitPosition::Fina | UnitPosition::Isol))
    {
        return true;
    }

    // 2. Current PUA glyph is strictly left-closed (`only_init`: its medial slot starts with `Init` or `Isol`,
    //    excluding `Zr`/`Cr` which only carry `Init` in the UTN #57 HUD inventory).
    if curr_medi.first().is_some_and(|u| {
        matches!(u.position, UnitPosition::Init | UnitPosition::Isol)
            && !matches!(u.unit, WrittenUnit::Zr | WrittenUnit::Cr)
    }) {
        return true;
    }

    // 3. Single-unit `Aa` tail (`isol == [Aa:isol]` and `fina == [Aa:fina]`): joins onto `prev` only when
    //    `prev` ends in an open stem/tooth/belly (`A`, `I`, or `O` at `Init` | `Medi`); otherwise detaches
    //    as an isolated Chachlag tail (`Aa:isol` -> `Mvs + Aa`).
    let is_single_aa = curr_isol
        == [PositionedWrittenUnit::new(
            WrittenUnit::Aa,
            UnitPosition::Isol,
        )]
        && curr_fina
            == [PositionedWrittenUnit::new(
                WrittenUnit::Aa,
                UnitPosition::Fina,
            )];
    if is_single_aa {
        let prev_active = if prev_is_sub_start {
            prev_init
        } else {
            prev_medi
        };
        let joins_aa = prev_active.last().is_some_and(|u| {
            matches!(u.unit, WrittenUnit::A | WrittenUnit::I | WrittenUnit::O)
                && matches!(u.position, UnitPosition::Init | UnitPosition::Medi)
        });
        if !joins_aa {
            return true;
        }
    }

    false
}

fn finalize_run(
    chars: &[char],
    encoding_class: EncodingClass,
    run: ActiveRun,
    segments: &mut Vec<Segment>,
    diagnostics: &mut Diagnostics,
    keep_detail: bool,
) {
    let mut filtered: Vec<RunItem> = Vec::with_capacity(run.items.len());
    for item in run.items {
        match item {
            RunItem::Control {
                unit: WrittenUnit::Mvs,
                cluster,
            } => {
                // `Mvs` already breaks cursive joining, so any preceding `Zwnj` is redundant;
                // consecutive `Mvs` controls merge into one.
                while matches!(
                    filtered.last(),
                    Some(RunItem::Control {
                        unit: WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    filtered.pop();
                }
                if matches!(
                    filtered.last(),
                    Some(RunItem::Control {
                        unit: WrittenUnit::Mvs,
                        ..
                    })
                ) {
                    continue;
                }
                filtered.push(RunItem::Control {
                    cluster,
                    unit: WrittenUnit::Mvs,
                });
            }
            RunItem::Control {
                unit: WrittenUnit::Zwnj,
                cluster,
            } => {
                // Drop consecutive `Zwnj` and any `Zwnj` immediately after `Mvs`.
                if matches!(
                    filtered.last(),
                    Some(RunItem::Control {
                        unit: WrittenUnit::Mvs | WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    continue;
                }
                filtered.push(RunItem::Control {
                    cluster,
                    unit: WrittenUnit::Zwnj,
                });
            }
            other => filtered.push(other),
        }
    }

    let mut raw_segments: Vec<Vec<(usize, PositionedWrittenUnit)>> = vec![Vec::new()];
    let mut idx = 0usize;

    while idx < filtered.len() {
        if let RunItem::Control { cluster, unit } = filtered[idx] {
            if unit == WrittenUnit::Zwnj {
                raw_segments.push(Vec::new());
            } else {
                raw_segments.last_mut().unwrap().push((
                    cluster,
                    PositionedWrittenUnit::new(unit, UnitPosition::Control),
                ));
            }
            idx += 1;
            continue;
        }

        let sub_start = idx;
        idx += 1;
        while idx < filtered.len() {
            let RunItem::LetterGlyph {
                isol: curr_isol,
                medi: curr_medi,
                fina: curr_fina,
                ..
            } = &filtered[idx]
            else {
                break;
            };
            if encoding_class == EncodingClass::Pua {
                let RunItem::LetterGlyph {
                    init: prev_init,
                    medi: prev_medi,
                    ..
                } = &filtered[idx - 1]
                else {
                    unreachable!()
                };
                if pua_breaks_subchain_between(
                    idx - 1 == sub_start,
                    prev_init,
                    prev_medi,
                    curr_isol,
                    curr_medi,
                    curr_fina,
                ) {
                    break;
                }
            }
            idx += 1;
        }
        let sub = &filtered[sub_start..idx];
        let m = sub.len();
        let first_cluster = sub[0].cluster();
        let last_cluster = sub[m - 1].cluster();

        let left_bound = if sub_start > 0 {
            filtered[sub_start - 1].cluster()
        } else {
            run.start_cluster
        };
        let right_bound = if idx < filtered.len() {
            filtered[idx].cluster()
        } else {
            run.end_cluster.min(chars.len())
        };

        let explicit_left_zwj = chars
            .get(left_bound..=first_cluster.min(chars.len().saturating_sub(1)))
            .is_some_and(|s| s.contains(&'\u{200D}'));
        let explicit_right_zwj = chars
            .get(last_cluster..right_bound)
            .is_some_and(|s| s.contains(&'\u{200D}'));

        let joined_left = explicit_left_zwj
            || (sub_start > 0
                && matches!(
                    filtered[sub_start - 1],
                    RunItem::Control {
                        unit: WrittenUnit::Nirugu,
                        ..
                    }
                ));
        let joined_right = explicit_right_zwj
            || (idx < filtered.len()
                && matches!(
                    filtered[idx],
                    RunItem::Control {
                        unit: WrittenUnit::Nirugu,
                        ..
                    }
                ));

        let preceded_by_mvs = sub_start > 0
            && matches!(
                filtered[sub_start - 1],
                RunItem::Control {
                    unit: WrittenUnit::Mvs,
                    ..
                }
            );

        let mut selected_slices: Vec<(usize, &[PositionedWrittenUnit])> = Vec::with_capacity(m);
        for (k, item) in sub.iter().enumerate() {
            let RunItem::LetterGlyph {
                cluster,
                isol,
                init,
                medi,
                fina,
            } = item
            else {
                unreachable!()
            };
            let connects_left = (k > 0) || joined_left;
            let connects_right = (k + 1 < m) || joined_right;
            let slot_slice: &[PositionedWrittenUnit] = match (connects_left, connects_right) {
                (false, false) => isol,
                (false, true) => init,
                (true, true) => medi,
                (true, false) => fina,
            };
            selected_slices.push((*cluster, slot_slice));
        }

        // Check left subchain boundary (`k == 0` when `!joined_left`).
        if !joined_left {
            let (f_cluster, f_slice) = selected_slices[0];
            if let Some(&first_u) = f_slice.first() {
                let first_connects_right = (m > 1) || joined_right;
                let broken_left =
                    matches!(first_u.position, UnitPosition::Medi | UnitPosition::Fina)
                        || (first_u.position == UnitPosition::Isol && first_connects_right);

                if broken_left {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: f_cluster,
                            detail: if keep_detail {
                                format!(
                                    "chain starts with non-initial form {:?}:{:?}",
                                    first_u.unit, first_u.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }
        }

        // Check right subchain boundary (`k == m - 1` when `!joined_right`).
        if !joined_right {
            let (l_cluster, l_slice) = selected_slices[m - 1];
            if let Some(&last_u) = l_slice.last() {
                let last_connects_left = (m > 1) || joined_left;
                let single_borrowed_init = m == 1
                    && !joined_left
                    && l_slice.len() == 1
                    && last_u.position == UnitPosition::Init;
                let init_only_inventory = matches!(last_u.unit, WrittenUnit::Zr | WrittenUnit::Cr);

                let broken_right = last_u.position == UnitPosition::Medi
                    || (last_u.position == UnitPosition::Init
                        && !single_borrowed_init
                        && !init_only_inventory)
                    || (last_u.position == UnitPosition::Isol && last_connects_left);

                if broken_right {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: l_cluster,
                            detail: if keep_detail {
                                format!(
                                    "chain ends with non-final form {:?}:{:?}",
                                    last_u.unit, last_u.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }
        }

        // Check interior glyph-to-glyph transitions (`0 .. m - 1`).
        for k in 0..m.saturating_sub(1) {
            let (_, left_slice) = selected_slices[k];
            let (right_cluster, right_slice) = selected_slices[k + 1];
            if let (Some(&prev_last), Some(&next_first)) = (left_slice.last(), right_slice.first())
            {
                let prev_init_only = matches!(prev_last.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let next_init_only = matches!(next_first.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let prev_cannot_join_right = !prev_init_only
                    && matches!(prev_last.position, UnitPosition::Isol | UnitPosition::Fina);
                let next_cannot_join_left = !next_init_only
                    && matches!(next_first.position, UnitPosition::Isol | UnitPosition::Init);

                if prev_cannot_join_right || next_cannot_join_left {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: right_cluster,
                            detail: if keep_detail {
                                format!(
                                    "broken interior join {:?}:{:?} -> {:?}:{:?}",
                                    prev_last.unit,
                                    prev_last.position,
                                    next_first.unit,
                                    next_first.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }
        }

        let preceded_by_zwnj = sub_start > 0
            && matches!(
                filtered[sub_start - 1],
                RunItem::Control {
                    unit: WrittenUnit::Zwnj,
                    ..
                }
            );
        let keep_chachlag_aa_isol =
            preceded_by_mvs || (encoding_class == EncodingClass::Pua && !preceded_by_zwnj);

        // Append `selected_slices` to `cur_seg`, enforcing `mongol-norm 0.5.0`'s `Aa:isol` contract:
        // - `Aa:isol` after `Mvs` (or detached Chachlag `Aa` in `EncodingClass::Pua`, which bakes the
        //   MVS gap directly into the PUA glyph) owns its implicit leading `Mvs` -> pop explicit preceding `Mvs:control`;
        // - `Aa:isol` NOT preceded by `Mvs` on Unicode fonts (e.g. standalone `"ᠠ᠌"` or post-ZWNJ `"ᠪ‌ᠠ᠌"`) -> emit `Aa:fina`
        //   so `mongol-norm 0.5.0` does not synthesize a phantom `Mvs`.
        let cur_seg = raw_segments.last_mut().unwrap();
        for (k, &(cluster, slot_slice)) in selected_slices.iter().enumerate() {
            for (u_idx, &u) in slot_slice.iter().enumerate() {
                if k == 0
                    && u_idx == 0
                    && u.unit == WrittenUnit::Aa
                    && u.position == UnitPosition::Isol
                {
                    if keep_chachlag_aa_isol {
                        if cur_seg
                            .last()
                            .is_some_and(|(_, prev)| prev.unit == WrittenUnit::Mvs)
                        {
                            cur_seg.pop();
                        }
                        cur_seg.push((cluster, u));
                    } else {
                        cur_seg.push((
                            cluster,
                            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
                        ));
                    }
                } else {
                    cur_seg.push((cluster, u));
                }
            }
        }
    }

    // Sanitize each ZWNJ-delimited segment so any dangling `Mvs:control` (trailing `Mvs` with no
    // suffix after it, `Mvs` before `Control`, or `Mvs` before a defective wrong-font `Medi`/`Fina`)
    // never triggers `RedundantChachlagMvs` or `ChainPositionMismatch` in `mongol-norm 0.5.0`.
    let mut zwnj_segments: Vec<Vec<PositionedWrittenUnit>> = Vec::with_capacity(raw_segments.len());
    let mut units: Vec<PositionedWrittenUnit> = Vec::new();

    for raw_seg in raw_segments {
        let mut clean_seg: Vec<PositionedWrittenUnit> = Vec::with_capacity(raw_seg.len());
        for i in 0..raw_seg.len() {
            let (cluster, rec) = raw_seg[i];
            if rec.unit == WrittenUnit::Mvs {
                match raw_seg.get(i + 1).map(|&(_, nxt)| nxt) {
                    Some(PositionedWrittenUnit {
                        unit: WrittenUnit::Aa,
                        position: UnitPosition::Isol,
                    }) => {
                        // Implicitly carried by `Aa:isol` in `0.5.0`.
                        continue;
                    }
                    Some(PositionedWrittenUnit {
                        position: UnitPosition::Init | UnitPosition::Isol,
                        ..
                    }) => {
                        clean_seg.push(rec);
                    }
                    Some(PositionedWrittenUnit {
                        position: UnitPosition::Medi | UnitPosition::Fina,
                        ..
                    }) => {
                        // `broken_left` already emitted `ChainPositionBreak` on the following letter;
                        // omit the dangling `Mvs:control` so `clean_seg` stays valid for `0.5.0`.
                        continue;
                    }
                    None
                    | Some(PositionedWrittenUnit {
                        position: UnitPosition::Control,
                        ..
                    }) => {
                        diagnostics.push(
                            DiagnosticIssue::ChainPositionBreak {
                                cluster,
                                detail: if keep_detail {
                                    "dangling Mvs control without following initial/isolated suffix"
                                        .to_owned()
                                } else {
                                    String::new()
                                },
                            },
                            keep_detail,
                        );
                        continue;
                    }
                }
            } else {
                clean_seg.push(rec);
            }
        }
        units.extend_from_slice(&clean_seg);
        zwnj_segments.push(clean_seg);
    }

    diagnostics.shaped_unit_count += units.len();

    if units.is_empty() {
        push_passthrough(segments, &run.raw_slice);
    } else {
        segments.push(Segment::MongolianRun {
            start_cluster: run.start_cluster,
            raw_slice: run.raw_slice,
            units,
            zwnj_segments,
        });
    }
}

/// Convert a Mongolian run into canonical `WrittenUnit`s via `mongol-norm 0.5.0`'s
/// `Shaper::canonical_positioned_units`, preserving explicit `Zwnj` breaks (including Z-Keep
/// `"ᠪ\u{200C}ᠠ\u{180C}"`) when `zwnj_segments.len() > 1`.
fn canonical_units_for_run(
    shaper: &Shaper,
    units: &[PositionedWrittenUnit],
    zwnj_segments: &[Vec<PositionedWrittenUnit>],
) -> Result<Vec<WrittenUnit>, mongol_norm::Error> {
    if units.is_empty() {
        return Ok(Vec::new());
    }
    if zwnj_segments.len() <= 1 {
        return shaper.canonical_positioned_units(units);
    }
    let mut combined: Vec<WrittenUnit> = Vec::with_capacity(units.len() + zwnj_segments.len());
    for (idx, seg) in zwnj_segments.iter().enumerate() {
        if idx > 0 {
            combined.push(WrittenUnit::Zwnj);
        }
        if !seg.is_empty() {
            combined.extend(shaper.canonical_positioned_units(seg)?);
        }
    }
    Ok(shaper.canonical_units(&combined))
}

/// Normalize a positioned written-unit run through `mongol-norm 0.5.0`'s
/// `Shaper::normalize_positioned_written_units` (or `normalize_written_units` across explicit
/// `Zwnj` breaks when `zwnj_segments.len() > 1`), keeping a plain `normalize_written_units`
/// fallback solely as a defensive safety net.
fn normalize_positioned_run(
    shaper: &Shaper,
    units: &[PositionedWrittenUnit],
    zwnj_segments: &[Vec<PositionedWrittenUnit>],
) -> Result<String, mongol_norm::Error> {
    if units.is_empty() {
        return Ok(String::new());
    }
    let primary = if zwnj_segments.len() <= 1 {
        shaper.normalize_positioned_written_units(units)
    } else {
        canonical_units_for_run(shaper, units, zwnj_segments)
            .and_then(|combined| shaper.normalize_written_units(&combined))
    };
    match primary {
        Ok(s) => Ok(s),
        Err(_) => {
            let plain: Vec<WrittenUnit> = units.iter().map(|u| u.unit).collect();
            shaper.normalize_written_units(&plain)
        }
    }
}

fn is_ignorable_mongolian_control(ch: char) -> bool {
    matches!(ch as u32, 0x180B..=0x180F | 0x200C | 0x200D | 0xFEFF)
}

/// Returns `true` when `ch` is clearly outside the active Mongolian encoding's code space
/// (whitespace, Mongolian/general punctuation, digits, CJK, Cyrillic, or ASCII when not `LatinMapped`).
///
/// 判断字符 `ch` 是否明确属于当前蒙文编码字形空间之外的常规透传字符（如空格、标点、数字、汉字、西里尔文等）。
fn is_safe_external_passthrough(ch: char, encoding: EncodingClass) -> bool {
    let cp = ch as u32;
    if ch.is_whitespace() && cp != 0x180E && cp != 0x202F {
        return true;
    }
    // Standard Mongolian punctuation & digits (`U+1800..U+1806`, `U+1808..U+1809`, `U+1810..U+1819`).
    if matches!(cp, 0x1800..=0x1806 | 0x1808..=0x1809 | 0x1810..=0x1819) {
        return true;
    }
    // ASCII printable characters are external passthrough for Unicode / PUA / Z52 fonts,
    // EXCEPT for 1990s `LatinMapped` fonts (Danzan / HuaGuang) which draw Mongolian on `0x21..0x7E`!
    if matches!(cp, 0x0021..=0x007E) {
        return encoding != EncodingClass::LatinMapped;
    }
    // General Unicode scripts outside Mongolian (`U+1800..U+18AF`) and PUA (`U+E000..U+F8FF`).
    !matches!(cp, 0x1800..=0x18AF | 0x200C..=0x200D | 0x202F | 0xE000..=0xF8FF)
}

// ============================================================================
// Built-in Zero-Font Menksoft PUA (`menk-to-utn57`) Text Analyzer
// 内置免字体、免 JSON 蒙科立私用区（`menk-to-utn57`）全文分词与塑形分析器
// ============================================================================

#[derive(Clone, Copy)]
enum MenkRunToken {
    Letter { cluster: usize, ch: char },
    Control { cluster: usize, unit: WrittenUnit },
    Zwj,
}

struct ActiveMenkRun {
    start_cluster: usize,
    raw_slice: String,
    tokens: Vec<MenkRunToken>,
}

fn is_menk_pua_core_char(ch: char) -> bool {
    menk_char_shapes(ch).is_some() || is_menk_pua_nirugu(ch)
}

fn analyze_menk_pua_text(text: &str, keep_detail: bool) -> TextAnalysis {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return TextAnalysis::default();
    }

    let mut segments: Vec<Segment> = Vec::new();
    let mut diagnostics = Diagnostics::default();
    let mut current_run: Option<ActiveMenkRun> = None;

    for (idx, &ch) in chars.iter().enumerate() {
        let next_has_menk = chars.get(idx + 1..).is_some_and(|rest| {
            rest.iter()
                .find(|&&c| !matches!(c, '\u{200D}' | '\u{FEFF}'))
                .is_some_and(|&c| is_menk_pua_core_char(c))
        });

        if menk_char_shapes(ch).is_some() {
            let run = current_run.get_or_insert_with(|| ActiveMenkRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(MenkRunToken::Letter { cluster: idx, ch });
            continue;
        }

        if is_menk_pua_nirugu(ch) || (ch == '\u{180A}' && (current_run.is_some() || next_has_menk))
        {
            let run = current_run.get_or_insert_with(|| ActiveMenkRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(MenkRunToken::Control {
                cluster: idx,
                unit: WrittenUnit::Nirugu,
            });
            continue;
        }

        if matches!(ch, '\u{180E}' | '\u{202F}') && (current_run.is_some() || next_has_menk) {
            let run = current_run.get_or_insert_with(|| ActiveMenkRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(MenkRunToken::Control {
                cluster: idx,
                unit: WrittenUnit::Mvs,
            });
            continue;
        }

        if ch == '\u{200C}' {
            if let Some(run) = current_run.as_mut() {
                run.raw_slice.push(ch);
                run.tokens.push(MenkRunToken::Control {
                    cluster: idx,
                    unit: WrittenUnit::Zwnj,
                });
                continue;
            }
        }

        if ch == '\u{200D}' && (current_run.is_some() || next_has_menk) {
            let run = current_run.get_or_insert_with(|| ActiveMenkRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(MenkRunToken::Zwj);
            continue;
        }

        if ch == '\u{FEFF}' && (current_run.is_some() || next_has_menk) {
            if let Some(run) = current_run.as_mut() {
                run.raw_slice.push(ch);
            }
            continue;
        }

        if let Some(finished) = current_run.take() {
            finalize_menk_pua_run(finished, &mut segments, &mut diagnostics, keep_detail);
        }

        if !is_menk_pua_passthrough(ch)
            && !matches!(ch, '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{202F}')
            && !is_safe_external_passthrough(ch, EncodingClass::Pua)
        {
            diagnostics.push(
                DiagnosticIssue::NotDef {
                    cluster: idx,
                    codepoint: ch as u32,
                },
                keep_detail,
            );
        }

        let mut buf = [0u8; 4];
        push_passthrough(&mut segments, ch.encode_utf8(&mut buf));
    }

    if let Some(finished) = current_run.take() {
        finalize_menk_pua_run(finished, &mut segments, &mut diagnostics, keep_detail);
    }

    TextAnalysis {
        segments,
        diagnostics,
    }
}

fn finalize_menk_pua_run(
    run: ActiveMenkRun,
    segments: &mut Vec<Segment>,
    diagnostics: &mut Diagnostics,
    keep_detail: bool,
) {
    // 1. Normalize consecutive Mvs / Zwnj controls identically to `finalize_run`.
    let mut filtered: Vec<MenkRunToken> = Vec::with_capacity(run.tokens.len());
    for tok in run.tokens {
        match tok {
            MenkRunToken::Control {
                cluster,
                unit: WrittenUnit::Mvs,
            } => {
                while matches!(
                    filtered.last(),
                    Some(MenkRunToken::Control {
                        unit: WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    filtered.pop();
                }
                if matches!(
                    filtered.last(),
                    Some(MenkRunToken::Control {
                        unit: WrittenUnit::Mvs,
                        ..
                    })
                ) {
                    continue;
                }
                filtered.push(MenkRunToken::Control {
                    cluster,
                    unit: WrittenUnit::Mvs,
                });
            }
            MenkRunToken::Control {
                cluster,
                unit: WrittenUnit::Zwnj,
            } => {
                if matches!(
                    filtered.last(),
                    Some(MenkRunToken::Control {
                        unit: WrittenUnit::Mvs | WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    continue;
                }
                filtered.push(MenkRunToken::Control {
                    cluster,
                    unit: WrittenUnit::Zwnj,
                });
            }
            MenkRunToken::Zwj => {
                if matches!(filtered.last(), Some(MenkRunToken::Zwj)) {
                    continue;
                }
                filtered.push(MenkRunToken::Zwj);
            }
            other => filtered.push(other),
        }
    }

    let mut raw_segments: Vec<Vec<(usize, PositionedWrittenUnit)>> = vec![Vec::new()];
    let mut idx = 0usize;

    while idx < filtered.len() {
        match filtered[idx] {
            MenkRunToken::Zwj => {
                idx += 1;
                continue;
            }
            MenkRunToken::Control { cluster, unit } => {
                if unit == WrittenUnit::Zwnj {
                    raw_segments.push(Vec::new());
                } else {
                    raw_segments.last_mut().unwrap().push((
                        cluster,
                        PositionedWrittenUnit::new(unit, UnitPosition::Control),
                    ));
                }
                idx += 1;
                continue;
            }
            MenkRunToken::Letter { .. } => {}
        }

        let span_start = idx;
        let mut letter_pairs: Vec<(usize, char)> = Vec::new();
        while let Some(&MenkRunToken::Letter { cluster, ch }) = filtered.get(idx) {
            letter_pairs.push((cluster, ch));
            idx += 1;
        }
        let span_end = idx;

        let span_joined_left = span_start > 0
            && matches!(
                filtered[span_start - 1],
                MenkRunToken::Zwj
                    | MenkRunToken::Control {
                        unit: WrittenUnit::Nirugu,
                        ..
                    }
            );
        let span_joined_right = span_end < filtered.len()
            && matches!(
                filtered[span_end],
                MenkRunToken::Zwj
                    | MenkRunToken::Control {
                        unit: WrittenUnit::Nirugu,
                        ..
                    }
            );
        let preceded_by_zwnj = span_start > 0
            && matches!(
                filtered[span_start - 1],
                MenkRunToken::Control {
                    unit: WrittenUnit::Zwnj,
                    ..
                }
            );

        let subchains = split_menk_char_subchains(&letter_pairs);
        let num_chains = subchains.len();

        for (c_idx, chain) in subchains.into_iter().enumerate() {
            let m = chain.len();
            if m == 0 {
                continue;
            }
            let chain_joined_left = c_idx == 0 && span_joined_left;
            let chain_joined_right = c_idx + 1 == num_chains && span_joined_right;

            let mut emitted: Vec<(usize, PositionedWrittenUnit)> = Vec::with_capacity(m);
            for (i, &(cluster, shape)) in chain.iter().enumerate() {
                let connects_left = (i > 0) || chain_joined_left;
                let connects_right = (i + 1 < m) || chain_joined_right;
                let pos = match (connects_left, connects_right) {
                    (false, false) => Position::Isol,
                    (false, true) => Position::Init,
                    (true, true) => Position::Medi,
                    (true, false) => Position::Fina,
                };
                let pu: PositionedWrittenUnit = MenkShape::to_utn57(shape, pos);
                emitted.push((cluster, pu));
            }

            if !chain_joined_left {
                let (f_cluster, first_u) = emitted[0];
                let first_connects_right = (m > 1) || chain_joined_right;
                let broken_left =
                    matches!(first_u.position, UnitPosition::Medi | UnitPosition::Fina)
                        || (first_u.position == UnitPosition::Isol && first_connects_right);
                if broken_left {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: f_cluster,
                            detail: if keep_detail {
                                format!(
                                    "chain starts with non-initial form {:?}:{:?}",
                                    first_u.unit, first_u.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }

            if !chain_joined_right {
                let (l_cluster, last_u) = emitted[m - 1];
                let last_connects_left = (m > 1) || chain_joined_left;
                let single_borrowed_init =
                    m == 1 && !chain_joined_left && last_u.position == UnitPosition::Init;
                let init_only_inventory = matches!(last_u.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let broken_right = last_u.position == UnitPosition::Medi
                    || (last_u.position == UnitPosition::Init
                        && !single_borrowed_init
                        && !init_only_inventory)
                    || (last_u.position == UnitPosition::Isol && last_connects_left);
                if broken_right {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: l_cluster,
                            detail: if keep_detail {
                                format!(
                                    "chain ends with non-final form {:?}:{:?}",
                                    last_u.unit, last_u.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }

            for k in 0..m.saturating_sub(1) {
                let (_, prev_last) = emitted[k];
                let (right_cluster, next_first) = emitted[k + 1];
                let prev_init_only = matches!(prev_last.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let next_init_only = matches!(next_first.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let prev_cannot_join_right = !prev_init_only
                    && matches!(prev_last.position, UnitPosition::Isol | UnitPosition::Fina);
                let next_cannot_join_left = !next_init_only
                    && matches!(next_first.position, UnitPosition::Isol | UnitPosition::Init);
                if prev_cannot_join_right || next_cannot_join_left {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: right_cluster,
                            detail: if keep_detail {
                                format!(
                                    "broken interior join {:?}:{:?} -> {:?}:{:?}",
                                    prev_last.unit,
                                    prev_last.position,
                                    next_first.unit,
                                    next_first.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }

            let keep_chachlag_aa_isol = !(c_idx == 0 && preceded_by_zwnj);
            let cur_seg = raw_segments.last_mut().unwrap();
            for (i, (cluster, u)) in emitted.into_iter().enumerate() {
                if i == 0 && u.unit == WrittenUnit::Aa && u.position == UnitPosition::Isol {
                    if keep_chachlag_aa_isol {
                        if cur_seg
                            .last()
                            .is_some_and(|(_, prev)| prev.unit == WrittenUnit::Mvs)
                        {
                            cur_seg.pop();
                        }
                        cur_seg.push((cluster, u));
                    } else {
                        cur_seg.push((
                            cluster,
                            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
                        ));
                    }
                } else {
                    cur_seg.push((cluster, u));
                }
            }
        }
    }

    let mut zwnj_segments: Vec<Vec<PositionedWrittenUnit>> = Vec::with_capacity(raw_segments.len());
    let mut units: Vec<PositionedWrittenUnit> = Vec::new();
    for raw_seg in raw_segments {
        let mut clean_seg: Vec<PositionedWrittenUnit> = Vec::with_capacity(raw_seg.len());
        for i in 0..raw_seg.len() {
            let (cluster, rec) = raw_seg[i];
            if rec.unit == WrittenUnit::Mvs {
                match raw_seg.get(i + 1).map(|&(_, nxt)| nxt) {
                    Some(PositionedWrittenUnit {
                        unit: WrittenUnit::Aa,
                        position: UnitPosition::Isol,
                    }) => continue,
                    Some(PositionedWrittenUnit {
                        position: UnitPosition::Init | UnitPosition::Isol,
                        ..
                    }) => clean_seg.push(rec),
                    Some(PositionedWrittenUnit {
                        position: UnitPosition::Medi | UnitPosition::Fina,
                        ..
                    }) => continue,
                    None
                    | Some(PositionedWrittenUnit {
                        position: UnitPosition::Control,
                        ..
                    }) => {
                        diagnostics.push(
                            DiagnosticIssue::ChainPositionBreak {
                                cluster,
                                detail: if keep_detail {
                                    "dangling Mvs control without following initial/isolated suffix"
                                        .to_owned()
                                } else {
                                    String::new()
                                },
                            },
                            keep_detail,
                        );
                        continue;
                    }
                }
            } else {
                clean_seg.push(rec);
            }
        }
        units.extend_from_slice(&clean_seg);
        zwnj_segments.push(clean_seg);
    }

    diagnostics.shaped_unit_count += units.len();
    if units.is_empty() {
        push_passthrough(segments, &run.raw_slice);
    } else {
        segments.push(Segment::MongolianRun {
            start_cluster: run.start_cluster,
            raw_slice: run.raw_slice,
            units,
            zwnj_segments,
        });
    }
}

// ============================================================================
// Built-in Zero-Font ZCode / Z52 (`src/zcode.rs`) Text Analyzer
// 内置免字体、免 JSON ZCode / Z52 全文分词与塑形分析器
// ============================================================================

#[derive(Clone, Copy)]
enum ZCodeRunToken {
    Shape { cluster: usize, shape: ZCodeShape },
    Control { cluster: usize, unit: WrittenUnit },
    Zwj,
}

struct ActiveZCodeRun {
    start_cluster: usize,
    raw_slice: String,
    tokens: Vec<ZCodeRunToken>,
}

fn is_zcode_core_char(ch: char) -> bool {
    ZCodeShape::from_char(ch).is_some()
}

fn analyze_zcode_text(text: &str, keep_detail: bool) -> TextAnalysis {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return TextAnalysis::default();
    }

    let mut segments: Vec<Segment> = Vec::new();
    let mut diagnostics = Diagnostics::default();
    let mut current_run: Option<ActiveZCodeRun> = None;

    for (idx, &ch) in chars.iter().enumerate() {
        let next_has_zcode = chars.get(idx + 1..).is_some_and(|rest| {
            rest.iter()
                .find(|&&c| !matches!(c, '\u{200D}' | '\u{FEFF}'))
                .is_some_and(|&c| is_zcode_core_char(c))
        });

        if is_zcode_nirugu(ch) || (ch == '\u{180A}' && (current_run.is_some() || next_has_zcode)) {
            let run = current_run.get_or_insert_with(|| ActiveZCodeRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(ZCodeRunToken::Control {
                cluster: idx,
                unit: WrittenUnit::Nirugu,
            });
            continue;
        }

        if let Some(shape) = ZCodeShape::from_char(ch) {
            let run = current_run.get_or_insert_with(|| ActiveZCodeRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(ZCodeRunToken::Shape {
                cluster: idx,
                shape,
            });
            continue;
        }

        // Only bind MVS/NNBSP into an active ZCode run when a ZCode letter follows;
        // NNBSP used as visual bearing around ZCode punctuation (`U+184F..=U+1863`) passes through.
        if (ch == '\u{180E}' && (current_run.is_some() || next_has_zcode))
            || (ch == '\u{202F}' && current_run.is_some() && next_has_zcode)
        {
            let run = current_run.get_or_insert_with(|| ActiveZCodeRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(ZCodeRunToken::Control {
                cluster: idx,
                unit: WrittenUnit::Mvs,
            });
            continue;
        }

        if ch == '\u{200C}' {
            if let Some(run) = current_run.as_mut() {
                run.raw_slice.push(ch);
                run.tokens.push(ZCodeRunToken::Control {
                    cluster: idx,
                    unit: WrittenUnit::Zwnj,
                });
                continue;
            }
        }

        if ch == '\u{200D}' && (current_run.is_some() || next_has_zcode) {
            let run = current_run.get_or_insert_with(|| ActiveZCodeRun {
                start_cluster: idx,
                raw_slice: String::new(),
                tokens: Vec::new(),
            });
            run.raw_slice.push(ch);
            run.tokens.push(ZCodeRunToken::Zwj);
            continue;
        }

        if ch == '\u{FEFF}' && (current_run.is_some() || next_has_zcode) {
            if let Some(run) = current_run.as_mut() {
                run.raw_slice.push(ch);
            }
            continue;
        }

        if let Some(finished) = current_run.take() {
            finalize_zcode_run(finished, &mut segments, &mut diagnostics, keep_detail);
        }

        if let Some(mapped_punct) = zcode_punctuation(ch) {
            let mut buf = [0u8; 4];
            push_passthrough(&mut segments, mapped_punct.encode_utf8(&mut buf));
            continue;
        }

        if ch != '\u{1807}'
            && !matches!(ch, '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{202F}')
            && !is_safe_external_passthrough(ch, EncodingClass::Z52)
        {
            diagnostics.push(
                DiagnosticIssue::NotDef {
                    cluster: idx,
                    codepoint: ch as u32,
                },
                keep_detail,
            );
        }

        let mut buf = [0u8; 4];
        push_passthrough(&mut segments, ch.encode_utf8(&mut buf));
    }

    if let Some(finished) = current_run.take() {
        finalize_zcode_run(finished, &mut segments, &mut diagnostics, keep_detail);
    }

    TextAnalysis {
        segments,
        diagnostics,
    }
}

fn finalize_zcode_run(
    run: ActiveZCodeRun,
    segments: &mut Vec<Segment>,
    diagnostics: &mut Diagnostics,
    keep_detail: bool,
) {
    // 1. Normalize consecutive Mvs / Zwnj controls identically to `finalize_menk_pua_run`.
    let mut filtered: Vec<ZCodeRunToken> = Vec::with_capacity(run.tokens.len());
    for tok in run.tokens {
        match tok {
            ZCodeRunToken::Control {
                cluster,
                unit: WrittenUnit::Mvs,
            } => {
                while matches!(
                    filtered.last(),
                    Some(ZCodeRunToken::Control {
                        unit: WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    filtered.pop();
                }
                if matches!(
                    filtered.last(),
                    Some(ZCodeRunToken::Control {
                        unit: WrittenUnit::Mvs,
                        ..
                    })
                ) {
                    continue;
                }
                filtered.push(ZCodeRunToken::Control {
                    cluster,
                    unit: WrittenUnit::Mvs,
                });
            }
            ZCodeRunToken::Control {
                cluster,
                unit: WrittenUnit::Zwnj,
            } => {
                if matches!(
                    filtered.last(),
                    Some(ZCodeRunToken::Control {
                        unit: WrittenUnit::Mvs | WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    continue;
                }
                filtered.push(ZCodeRunToken::Control {
                    cluster,
                    unit: WrittenUnit::Zwnj,
                });
            }
            ZCodeRunToken::Zwj => {
                if matches!(filtered.last(), Some(ZCodeRunToken::Zwj)) {
                    continue;
                }
                filtered.push(ZCodeRunToken::Zwj);
            }
            other => filtered.push(other),
        }
    }

    let mut raw_segments: Vec<Vec<(usize, PositionedWrittenUnit)>> = vec![Vec::new()];
    let mut idx = 0usize;

    while idx < filtered.len() {
        match filtered[idx] {
            ZCodeRunToken::Zwj => {
                idx += 1;
                continue;
            }
            ZCodeRunToken::Control { cluster, unit } => {
                if unit == WrittenUnit::Zwnj {
                    raw_segments.push(Vec::new());
                } else {
                    raw_segments.last_mut().unwrap().push((
                        cluster,
                        PositionedWrittenUnit::new(unit, UnitPosition::Control),
                    ));
                }
                idx += 1;
                continue;
            }
            ZCodeRunToken::Shape { .. } => {}
        }

        let span_start = idx;
        let mut shape_pairs: Vec<(usize, ZCodeShape)> = Vec::new();
        while let Some(&ZCodeRunToken::Shape { cluster, shape }) = filtered.get(idx) {
            shape_pairs.push((cluster, shape));
            idx += 1;
        }
        let span_end = idx;

        let span_joined_left = span_start > 0
            && matches!(
                filtered[span_start - 1],
                ZCodeRunToken::Zwj
                    | ZCodeRunToken::Control {
                        unit: WrittenUnit::Nirugu,
                        ..
                    }
            );
        let span_joined_right = span_end < filtered.len()
            && matches!(
                filtered[span_end],
                ZCodeRunToken::Zwj
                    | ZCodeRunToken::Control {
                        unit: WrittenUnit::Nirugu,
                        ..
                    }
            );
        let preceded_by_zwnj = span_start > 0
            && matches!(
                filtered[span_start - 1],
                ZCodeRunToken::Control {
                    unit: WrittenUnit::Zwnj,
                    ..
                }
            );

        let subchains = split_zcode_shape_subchains(&shape_pairs);
        let num_chains = subchains.len();

        for (c_idx, chain) in subchains.into_iter().enumerate() {
            let m = chain.len();
            if m == 0 {
                continue;
            }
            let chain_joined_left = c_idx == 0 && span_joined_left;
            let chain_joined_right = c_idx + 1 == num_chains && span_joined_right;

            let mut emitted: Vec<(usize, PositionedWrittenUnit)> = Vec::with_capacity(m);
            for (i, &(cluster, item)) in chain.iter().enumerate() {
                let pu = match item {
                    ZCodeChainItem::Tailed(u) => u,
                    ZCodeChainItem::Shape(shape) => {
                        if shape == ZCodeShape::Tail {
                            diagnostics.push(
                                DiagnosticIssue::ChainPositionBreak {
                                    cluster,
                                    detail: if keep_detail {
                                        "stray ZCode Tail (U+1866) without combinable predecessor"
                                            .to_owned()
                                    } else {
                                        String::new()
                                    },
                                },
                                keep_detail,
                            );
                        }
                        let connects_left = (i > 0) || chain_joined_left;
                        let connects_right = (i + 1 < m) || chain_joined_right;
                        let pos = match (connects_left, connects_right) {
                            (false, false) => Position::Isol,
                            (false, true) => Position::Init,
                            (true, true) => Position::Medi,
                            (true, false) => Position::Fina,
                        };
                        shape.to_utn57(pos)
                    }
                };
                emitted.push((cluster, pu));
            }

            if !chain_joined_left {
                let (f_cluster, first_u) = emitted[0];
                let first_connects_right = (m > 1) || chain_joined_right;
                let broken_left =
                    matches!(first_u.position, UnitPosition::Medi | UnitPosition::Fina)
                        || (first_u.position == UnitPosition::Isol && first_connects_right);
                if broken_left {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: f_cluster,
                            detail: if keep_detail {
                                format!(
                                    "chain starts with non-initial form {:?}:{:?}",
                                    first_u.unit, first_u.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }

            if !chain_joined_right {
                let (l_cluster, last_u) = emitted[m - 1];
                let last_connects_left = (m > 1) || chain_joined_left;
                let single_borrowed_init =
                    m == 1 && !chain_joined_left && last_u.position == UnitPosition::Init;
                let init_only_inventory = matches!(last_u.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let broken_right = last_u.position == UnitPosition::Medi
                    || (last_u.position == UnitPosition::Init
                        && !single_borrowed_init
                        && !init_only_inventory)
                    || (last_u.position == UnitPosition::Isol && last_connects_left);
                if broken_right {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: l_cluster,
                            detail: if keep_detail {
                                format!(
                                    "chain ends with non-final form {:?}:{:?}",
                                    last_u.unit, last_u.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }

            for k in 0..m.saturating_sub(1) {
                let (_, prev_last) = emitted[k];
                let (right_cluster, next_first) = emitted[k + 1];
                let prev_init_only = matches!(prev_last.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let next_init_only = matches!(next_first.unit, WrittenUnit::Zr | WrittenUnit::Cr);
                let prev_cannot_join_right = !prev_init_only
                    && matches!(prev_last.position, UnitPosition::Isol | UnitPosition::Fina);
                let next_cannot_join_left = !next_init_only
                    && matches!(next_first.position, UnitPosition::Isol | UnitPosition::Init);
                if prev_cannot_join_right || next_cannot_join_left {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster: right_cluster,
                            detail: if keep_detail {
                                format!(
                                    "broken interior join {:?}:{:?} -> {:?}:{:?}",
                                    prev_last.unit,
                                    prev_last.position,
                                    next_first.unit,
                                    next_first.position
                                )
                            } else {
                                String::new()
                            },
                        },
                        keep_detail,
                    );
                }
            }

            let keep_chachlag_aa_isol = !(c_idx == 0 && preceded_by_zwnj);
            let cur_seg = raw_segments.last_mut().unwrap();
            for (i, (cluster, u)) in emitted.into_iter().enumerate() {
                if i == 0 && u.unit == WrittenUnit::Aa && u.position == UnitPosition::Isol {
                    if keep_chachlag_aa_isol {
                        if cur_seg
                            .last()
                            .is_some_and(|(_, prev)| prev.unit == WrittenUnit::Mvs)
                        {
                            cur_seg.pop();
                        }
                        cur_seg.push((cluster, u));
                    } else {
                        cur_seg.push((
                            cluster,
                            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
                        ));
                    }
                } else {
                    cur_seg.push((cluster, u));
                }
            }
        }
    }

    let mut zwnj_segments: Vec<Vec<PositionedWrittenUnit>> = Vec::with_capacity(raw_segments.len());
    let mut units: Vec<PositionedWrittenUnit> = Vec::new();
    for raw_seg in raw_segments {
        let mut clean_seg: Vec<PositionedWrittenUnit> = Vec::with_capacity(raw_seg.len());
        for i in 0..raw_seg.len() {
            let (cluster, rec) = raw_seg[i];
            if rec.unit == WrittenUnit::Mvs {
                match raw_seg.get(i + 1).map(|&(_, nxt)| nxt) {
                    Some(PositionedWrittenUnit {
                        unit: WrittenUnit::Aa,
                        position: UnitPosition::Isol,
                    }) => continue,
                    Some(PositionedWrittenUnit {
                        position: UnitPosition::Init | UnitPosition::Isol,
                        ..
                    }) => clean_seg.push(rec),
                    Some(PositionedWrittenUnit {
                        position: UnitPosition::Medi | UnitPosition::Fina,
                        ..
                    }) => continue,
                    None
                    | Some(PositionedWrittenUnit {
                        position: UnitPosition::Control,
                        ..
                    }) => {
                        diagnostics.push(
                            DiagnosticIssue::ChainPositionBreak {
                                cluster,
                                detail: if keep_detail {
                                    "dangling Mvs control without following initial/isolated suffix"
                                        .to_owned()
                                } else {
                                    String::new()
                                },
                            },
                            keep_detail,
                        );
                        continue;
                    }
                }
            } else {
                clean_seg.push(rec);
            }
        }
        units.extend_from_slice(&clean_seg);
        zwnj_segments.push(clean_seg);
    }

    diagnostics.shaped_unit_count += units.len();
    if units.is_empty() {
        push_passthrough(segments, &run.raw_slice);
    } else {
        segments.push(Segment::MongolianRun {
            start_cluster: run.start_cluster,
            raw_slice: run.raw_slice,
            units,
            zwnj_segments,
        });
    }
}
