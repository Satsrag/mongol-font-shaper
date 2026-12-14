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
    is_zcode_nirugu, split_zcode_shape_subchains, zcode_punctuation, ZCodeChainItem, ZCodeShape,
};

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

struct FontBackedShaper {
    font: Font,
    plan: ShapePlan,
    table: Vec<CompiledGlyph>,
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
            ShaperBackend::Font(fb) => {
                let raw_infos = Self::run_harfrust(fb, &chars)?;
                Ok(raw_infos
                    .into_iter()
                    .map(|(gid, cluster)| {
                        let idx = (cluster as usize).min(chars.len() - 1);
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
                        ShapedGlyphRecord {
                            glyph_id: gid,
                            glyph_name,
                            cluster: idx,
                            ch: chars[idx],
                            entry,
                        }
                    })
                    .collect())
            }
            ShaperBackend::BuiltinMenkPua => Ok(shape_char_glyphs(&chars, menk_char_glyph_record)),
            ShaperBackend::BuiltinZCode => Ok(shape_char_glyphs(&chars, zcode_char_glyph_record)),
        }
    }

    /// Output 1: Shape `text` into [`PositionedWrittenUnit`] records (flattened across Mongolian runs).
    /// 输出格式 1：将输入文本塑形为 [`PositionedWrittenUnit`] 序列（自动拆解合字、校验词串连写位置并合并冗余控制符）。
    pub fn shape_positioned(
        &self,
        text: &str,
    ) -> Result<ShapedOutput<Vec<PositionedWrittenUnit>>, Error> {
        let plan = self.analyze_text(text, true)?;
        let value = plan
            .segments
            .into_iter()
            .filter_map(|seg| match seg {
                Segment::MongolianRun { units, .. } => Some(units),
                Segment::Passthrough(_) => None,
            })
            .flatten()
            .collect();
        Ok(ShapedOutput {
            value,
            diagnostics: plan.diagnostics,
        })
    }

    /// Output 2: Shape `text` into canonical [`WrittenUnit`] sequences (matching `mongol-norm`'s contract).
    /// 输出格式 2：将输入文本塑形为标准 [`WrittenUnit`] 序列（与 `mongol-norm` 输出契约对齐）。
    pub fn shape_units(&self, text: &str) -> Result<ShapedOutput<Vec<WrittenUnit>>, Error> {
        let mut plan = self.analyze_text(text, true)?;
        let shaper = utn57_shaper();
        let mut out_units = Vec::new();
        for seg in &plan.segments {
            if let Segment::MongolianRun {
                start_cluster,
                units,
                ..
            } = seg
            {
                out_units.extend(canonicalize_run_units(
                    shaper,
                    *start_cluster,
                    units,
                    &mut plan.diagnostics,
                ));
            }
        }
        Ok(ShapedOutput {
            value: out_units,
            diagnostics: plan.diagnostics,
        })
    }

    /// Convenience helper formatting [`FontShaper::shape_units`] with `+`, preserving passthrough spans.
    /// 便捷输出函数：将每个词段的 `WrittenUnit` 用 `+` 连接，多词之间保留透传片段。
    pub fn shape_units_str(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        let mut plan = self.analyze_text(text, true)?;
        let shaper = utn57_shaper();
        let mut out = String::with_capacity(text.len() * 2);
        for seg in &plan.segments {
            match seg {
                Segment::Passthrough(s) => out.push_str(s),
                Segment::MongolianRun {
                    start_cluster,
                    units,
                    ..
                } => {
                    let word_units = canonicalize_run_units(
                        shaper,
                        *start_cluster,
                        units,
                        &mut plan.diagnostics,
                    );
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

    /// Output 3: Convert complete text into canonical UTN #57 Mongolian Unicode text, preserving
    /// non-Mongolian spans verbatim.
    ///
    /// 输出格式 3：将完整文本转换为标准 UTN #57 蒙古文 Unicode 文本，原样保留非蒙文片段。
    pub fn normalize_text(&self, text: &str) -> Result<ShapedOutput<String>, Error> {
        self.normalize_text_internal(text, true)
    }

    /// Fast defect-only evaluation used during corpus-wide batch font detection (`keep_detail = false`).
    /// 语料级批量字体探测专用的快速评估接口（仅统计各项错码计数与归一化文本）。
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
                } => match normalize_positioned_run(shaper, &units) {
                    Ok(canonical) => out.push_str(&canonical),
                    Err(err) => {
                        plan.diagnostics.push(
                            DiagnosticIssue::NormalizationFallback {
                                cluster: start_cluster,
                                detail: diag_detail(keep_detail, || err.to_string()),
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
        match &self.backend {
            ShaperBackend::Font(fb) => {
                analyze_font_text(fb, self.encoding_class, text, keep_detail)
            }
            ShaperBackend::BuiltinMenkPua => Ok(analyze_menk_pua_text(text, keep_detail)),
            ShaperBackend::BuiltinZCode => Ok(analyze_zcode_text(text, keep_detail)),
        }
    }
}

// ============================================================================
// Shared Normalization & Run Pipeline / 共享规范化与词串收尾管线
// ============================================================================

fn shape_char_glyphs(
    chars: &[char],
    classify: fn(char) -> (Option<String>, CompiledGlyph),
) -> Vec<ShapedGlyphRecord> {
    chars
        .iter()
        .enumerate()
        .map(|(idx, &ch)| {
            let (glyph_name, entry) = classify(ch);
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

fn canonicalize_run_units(
    shaper: &Shaper,
    start_cluster: usize,
    units: &[PositionedWrittenUnit],
    diagnostics: &mut Diagnostics,
) -> Vec<WrittenUnit> {
    match shaper.canonical_positioned_units(units) {
        Ok(canonical) => canonical,
        Err(err) => {
            diagnostics.push(
                DiagnosticIssue::NormalizationFallback {
                    cluster: start_cluster,
                    detail: err.to_string(),
                },
                true,
            );
            let plain: Vec<WrittenUnit> = units.iter().map(|u| u.unit).collect();
            shaper.canonical_units(&plain)
        }
    }
}

fn normalize_positioned_run(
    shaper: &Shaper,
    units: &[PositionedWrittenUnit],
) -> Result<String, mongol_norm::Error> {
    if units.is_empty() {
        return Ok(String::new());
    }
    match shaper.normalize_positioned_written_units(units) {
        Ok(s) => Ok(s),
        Err(_) => {
            let plain: Vec<WrittenUnit> = units.iter().map(|u| u.unit).collect();
            shaper.normalize_written_units(&plain)
        }
    }
}

#[inline]
fn diag_detail(keep_detail: bool, f: impl FnOnce() -> String) -> String {
    if keep_detail {
        f()
    } else {
        String::new()
    }
}

#[inline]
fn slot_position(connects_left: bool, connects_right: bool) -> Position {
    match (connects_left, connects_right) {
        (false, false) => Position::Isol,
        (false, true) => Position::Init,
        (true, true) => Position::Medi,
        (true, false) => Position::Fina,
    }
}

enum Segment {
    Passthrough(String),
    MongolianRun {
        start_cluster: usize,
        raw_slice: String,
        units: Vec<PositionedWrittenUnit>,
    },
}

#[derive(Default)]
struct TextAnalysis {
    segments: Vec<Segment>,
    diagnostics: Diagnostics,
}

#[derive(Clone, Copy)]
enum RunToken<L> {
    Letter { cluster: usize, payload: L },
    Control { cluster: usize, unit: WrittenUnit },
}

impl<L> RunToken<L> {
    fn cluster(&self) -> usize {
        match self {
            Self::Letter { cluster, .. } | Self::Control { cluster, .. } => *cluster,
        }
    }

    fn is_nirugu(&self) -> bool {
        matches!(
            self,
            Self::Control {
                unit: WrittenUnit::Nirugu,
                ..
            }
        )
    }
}

struct SpanSink<'a> {
    raw_units: &'a mut Vec<(usize, PositionedWrittenUnit)>,
    diagnostics: &'a mut Diagnostics,
    keep_detail: bool,
}

impl SpanSink<'_> {
    fn push_chain_break(&mut self, cluster: usize, detail: impl FnOnce() -> String) {
        self.diagnostics.push(
            DiagnosticIssue::ChainPositionBreak {
                cluster,
                detail: diag_detail(self.keep_detail, detail),
            },
            self.keep_detail,
        );
    }
}

trait SpanEmitter {
    type Letter: Copy;

    fn emit_span(
        &self,
        filtered: &[RunToken<Self::Letter>],
        span: std::ops::Range<usize>,
        run_bounds: (usize, usize),
        sink: &mut SpanSink<'_>,
    );
}

struct ActiveRun<L> {
    start_cluster: usize,
    end_cluster: usize,
    raw_slice: String,
    tokens: Vec<RunToken<L>>,
}

struct TextBuilder<E: SpanEmitter> {
    emitter: E,
    segments: Vec<Segment>,
    diagnostics: Diagnostics,
    current_run: Option<ActiveRun<E::Letter>>,
    keep_detail: bool,
}

impl<E: SpanEmitter> TextBuilder<E> {
    fn new(emitter: E, keep_detail: bool) -> Self {
        Self {
            emitter,
            segments: Vec::new(),
            diagnostics: Diagnostics::default(),
            current_run: None,
            keep_detail,
        }
    }

    fn in_run(&self) -> bool {
        self.current_run.is_some()
    }

    fn ensure_run(
        &mut self,
        start_cluster: usize,
        end_cluster: usize,
    ) -> &mut ActiveRun<E::Letter> {
        let run = self.current_run.get_or_insert_with(|| ActiveRun {
            start_cluster,
            end_cluster,
            raw_slice: String::new(),
            tokens: Vec::new(),
        });
        run.end_cluster = end_cluster;
        run
    }

    fn push_char_token(&mut self, cluster: usize, ch: char, token: RunToken<E::Letter>) {
        let run = self.ensure_run(cluster, cluster + 1);
        run.raw_slice.push(ch);
        run.tokens.push(token);
    }

    fn push_slice_tokens(
        &mut self,
        c_start: usize,
        c_end: usize,
        slice: &[char],
        tokens: impl IntoIterator<Item = RunToken<E::Letter>>,
    ) {
        let run = self.ensure_run(c_start, c_end);
        run.raw_slice.extend(slice.iter());
        run.tokens.extend(tokens);
    }

    fn push_silent_slice(&mut self, c_start: usize, c_end: usize, slice: &[char]) {
        let run = self.ensure_run(c_start, c_end);
        run.raw_slice.extend(slice.iter());
    }

    fn push_diagnostic(&mut self, issue: DiagnosticIssue) {
        self.diagnostics.push(issue, self.keep_detail);
    }

    fn push_passthrough(&mut self, text: &str) {
        push_passthrough(&mut self.segments, text);
    }

    fn passthrough_char(&mut self, ch: char) {
        self.flush_run();
        let mut buf = [0u8; 4];
        push_passthrough(&mut self.segments, ch.encode_utf8(&mut buf));
    }

    fn notdef_char(&mut self, cluster: usize, ch: char) {
        self.flush_run();
        self.push_diagnostic(DiagnosticIssue::NotDef {
            cluster,
            codepoint: ch as u32,
        });
        let mut buf = [0u8; 4];
        push_passthrough(&mut self.segments, ch.encode_utf8(&mut buf));
    }

    fn flush_run(&mut self) {
        if let Some(run) = self.current_run.take() {
            finalize_run_tokens(
                &self.emitter,
                run,
                &mut self.segments,
                &mut self.diagnostics,
                self.keep_detail,
            );
        }
    }

    fn finish(mut self) -> TextAnalysis {
        self.flush_run();
        TextAnalysis {
            segments: self.segments,
            diagnostics: self.diagnostics,
        }
    }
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

/// Merge consecutive `Mvs`/`Zwnj` controls and drop redundant `Zwnj` adjacent to `Mvs`.
/// 合并连续 `Mvs`/`Zwnj` 控制符，并消除紧邻 `Mvs` 的冗余 `Zwnj`。
fn filter_run_controls<L>(tokens: Vec<RunToken<L>>) -> Vec<RunToken<L>> {
    let mut filtered: Vec<RunToken<L>> = Vec::with_capacity(tokens.len());
    for tok in tokens {
        match tok {
            RunToken::Control {
                unit: WrittenUnit::Mvs,
                ..
            } => {
                while matches!(
                    filtered.last(),
                    Some(RunToken::Control {
                        unit: WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    filtered.pop();
                }
                if !matches!(
                    filtered.last(),
                    Some(RunToken::Control {
                        unit: WrittenUnit::Mvs,
                        ..
                    })
                ) {
                    filtered.push(tok);
                }
            }
            RunToken::Control {
                unit: WrittenUnit::Zwnj,
                ..
            } => {
                if !matches!(
                    filtered.last(),
                    Some(RunToken::Control {
                        unit: WrittenUnit::Mvs | WrittenUnit::Zwnj,
                        ..
                    })
                ) {
                    filtered.push(tok);
                }
            }
            other => filtered.push(other),
        }
    }
    filtered
}

trait SubchainSlot {
    fn cluster(&self) -> usize;
    fn units(&self) -> &[PositionedWrittenUnit];
}

impl SubchainSlot for (usize, &[PositionedWrittenUnit]) {
    fn cluster(&self) -> usize {
        self.0
    }

    fn units(&self) -> &[PositionedWrittenUnit] {
        self.1
    }
}

impl SubchainSlot for (usize, PositionedWrittenUnit) {
    fn cluster(&self) -> usize {
        self.0
    }

    fn units(&self) -> &[PositionedWrittenUnit] {
        std::slice::from_ref(&self.1)
    }
}

/// Validate subchain boundary and interior positions, then append units to `raw_units`
/// (popping any preceding `Mvs` before detached `Aa:isol`).
///
/// 校验子链首尾及内部连写位置，随后写入 `raw_units`（并在独立 `Aa:isol` 前弹出冗余 `Mvs`）。
fn commit_subchain<S: SubchainSlot>(
    slots: &[S],
    joined_left: bool,
    joined_right: bool,
    sink: &mut SpanSink<'_>,
) {
    let m = slots.len();
    if m == 0 {
        return;
    }

    // Left boundary (`k == 0` when `!joined_left`).
    if !joined_left {
        if let Some(&first_u) = slots[0].units().first() {
            let first_connects_right = (m > 1) || joined_right;
            let broken_left = matches!(first_u.position, UnitPosition::Medi | UnitPosition::Fina)
                || (first_u.position == UnitPosition::Isol && first_connects_right);
            if broken_left {
                sink.push_chain_break(slots[0].cluster(), || {
                    format!(
                        "chain starts with non-initial form {:?}:{:?}",
                        first_u.unit, first_u.position
                    )
                });
            }
        }
    }

    // Right boundary (`k == m - 1` when `!joined_right`).
    if !joined_right {
        let last_slot = &slots[m - 1];
        let l_slice = last_slot.units();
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
                sink.push_chain_break(last_slot.cluster(), || {
                    format!(
                        "chain ends with non-final form {:?}:{:?}",
                        last_u.unit, last_u.position
                    )
                });
            }
        }
    }

    // Interior transitions (`0 .. m - 1`).
    for k in 0..m.saturating_sub(1) {
        if let (Some(&prev_last), Some(&next_first)) =
            (slots[k].units().last(), slots[k + 1].units().first())
        {
            let prev_init_only = matches!(prev_last.unit, WrittenUnit::Zr | WrittenUnit::Cr);
            let next_init_only = matches!(next_first.unit, WrittenUnit::Zr | WrittenUnit::Cr);
            let prev_cannot_join_right = !prev_init_only
                && matches!(prev_last.position, UnitPosition::Isol | UnitPosition::Fina);
            let next_cannot_join_left = !next_init_only
                && matches!(next_first.position, UnitPosition::Isol | UnitPosition::Init);
            if prev_cannot_join_right || next_cannot_join_left {
                sink.push_chain_break(slots[k + 1].cluster(), || {
                    format!(
                        "broken interior join {:?}:{:?} -> {:?}:{:?}",
                        prev_last.unit, prev_last.position, next_first.unit, next_first.position
                    )
                });
            }
        }
    }

    for (k, slot) in slots.iter().enumerate() {
        let cluster = slot.cluster();
        for (u_idx, &u) in slot.units().iter().enumerate() {
            if k == 0
                && u_idx == 0
                && u.unit == WrittenUnit::Aa
                && u.position == UnitPosition::Isol
                && sink
                    .raw_units
                    .last()
                    .is_some_and(|(_, prev)| prev.unit == WrittenUnit::Mvs)
            {
                sink.raw_units.pop();
            }
            sink.raw_units.push((cluster, u));
        }
    }
}

/// Shared finalizer for all three backends: filters controls, delegates each contiguous letter span
/// to `emitter`, sanitizes dangling `Mvs` controls, and emits a [`Segment`].
///
/// 三套后端共用的词串收尾器：过滤控制符、将连续字母段交由 `emitter` 切链、清理悬空 `Mvs` 并输出 [`Segment`]。
fn finalize_run_tokens<E: SpanEmitter>(
    emitter: &E,
    run: ActiveRun<E::Letter>,
    segments: &mut Vec<Segment>,
    diagnostics: &mut Diagnostics,
    keep_detail: bool,
) {
    let filtered = filter_run_controls(run.tokens);
    let mut raw_units: Vec<(usize, PositionedWrittenUnit)> = Vec::new();
    let mut sink = SpanSink {
        raw_units: &mut raw_units,
        diagnostics,
        keep_detail,
    };
    let mut idx = 0usize;

    while idx < filtered.len() {
        if let RunToken::Control { cluster, unit } = filtered[idx] {
            if unit != WrittenUnit::Zwnj {
                sink.raw_units.push((
                    cluster,
                    PositionedWrittenUnit::new(unit, UnitPosition::Control),
                ));
            }
            idx += 1;
            continue;
        }

        let span_start = idx;
        while matches!(filtered.get(idx), Some(RunToken::Letter { .. })) {
            idx += 1;
        }
        emitter.emit_span(
            &filtered,
            span_start..idx,
            (run.start_cluster, run.end_cluster),
            &mut sink,
        );
    }

    // Sanitize dangling `Mvs:control` so `mongol-norm` never sees redundant or orphaned `Mvs`.
    let mut units: Vec<PositionedWrittenUnit> = Vec::with_capacity(raw_units.len());
    for (i, &(cluster, rec)) in raw_units.iter().enumerate() {
        if rec.unit == WrittenUnit::Mvs {
            match raw_units.get(i + 1).map(|&(_, nxt)| nxt) {
                Some(PositionedWrittenUnit {
                    unit: WrittenUnit::Aa,
                    position: UnitPosition::Isol,
                })
                | Some(PositionedWrittenUnit {
                    position: UnitPosition::Medi | UnitPosition::Fina,
                    ..
                }) => continue,
                Some(PositionedWrittenUnit {
                    position: UnitPosition::Init | UnitPosition::Isol,
                    ..
                }) => units.push(rec),
                None
                | Some(PositionedWrittenUnit {
                    position: UnitPosition::Control,
                    ..
                }) => {
                    diagnostics.push(
                        DiagnosticIssue::ChainPositionBreak {
                            cluster,
                            detail: diag_detail(keep_detail, || {
                                "dangling Mvs control without following initial/isolated suffix"
                                    .to_owned()
                            }),
                        },
                        keep_detail,
                    );
                }
            }
        } else {
            units.push(rec);
        }
    }

    diagnostics.shaped_unit_count += units.len();
    if units.is_empty() {
        push_passthrough(segments, &run.raw_slice);
    } else {
        segments.push(Segment::MongolianRun {
            start_cluster: run.start_cluster,
            raw_slice: run.raw_slice,
            units,
        });
    }
}

type SubchainList<T> = Vec<Vec<(usize, T)>>;

/// Shared subchain emitter for built-in table-driven backends (Menk PUA and ZCode).
/// 内置查表后端（蒙科立私用区与 ZCode）共用的子链切分与提交辅助函数。
fn emit_split_subchains<L: Copy, Item>(
    filtered: &[RunToken<L>],
    span: std::ops::Range<usize>,
    split: fn(&[(usize, L)]) -> SubchainList<Item>,
    mut map_item: impl FnMut(usize, Item, Position, &mut SpanSink<'_>) -> PositionedWrittenUnit,
    sink: &mut SpanSink<'_>,
) {
    let pairs: Vec<(usize, L)> = filtered[span.start..span.end]
        .iter()
        .map(|tok| match *tok {
            RunToken::Letter { cluster, payload } => (cluster, payload),
            RunToken::Control { .. } => unreachable!(),
        })
        .collect();
    let span_joined_left = span.start > 0 && filtered[span.start - 1].is_nirugu();
    let span_joined_right = span.end < filtered.len() && filtered[span.end].is_nirugu();

    let subchains = split(&pairs);
    let num_chains = subchains.len();
    for (c_idx, chain) in subchains.into_iter().enumerate() {
        let m = chain.len();
        if m == 0 {
            continue;
        }
        let joined_left = c_idx == 0 && span_joined_left;
        let joined_right = c_idx + 1 == num_chains && span_joined_right;
        let emitted: Vec<(usize, PositionedWrittenUnit)> = chain
            .into_iter()
            .enumerate()
            .map(|(i, (cluster, item))| {
                let pos = slot_position((i > 0) || joined_left, (i + 1 < m) || joined_right);
                (cluster, map_item(cluster, item, pos, sink))
            })
            .collect();
        commit_subchain(&emitted, joined_left, joined_right, sink);
    }
}

// ============================================================================
// External Font Backend (`harfrust` + `FontProfile`)
// 外部字体后端（`harfrust` + `FontProfile`）
// ============================================================================

struct ClusterGroup<'a> {
    c_start: usize,
    c_end: usize,
    glyphs: &'a [(u16, u32)],
}

#[derive(Clone, Copy)]
struct GlyphSlots<'a> {
    isol: &'a [PositionedWrittenUnit],
    init: &'a [PositionedWrittenUnit],
    medi: &'a [PositionedWrittenUnit],
    fina: &'a [PositionedWrittenUnit],
}

impl<'a> GlyphSlots<'a> {
    fn select(self, pos: Position) -> &'a [PositionedWrittenUnit] {
        match pos {
            Position::Isol => self.isol,
            Position::Init => self.init,
            Position::Medi => self.medi,
            Position::Fina => self.fina,
        }
    }
}

fn group_harfrust_clusters<'a>(
    raw_infos: &'a [(u16, u32)],
    char_len: usize,
) -> Vec<ClusterGroup<'a>> {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < raw_infos.len() {
        let c_start = (raw_infos[i].1 as usize).min(char_len - 1);
        let mut j = i + 1;
        while j < raw_infos.len() && (raw_infos[j].1 as usize) <= c_start {
            j += 1;
        }
        let c_end = if j < raw_infos.len() {
            (raw_infos[j].1 as usize).min(char_len).max(c_start + 1)
        } else {
            char_len
        };
        groups.push(ClusterGroup {
            c_start,
            c_end,
            glyphs: &raw_infos[i..j],
        });
        i = j;
    }
    groups
}

fn ensure_leading_control<L>(items: &mut Vec<RunToken<L>>, cluster: usize, unit: WrittenUnit) {
    if !matches!(items.first(), Some(RunToken::Control { unit: u, .. }) if *u == unit) {
        items.insert(0, RunToken::Control { cluster, unit });
    }
}

fn analyze_font_text(
    fb: &FontBackedShaper,
    encoding_class: EncodingClass,
    text: &str,
    keep_detail: bool,
) -> Result<TextAnalysis, Error> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Ok(TextAnalysis::default());
    }

    let raw_infos = FontShaper::run_harfrust(fb, &chars)?;
    let groups = group_harfrust_clusters(&raw_infos, chars.len());
    let mut builder = TextBuilder::new(
        FontSpanEmitter {
            chars: &chars,
            encoding_class,
        },
        keep_detail,
    );

    if let Some(first) = groups.first().filter(|g| g.c_start > 0) {
        let prefix: String = chars[..first.c_start].iter().collect();
        builder.push_passthrough(&prefix);
    }

    for (g_idx, group) in groups.iter().enumerate() {
        let slice_chars = &chars[group.c_start..group.c_end];
        let first_ch = slice_chars[0];
        let next_has_mapped = groups.get(g_idx + 1).is_some_and(|ng| {
            ng.glyphs.iter().any(|&(ngid, _)| {
                matches!(
                    fb.table.get(ngid as usize),
                    Some(CompiledGlyph::Units { .. } | CompiledGlyph::Control(_))
                )
            })
        });
        let pua_mvs_bridge = encoding_class == EncodingClass::Pua
            && slice_chars.len() == 1
            && matches!(first_ch, '\u{180E}' | '\u{202F}')
            && (builder.in_run() || next_has_mapped);
        let non_unicode_joiner = encoding_class != EncodingClass::Unicode
            && slice_chars.len() == 1
            && matches!(first_ch, '\u{200C}' | '\u{200D}' | '\u{FEFF}');
        let all_external_passthrough = || {
            slice_chars
                .iter()
                .all(|&c| is_safe_external_passthrough(c, encoding_class))
        };

        let mut group_items: Vec<RunToken<GlyphSlots<'_>>> = Vec::new();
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
                    group_items.push(RunToken::Letter {
                        cluster: group.c_start,
                        payload: GlyphSlots {
                            isol,
                            init,
                            medi,
                            fina,
                        },
                    });
                }
                CompiledGlyph::Control(unit) => {
                    is_pure_silent = false;
                    group_items.push(RunToken::Control {
                        cluster: group.c_start,
                        unit: *unit,
                    });
                }
                CompiledGlyph::Silent => {}
                CompiledGlyph::Passthrough => {
                    is_pure_silent = false;
                }
                CompiledGlyph::VisibleFvs => {
                    is_pure_silent = false;
                    builder.push_diagnostic(DiagnosticIssue::VisibleFvs {
                        cluster: group.c_start,
                        glyph_id: gid,
                    });
                }
                CompiledGlyph::NotDef => {
                    if non_unicode_joiner && matches!(first_ch, '\u{200D}' | '\u{FEFF}') {
                        // Silent joiner/BOM absent from non-Unicode cmap.
                    } else {
                        is_pure_silent = false;
                        if !(pua_mvs_bridge || non_unicode_joiner || all_external_passthrough()) {
                            builder.push_diagnostic(DiagnosticIssue::NotDef {
                                cluster: group.c_start,
                                codepoint: first_ch as u32,
                            });
                        }
                    }
                }
                CompiledGlyph::Unmapped { has_ink } => {
                    is_pure_silent = false;
                    let ignorable =
                        pua_mvs_bridge || (!*has_ink && is_ignorable_mongolian_control(first_ch));
                    if !ignorable && !all_external_passthrough() {
                        builder.push_diagnostic(DiagnosticIssue::UnmappedGlyph {
                            cluster: group.c_start,
                            glyph_id: gid,
                            codepoint: first_ch as u32,
                        });
                    }
                }
            }
        }

        // Preserve `U+180E`/`U+202F` as `Mvs` and `U+200C` as `Zwnj` inside/leading a run.
        if matches!(first_ch, '\u{180E}' | '\u{202F}') && (builder.in_run() || pua_mvs_bridge) {
            ensure_leading_control(&mut group_items, group.c_start, WrittenUnit::Mvs);
        } else if first_ch == '\u{200C}' && builder.in_run() {
            ensure_leading_control(&mut group_items, group.c_start, WrittenUnit::Zwnj);
        }

        if !group_items.is_empty() {
            builder.push_slice_tokens(group.c_start, group.c_end, slice_chars, group_items);
        } else if is_pure_silent && (builder.in_run() || first_ch == '\u{200D}') {
            builder.push_silent_slice(group.c_start, group.c_end, slice_chars);
        } else {
            builder.flush_run();
            let raw: String = slice_chars.iter().collect();
            builder.push_passthrough(&raw);
        }
    }

    Ok(builder.finish())
}

struct FontSpanEmitter<'a> {
    chars: &'a [char],
    encoding_class: EncodingClass,
}

impl<'a> SpanEmitter for FontSpanEmitter<'a> {
    type Letter = GlyphSlots<'a>;

    fn emit_span(
        &self,
        filtered: &[RunToken<GlyphSlots<'a>>],
        span: std::ops::Range<usize>,
        (run_start, run_end): (usize, usize),
        sink: &mut SpanSink<'_>,
    ) {
        let chars = self.chars;
        let mut sub_start = span.start;
        while sub_start < span.end {
            let mut sub_end = sub_start + 1;
            if self.encoding_class == EncodingClass::Pua {
                while sub_end < span.end {
                    let (
                        RunToken::Letter { payload: prev, .. },
                        RunToken::Letter { payload: curr, .. },
                    ) = (filtered[sub_end - 1], filtered[sub_end])
                    else {
                        unreachable!()
                    };
                    if pua_breaks_subchain_between(sub_end - 1 == sub_start, prev, curr) {
                        break;
                    }
                    sub_end += 1;
                }
            } else {
                sub_end = span.end;
            }

            let sub = &filtered[sub_start..sub_end];
            let m = sub.len();
            let first_cluster = sub[0].cluster();
            let last_cluster = sub[m - 1].cluster();

            let left_bound = if sub_start > 0 {
                filtered[sub_start - 1].cluster()
            } else {
                run_start
            };
            let right_bound = if sub_end < filtered.len() {
                filtered[sub_end].cluster()
            } else {
                run_end.min(chars.len())
            };

            let explicit_left_zwj = chars
                .get(left_bound..=first_cluster.min(chars.len().saturating_sub(1)))
                .is_some_and(|s| s.contains(&'\u{200D}'));
            let explicit_right_zwj = chars
                .get(last_cluster..right_bound)
                .is_some_and(|s| s.contains(&'\u{200D}'));

            let joined_left =
                explicit_left_zwj || (sub_start > 0 && filtered[sub_start - 1].is_nirugu());
            let joined_right =
                explicit_right_zwj || (sub_end < filtered.len() && filtered[sub_end].is_nirugu());

            let selected_slices: Vec<(usize, &[PositionedWrittenUnit])> = sub
                .iter()
                .enumerate()
                .map(|(k, tok)| {
                    let RunToken::Letter { cluster, payload } = *tok else {
                        unreachable!()
                    };
                    let pos = slot_position((k > 0) || joined_left, (k + 1 < m) || joined_right);
                    (cluster, payload.select(pos))
                })
                .collect();

            commit_subchain(&selected_slices, joined_left, joined_right, sink);
            sub_start = sub_end;
        }
    }
}

fn pua_breaks_subchain_between(
    prev_is_sub_start: bool,
    prev: GlyphSlots<'_>,
    curr: GlyphSlots<'_>,
) -> bool {
    // 1. Previous PUA glyph is strictly right-closed (`only_fina`).
    if prev
        .medi
        .last()
        .is_some_and(|u| matches!(u.position, UnitPosition::Fina | UnitPosition::Isol))
    {
        return true;
    }

    // 2. Current PUA glyph is strictly left-closed (`only_init`), excluding `Zr`/`Cr`.
    if curr.medi.first().is_some_and(|u| {
        matches!(u.position, UnitPosition::Init | UnitPosition::Isol)
            && !matches!(u.unit, WrittenUnit::Zr | WrittenUnit::Cr)
    }) {
        return true;
    }

    // 3. Single-unit `Aa` tail joins only onto an open `A`/`I`/`O` (`Init`|`Medi`).
    let is_single_aa = curr.isol
        == [PositionedWrittenUnit::new(
            WrittenUnit::Aa,
            UnitPosition::Isol,
        )]
        && curr.fina
            == [PositionedWrittenUnit::new(
                WrittenUnit::Aa,
                UnitPosition::Fina,
            )];
    if is_single_aa {
        let prev_active = if prev_is_sub_start {
            prev.init
        } else {
            prev.medi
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

fn is_ignorable_mongolian_control(ch: char) -> bool {
    matches!(ch as u32, 0x180B..=0x180F | 0x200C | 0x200D | 0xFEFF)
}

/// Returns `true` when `ch` is clearly outside the active Mongolian encoding's code space.
/// 判断字符 `ch` 是否明确属于当前蒙文编码字形空间之外的常规透传字符。
fn is_safe_external_passthrough(ch: char, encoding: EncodingClass) -> bool {
    let cp = ch as u32;
    if ch.is_whitespace() && cp != 0x180E && cp != 0x202F {
        return true;
    }
    // Standard Mongolian punctuation & digits (`U+1800..U+1806`, `U+1808..U+1809`, `U+1810..U+1819`).
    if matches!(cp, 0x1800..=0x1806 | 0x1808..=0x1809 | 0x1810..=0x1819) {
        return true;
    }
    // ASCII is external passthrough except for `LatinMapped` fonts (`0x21..=0x7E`).
    if matches!(cp, 0x0021..=0x007E) {
        return encoding != EncodingClass::LatinMapped;
    }
    !matches!(
        cp,
        0x1800..=0x18AF | 0x200C..=0x200D | 0x202F | 0xE000..=0xF8FF | 0xFEFF
    )
}

// ============================================================================
// Built-in Zero-Font Menksoft PUA Backend / 内置免字体蒙科立私用区后端
// ============================================================================

#[derive(Clone, Copy)]
enum MenkCharKind {
    Shapes(&'static [MenkShape]),
    Nirugu,
    Passthrough,
    NotDef,
}

fn classify_menk_pua_char(ch: char) -> MenkCharKind {
    if let Some(shapes) = menk_char_shapes(ch) {
        MenkCharKind::Shapes(shapes)
    } else if is_menk_pua_nirugu(ch) {
        MenkCharKind::Nirugu
    } else if is_menk_pua_passthrough(ch) || is_safe_external_passthrough(ch, EncodingClass::Pua) {
        MenkCharKind::Passthrough
    } else {
        MenkCharKind::NotDef
    }
}

fn menk_char_glyph_record(ch: char) -> (Option<String>, CompiledGlyph) {
    match classify_menk_pua_char(ch) {
        MenkCharKind::Shapes(shapes) => {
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
        }
        MenkCharKind::Nirugu => (
            Some("Nirugu".to_owned()),
            CompiledGlyph::Control(WrittenUnit::Nirugu),
        ),
        MenkCharKind::Passthrough => (None, CompiledGlyph::Passthrough),
        MenkCharKind::NotDef => (None, CompiledGlyph::NotDef),
    }
}

struct MenkSpanEmitter;

impl SpanEmitter for MenkSpanEmitter {
    type Letter = char;

    fn emit_span(
        &self,
        filtered: &[RunToken<char>],
        span: std::ops::Range<usize>,
        _run_bounds: (usize, usize),
        sink: &mut SpanSink<'_>,
    ) {
        emit_split_subchains(
            filtered,
            span,
            split_menk_char_subchains,
            |_cluster, shape, pos, _sink| shape.to_utn57(pos),
            sink,
        );
    }
}

fn analyze_menk_pua_text(text: &str, keep_detail: bool) -> TextAnalysis {
    if text.is_empty() {
        return TextAnalysis::default();
    }

    let mut builder = TextBuilder::new(MenkSpanEmitter, keep_detail);
    for (idx, ch) in text.chars().enumerate() {
        match classify_menk_pua_char(ch) {
            MenkCharKind::Shapes(_) => builder.push_char_token(
                idx,
                ch,
                RunToken::Letter {
                    cluster: idx,
                    payload: ch,
                },
            ),
            MenkCharKind::Nirugu => builder.push_char_token(
                idx,
                ch,
                RunToken::Control {
                    cluster: idx,
                    unit: WrittenUnit::Nirugu,
                },
            ),
            MenkCharKind::Passthrough => builder.passthrough_char(ch),
            MenkCharKind::NotDef => builder.notdef_char(idx, ch),
        }
    }
    builder.finish()
}

// ============================================================================
// Built-in Zero-Font ZCode / Z52 Backend / 内置免字体 ZCode / Z52 后端
// ============================================================================

#[derive(Clone, Copy)]
enum ZCodeCharKind {
    Nirugu,
    Shape(ZCodeShape),
    Nnbsp,
    MappedPunctuation(char),
    Passthrough,
    NotDef,
}

fn classify_zcode_char(ch: char) -> ZCodeCharKind {
    if is_zcode_nirugu(ch) {
        ZCodeCharKind::Nirugu
    } else if let Some(shape) = ZCodeShape::from_char(ch) {
        ZCodeCharKind::Shape(shape)
    } else if ch == '\u{202F}' {
        ZCodeCharKind::Nnbsp
    } else if let Some(mapped) = zcode_punctuation(ch) {
        ZCodeCharKind::MappedPunctuation(mapped)
    } else if ch == '\u{1807}' || is_safe_external_passthrough(ch, EncodingClass::Z52) {
        // `z52.otf` natively passes through all 10 standard Mongolian punctuation marks `U+1800..=U+1809`
        // (including `U+1807`) in addition to the 21 overloaded punctuation codepoints `U+184F..=U+1863`.
        ZCodeCharKind::Passthrough
    } else {
        ZCodeCharKind::NotDef
    }
}

fn zcode_char_glyph_record(ch: char) -> (Option<String>, CompiledGlyph) {
    match classify_zcode_char(ch) {
        ZCodeCharKind::Nirugu => (
            Some("Nirugu".to_owned()),
            CompiledGlyph::Control(WrittenUnit::Nirugu),
        ),
        ZCodeCharKind::Shape(shape) => {
            let to_box = |pos: Position| vec![shape.to_utn57(pos)].into_boxed_slice();
            (
                Some(shape.name().to_owned()),
                CompiledGlyph::Units {
                    isol: to_box(Position::Isol),
                    init: to_box(Position::Init),
                    medi: to_box(Position::Medi),
                    fina: to_box(Position::Fina),
                },
            )
        }
        ZCodeCharKind::Nnbsp => (
            Some("Mvs".to_owned()),
            CompiledGlyph::Control(WrittenUnit::Mvs),
        ),
        ZCodeCharKind::MappedPunctuation(_) | ZCodeCharKind::Passthrough => {
            (None, CompiledGlyph::Passthrough)
        }
        ZCodeCharKind::NotDef => (None, CompiledGlyph::NotDef),
    }
}

struct ZCodeSpanEmitter;

impl SpanEmitter for ZCodeSpanEmitter {
    type Letter = ZCodeShape;

    fn emit_span(
        &self,
        filtered: &[RunToken<ZCodeShape>],
        span: std::ops::Range<usize>,
        _run_bounds: (usize, usize),
        sink: &mut SpanSink<'_>,
    ) {
        emit_split_subchains(
            filtered,
            span,
            split_zcode_shape_subchains,
            |cluster, item, pos, sink| match item {
                ZCodeChainItem::Tailed(u) => u,
                ZCodeChainItem::Shape(shape) => {
                    if shape == ZCodeShape::Tail {
                        sink.push_chain_break(cluster, || {
                            "stray ZCode Tail (U+1866) without combinable predecessor".to_owned()
                        });
                    }
                    shape.to_utn57(pos)
                }
            },
            sink,
        );
    }
}

fn analyze_zcode_text(text: &str, keep_detail: bool) -> TextAnalysis {
    if text.is_empty() {
        return TextAnalysis::default();
    }

    let mut builder = TextBuilder::new(ZCodeSpanEmitter, keep_detail);
    let mut iter = text.chars().enumerate().peekable();

    while let Some((idx, ch)) = iter.next() {
        match classify_zcode_char(ch) {
            ZCodeCharKind::Nirugu => builder.push_char_token(
                idx,
                ch,
                RunToken::Control {
                    cluster: idx,
                    unit: WrittenUnit::Nirugu,
                },
            ),
            ZCodeCharKind::Shape(shape) => builder.push_char_token(
                idx,
                ch,
                RunToken::Letter {
                    cluster: idx,
                    payload: shape,
                },
            ),
            ZCodeCharKind::Nnbsp => {
                // Only bind NNBSP (`U+202F`) into an active ZCode run when a ZCode letter immediately follows.
                let next_has_zcode = iter
                    .peek()
                    .is_some_and(|&(_, next_ch)| ZCodeShape::from_char(next_ch).is_some());
                if builder.in_run() && next_has_zcode {
                    builder.push_char_token(
                        idx,
                        ch,
                        RunToken::Control {
                            cluster: idx,
                            unit: WrittenUnit::Mvs,
                        },
                    );
                } else {
                    builder.passthrough_char(ch);
                }
            }
            ZCodeCharKind::MappedPunctuation(mapped) => builder.passthrough_char(mapped),
            ZCodeCharKind::Passthrough => builder.passthrough_char(ch),
            ZCodeCharKind::NotDef => builder.notdef_char(idx, ch),
        }
    }

    builder.finish()
}
