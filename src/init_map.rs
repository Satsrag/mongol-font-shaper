//! Font inspection, draft `FontProfile` pre-generation (`init-map`), and local HTML/SVG
//! visual calibration page builder.
//!
//! 字体结构检查、家族级 `FontProfile` 预生成（`init-map`）以及本地离线 HTML/SVG 可视化人工标定页生成器。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harfrust::{
    shape, Buffer, BufferFlags, ClusterLevel, Direction, Font, Language, Script, ShapeOptions,
    ShaperFont,
};
use mongol_norm::{Position, PositionedWrittenUnit, TokenDetail, UnitPosition, WrittenUnit};
use read_fonts::collections::IntSet;
use read_fonts::model::glyph::outline::OutlinePen;
use read_fonts::ps::cff::CffFontRef;
use read_fonts::tables::glyf::outline::{Outline, OutlineTables, PathContourStart, Unscaled};
use read_fonts::types::{GlyphId, Tag};
use read_fonts::{FontRef, TableProvider};
use serde::{Deserialize, Serialize};

use crate::error::{format_positioned_unit, Error};
use crate::profile::{
    compile_profile_for_font, extract_font_identity_name, format_positioned_unit_list,
    glyph_has_ink, parse_positioned_unit_list, EncodingClass, FontProfile, GlyphRuleSpec,
    PositionalForms, RuleKind, ShapingProbe, PROFILE_SCHEMA_V1,
};
use crate::shaper::utn57_shaper;

/// Structural summary of a font file returned by [`inspect_font`].
/// [`inspect_font`] 返回的字体文件内部结构与编码特征体检摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontInspectionReport {
    /// Internal PostScript or family name / 字体内部 PostScript 名或家族名。
    pub font_name: String,
    /// Face index inside a `.ttc` collection (`0` for `.ttf`/`.otf`) / 字体集合中的子字体索引。
    pub face_index: u32,
    /// Total number of glyphs / 字形总数。
    pub num_glyphs: u32,
    /// Design units per em (`UPEM`) / 每 Em 设计单位数。
    pub units_per_em: u16,
    /// Outline format (`"glyf"`, `"CFF"`, `"CFF2"`, or `"none"`) / 字形轮廓表格式。
    pub outline_format: String,
    /// Present SFNT layout/shaping tables (e.g. `["GSUB", "GPOS", "GDEF"]` or `["morx"]`) / 包含的关键排版表标签。
    pub layout_tables: Vec<String>,
    /// Count of non-synthesized glyph names in `post`/`CFF` (`0` means `post v3.0` nameless) / 非合成真实字形名数量（为 `0` 表示 `post v3.0` 无名黑盒字体）。
    pub named_glyph_count: usize,
    /// Count of mapped codepoints in `U+1800..=U+18AF` / 标准蒙古文区映射码位数。
    pub mongolian_codepoint_count: usize,
    /// Count of mapped Hudum letter codepoints in `U+1820..=U+1842` / 胡都木基础字母区映射码位数。
    pub hudum_letter_count: usize,
    /// Count of mapped Todo/Sibe/Manchu/AliGali codepoints in `U+1843..=U+18AA` / 托忒/锡伯/满/阿礼嘎礼扩展区码位数。
    pub extended_mongolian_count: usize,
    /// Count of mapped Private Use Area codepoints in `U+E000..=U+F8FF` / 私用区（PUA）映射码位数。
    pub pua_codepoint_count: usize,
    /// Min..Max PUA codepoint range formatted as `"U+E234..U+E34F"`, if any / 私用区码位起止范围。
    pub pua_range: Option<String>,
    /// Count of mapped printable ASCII codepoints in `0x21..=0x7E` / 可见 ASCII 区域映射码位数。
    pub ascii_codepoint_count: usize,
    /// Automatically inferred [`EncodingClass`] / 自动推断的编码流派类别。
    pub inferred_encoding_class: EncodingClass,
}

/// Inspect a font binary and summarize its tables, naming coverage, codepoint ranges, and encoding class.
/// 检查字体二进制结构，汇总其排版表、字形名覆盖度、码位分布及推断的编码类别。
pub fn inspect_font(font_bytes: &[u8], face_index: u32) -> Result<FontInspectionReport, Error> {
    let font = Font::new(font_bytes.to_vec(), face_index).ok_or_else(|| {
        Error::InvalidFont(format!(
            "cannot parse SFNT/TTF/OTF font at face index {face_index} / 无法解析索引 {face_index} 处的字体文件"
        ))
    })?;
    let font_ref = FontRef::from_index(font_bytes, face_index).map_err(|e| {
        Error::InvalidFont(format!(
            "read-fonts failed to parse font header: {e} / 字体表头解析失败: {e}"
        ))
    })?;

    let font_name = extract_font_identity_name(&font);
    let num_glyphs = font.num_glyphs();
    let units_per_em = font.units_per_em();

    let outline_format = if font_ref.data_for_tag(Tag::new(b"glyf")).is_some() {
        "glyf".to_owned()
    } else if font_ref.data_for_tag(Tag::new(b"CFF2")).is_some() {
        "CFF2".to_owned()
    } else if font_ref.data_for_tag(Tag::new(b"CFF ")).is_some() {
        "CFF".to_owned()
    } else {
        "none".to_owned()
    };

    let mut layout_tables = Vec::new();
    for tag_bytes in [
        b"GSUB", b"GPOS", b"GDEF", b"morx", b"kerx", b"aat ", b"cmap", b"post",
    ] {
        if font_ref.data_for_tag(Tag::new(tag_bytes)).is_some() {
            layout_tables.push(
                std::str::from_utf8(tag_bytes)
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            );
        }
    }

    let named_glyph_count = font
        .glyph_names()
        .filter(|(_, gname)| !gname.is_synthesized())
        .count();

    let mut mongolian_codepoint_count = 0usize;
    let mut hudum_letter_count = 0usize;
    let mut extended_mongolian_count = 0usize;
    let mut pua_codepoint_count = 0usize;
    let mut pua_min: Option<u32> = None;
    let mut pua_max: Option<u32> = None;
    let mut ascii_codepoint_count = 0usize;

    for (cp, gid) in font.charmap().iter_unicodes() {
        if gid.to_u32() == 0 {
            continue;
        }
        if (0x1800..=0x18AF).contains(&cp) {
            mongolian_codepoint_count += 1;
        }
        if (0x1820..=0x1842).contains(&cp) {
            hudum_letter_count += 1;
        }
        if (0x1843..=0x18AA).contains(&cp) {
            extended_mongolian_count += 1;
        }
        if (0xE000..=0xF8FF).contains(&cp) {
            pua_codepoint_count += 1;
            pua_min = Some(pua_min.map_or(cp, |m| m.min(cp)));
            pua_max = Some(pua_max.map_or(cp, |m| m.max(cp)));
        }
        if (0x0021..=0x007E).contains(&cp) {
            ascii_codepoint_count += 1;
        }
    }

    let has_dynamic_layout = layout_tables.iter().any(|t| t == "GSUB" || t == "morx");

    let inferred_encoding_class = infer_encoding_class(
        &font_name,
        has_dynamic_layout,
        hudum_letter_count,
        extended_mongolian_count,
        pua_codepoint_count,
        ascii_codepoint_count,
    );

    let pua_range = match (pua_min, pua_max) {
        (Some(lo), Some(hi)) => Some(format!("U+{lo:04X}..U+{hi:04X}")),
        _ => None,
    };

    Ok(FontInspectionReport {
        font_name,
        face_index,
        num_glyphs,
        units_per_em,
        outline_format,
        layout_tables,
        named_glyph_count,
        mongolian_codepoint_count,
        hudum_letter_count,
        extended_mongolian_count,
        pua_codepoint_count,
        pua_range,
        ascii_codepoint_count,
        inferred_encoding_class,
    })
}

fn infer_encoding_class(
    font_name: &str,
    has_dynamic_layout: bool,
    hudum_letter_count: usize,
    extended_mongolian_count: usize,
    pua_codepoint_count: usize,
    ascii_codepoint_count: usize,
) -> EncodingClass {
    let lower = font_name.to_ascii_lowercase();
    if lower.contains("z52")
        || (!has_dynamic_layout && extended_mongolian_count >= 40 && hudum_letter_count >= 20)
    {
        return EncodingClass::Z52;
    }
    if hudum_letter_count >= 25 && has_dynamic_layout {
        return EncodingClass::Unicode;
    }
    if pua_codepoint_count >= 50 {
        return EncodingClass::Pua;
    }
    if hudum_letter_count == 0 && pua_codepoint_count == 0 && ascii_codepoint_count >= 40 {
        return EncodingClass::LatinMapped;
    }
    if hudum_letter_count > 0 {
        EncodingClass::Unicode
    } else {
        EncodingClass::Pua
    }
}

/// Pre-generate a human-editable [`FontProfile`] from a `.ttf` / `.otf` / `.ttc` font binary.
///
/// Strategy:
/// 1. Parse explicit `post` / `CFF` glyph names (Noto / `mongfontbuilder` exact names + vendor control names);
/// 2. Run a built-in canonical Mongolian probe vocabulary through `harfrust` + `mongol-norm` token alignment
///    to populate portable `probes` AND infer glyph units on vendor/nameless Unicode fonts;
/// 3. For `Pua` / `Z52` / `LatinMapped` fonts, enumerate mapped `cmap` codepoints into editable rules.
///
/// 从 `.ttf` / `.otf` / `.ttc` 字体二进制预生成人类可读、可手工编辑的家族级 [`FontProfile`]：
/// 1. 解析 `post` / `CFF` 字形名（对 Noto / `mongfontbuilder` 标准命名及控制符直接给出 100% 精确规则）；
/// 2. 在字体上实测内置蒙古文标准探针词表，自动补充跨 `.ttf`/无名字形 `.otf` 通用的 `probes`，并为蒙科立/奥云/德力海/Baiti 等字体自动推断字形单元映射；
/// 3. 对 `Pua` / `Z52` / `LatinMapped` 等纯码位字体，按 `cmap` 码位导出待人工核对的规则骨架。
pub fn generate_draft_profile(
    font_bytes: &[u8],
    face_index: u32,
    profile_id_opt: Option<&str>,
) -> Result<FontProfile, Error> {
    generate_draft_profile_with_encoding(font_bytes, face_index, profile_id_opt, None)
}

/// Pre-generate a human-editable [`FontProfile`] with an optional explicit [`EncodingClass`] override
/// (e.g. `Some(EncodingClass::Pua)` to extract the Menksoft `U+E234..U+E34F` PUA profile even from a
/// dual-encoded Unicode + PUA font).
///
/// 按可选显式指定的 [`EncodingClass`]（如在双编码字体上强制指定 `Some(EncodingClass::Pua)`）预生成家族级 [`FontProfile`]。
pub fn generate_draft_profile_with_encoding(
    font_bytes: &[u8],
    face_index: u32,
    profile_id_opt: Option<&str>,
    encoding_override: Option<EncodingClass>,
) -> Result<FontProfile, Error> {
    let report = inspect_font(font_bytes, face_index)?;
    let effective_encoding_class = encoding_override.unwrap_or(report.inferred_encoding_class);
    let font = Font::new(font_bytes.to_vec(), face_index)
        .ok_or_else(|| Error::InvalidFont("failed to load font / 无法加载字体".to_owned()))?;

    let profile_id = profile_id_opt
        .map(str::to_owned)
        .unwrap_or_else(|| sanitize_profile_id(&report.font_name));

    let num_glyphs = font.num_glyphs() as usize;

    // Collect non-synthesized glyph names per GID.
    // 收集每个 GID 的真实非合成字形名称。
    let mut gid_to_name: HashMap<u16, String> = HashMap::new();
    for (gid, gname) in font.glyph_names() {
        if !gname.is_synthesized() {
            if let Ok(id16) = u16::try_from(gid.to_u32()) {
                gid_to_name.insert(id16, gname.as_str().to_owned());
            }
        }
    }

    // Collect cmap codepoints per GID.
    // 收集每个 GID 在 `cmap` 中绑定的码位列表。
    let mut gid_to_cps: HashMap<u16, Vec<u32>> = HashMap::new();
    for (cp, gid) in font.charmap().iter_unicodes() {
        if let Ok(id16) = u16::try_from(gid.to_u32()) {
            if id16 != 0 {
                gid_to_cps.entry(id16).or_default().push(cp);
            }
        }
    }
    for cps in gid_to_cps.values_mut() {
        cps.sort_unstable();
        cps.dedup();
    }

    let font_ref = FontRef::from_index(font_bytes, face_index).map_err(|e| {
        Error::InvalidFont(format!(
            "read-fonts failed to parse font header: {e} / 字体表头解析失败: {e}"
        ))
    })?;

    let rules = match effective_encoding_class {
        EncodingClass::Unicode => {
            generate_unicode_rules(&font, &font_ref, num_glyphs, &gid_to_name, &gid_to_cps)?
        }
        EncodingClass::Pua | EncodingClass::Z52 | EncodingClass::LatinMapped => {
            generate_codepoint_rules(
                &font,
                num_glyphs,
                effective_encoding_class,
                &gid_to_name,
                &gid_to_cps,
            )?
        }
    };

    let description = format!(
        "Draft family profile generated from {} ({:?}, {} rules) / 基于 {} 自动预生成的家族级字形映射配置（{:?}，共 {} 条规则）",
        report.font_name,
        effective_encoding_class,
        rules.len(),
        report.font_name,
        effective_encoding_class,
        rules.len(),
    );

    Ok(FontProfile {
        schema: PROFILE_SCHEMA_V1.to_owned(),
        id: profile_id,
        description,
        encoding_class: effective_encoding_class,
        language: "mn".to_owned(),
        rules,
        overrides: Vec::new(),
    })
}

fn sanitize_profile_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "custom-mongol".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExactTarget {
    Units(PositionalForms),
    Control(WrittenUnit),
    NonUnit(RuleKind),
}

#[derive(Default)]
struct GidInference {
    exact_target: Option<ExactTarget>,
    /// Per-slot votes `[isol, init, medi, fina]` mapping unit-sequence string -> count.
    slot_votes: [BTreeMap<String, usize>; 4],
    control_votes: BTreeMap<WrittenUnit, usize>,
    /// `0 = Silent`, `1 = VisibleFvs`
    non_unit_votes: BTreeMap<u8, usize>,
    probes: Vec<ShapingProbe>,
    reached_by_fvs_free_probe: bool,
}

const fn slot_idx(pos: Position) -> usize {
    match pos {
        Position::Isol => 0,
        Position::Init => 1,
        Position::Medi => 2,
        Position::Fina => 3,
    }
}

const SLOT_NAMES: [&str; 4] = ["isol", "init", "medi", "fina"];

/// Returns `true` for units whose `Init` and `Medi` glyphs share the exact same visual body
/// differing only by the top vertical connector stem:
/// - All 7 bowl consonants: `B`, `P`, `G`, `Gx`, `F`, `K2`, `K`
/// - Crownless vowels/glides & stem consonants: `O`, `I`, `Y`, `W`, `S`, `Sh`, `T`, `D`, `Ch`, `R`, `C`, `Z`, `Rh`
///
/// Explicitly excludes crowned or masculine horned-head units (`A`, `N`, `H`, `Hx`, `M`, `L`)
/// whose `Init` carries a crown or horned head that `Medi` lacks.
const fn is_stem_equiv_leading_unit(unit: WrittenUnit) -> bool {
    matches!(
        unit,
        WrittenUnit::B
            | WrittenUnit::P
            | WrittenUnit::G
            | WrittenUnit::Gx
            | WrittenUnit::F
            | WrittenUnit::K2
            | WrittenUnit::K
            | WrittenUnit::O
            | WrittenUnit::I
            | WrittenUnit::Y
            | WrittenUnit::W
            | WrittenUnit::S
            | WrittenUnit::Sh
            | WrittenUnit::T
            | WrittenUnit::D
            | WrittenUnit::Ch
            | WrittenUnit::R
            | WrittenUnit::C
            | WrittenUnit::Z
            | WrittenUnit::Rh
    )
}

/// Propagate one canonical `PositionedWrittenUnit` sequence across all 4 subchain slots
/// (`isol`, `init`, `medi`, `fina`) using UTN #57 bowl-consonant and crownless-stem
/// visual-equivalence rules:
/// - Single closed-tail crownless (`Aa`, `I`, `U` at `Isol|Fina`, plus `O` at `Isol`):
///   `{ isol: "<U>:isol", init: "<U>:isol", medi: "<U>:fina", fina: "<U>:fina" }`
/// - Single `Zr:init` or `Hr:medi`:
///   `{ isol: "Zr:init", init: "Zr:init", medi: "Hr:medi", fina: "Hr:medi" }`
/// - Single stem-equivalent leading unit (`B, P, G, Gx, F, K2, K, O, I, Y, W, S, Sh, T, D, Ch, R, C, Z, Rh`)
///   at `Init|Medi`:
///   `{ isol: "<U>:init", init: "<U>:init", medi: "<U>:medi", fina: "<U>:medi" }`
/// - Multi-unit ligatures `[u_0, ..., u_{k-1}]`:
///   - Left boundary `u_0`: stem-equivalent `Init|Medi` (or `Zr:init`/`Hr:medi`) uses `:init` in
///     `(isol, init)` and `:medi` in `(medi, fina)`; crowned/horned units (`A`, `N`, `H`, `Hx`, `M`, `L`)
///     stay unchanged across all 4 slots.
///   - Middle units `u_1..u_{k-2}`: preserved as-is across all 4 slots.
///   - Right boundary `u_{k-1}`: round loop `O` at `Medi|Fina` uses `O:fina` in `(isol, fina)` and
///     `O:medi` in `(init, medi)`; all other endings (`Ue:fina`, `Aa:fina`, `I:medi`, `W:medi`, etc.)
///     preserve their position across all 4 slots.
fn derive_positional_forms(positioned: &[PositionedWrittenUnit]) -> PositionalForms {
    if positioned.is_empty() {
        return PositionalForms::default();
    }
    let first = positioned[0];
    if positioned.len() == 1 {
        if (matches!(
            first.unit,
            WrittenUnit::Aa | WrittenUnit::I | WrittenUnit::U
        ) && matches!(first.position, UnitPosition::Isol | UnitPosition::Fina))
            || (first.unit == WrittenUnit::O && first.position == UnitPosition::Isol)
        {
            let u = first.unit.as_str();
            let isol_s = format!("{u}:isol");
            let fina_s = format!("{u}:fina");
            return PositionalForms::new(isol_s.clone(), isol_s, fina_s.clone(), fina_s);
        }
        if (first.unit == WrittenUnit::Zr && first.position == UnitPosition::Init)
            || (first.unit == WrittenUnit::Hr && first.position == UnitPosition::Medi)
        {
            return PositionalForms::new("Zr:init", "Zr:init", "Hr:medi", "Hr:medi");
        }
        if is_stem_equiv_leading_unit(first.unit)
            && matches!(first.position, UnitPosition::Init | UnitPosition::Medi)
        {
            let u = first.unit.as_str();
            let init_s = format!("{u}:init");
            let medi_s = format!("{u}:medi");
            return PositionalForms::new(init_s.clone(), init_s, medi_s.clone(), medi_s);
        }
        return PositionalForms::uniform(format_positioned_unit(first.unit, first.position));
    }

    let (first_init, first_medi) = if is_stem_equiv_leading_unit(first.unit)
        && matches!(first.position, UnitPosition::Init | UnitPosition::Medi)
    {
        (
            PositionedWrittenUnit::new(first.unit, UnitPosition::Init),
            PositionedWrittenUnit::new(first.unit, UnitPosition::Medi),
        )
    } else if (first.unit == WrittenUnit::Zr && first.position == UnitPosition::Init)
        || (first.unit == WrittenUnit::Hr && first.position == UnitPosition::Medi)
    {
        (
            PositionedWrittenUnit::new(WrittenUnit::Zr, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::Hr, UnitPosition::Medi),
        )
    } else {
        (first, first)
    };

    let last = positioned[positioned.len() - 1];
    let (last_fina, last_medi) = if last.unit == WrittenUnit::O
        && matches!(last.position, UnitPosition::Medi | UnitPosition::Fina)
    {
        (
            PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Fina),
            PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Medi),
        )
    } else {
        (last, last)
    };

    let mid = &positioned[1..positioned.len() - 1];
    let build = |f: PositionedWrittenUnit, l: PositionedWrittenUnit| {
        let mut seq = Vec::with_capacity(positioned.len());
        seq.push(f);
        seq.extend_from_slice(mid);
        seq.push(l);
        format_positioned_unit_list(&seq)
    };

    PositionalForms::new(
        build(first_init, last_fina),
        build(first_init, last_medi),
        build(first_medi, last_medi),
        build(first_medi, last_fina),
    )
}

fn derive_positional_forms_from_str(spec: &str) -> PositionalForms {
    match parse_positioned_unit_list(spec) {
        Ok(list) => derive_positional_forms(&list),
        Err(_) => PositionalForms::uniform(spec),
    }
}

/// Partition bucket for full-font `0 .. num_glyphs` GID accounting.
/// 全字体 `0 .. num_glyphs` 完整字形审计的四分类互斥分桶。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GidBucket {
    /// Mapped to active shaping rules (`units` / `control` / `silent` / `visible_fvs` / `passthrough` / `not_def`).
    /// 已映射为胡都木有效塑形规则（`units` / `control` / `silent` / `visible_fvs` 等）。
    MappedHudum,
    /// Unmapped Hudum candidate (Hudum `cmap`, Hudum glyph name, or `GSUB`-reachable from pure Hudum inputs).
    /// 未被探针命中的胡都木候选字形（含胡都木 `cmap`、胡都木字形名、或从纯胡都木码位经 `GSUB` 可达的变体）。
    UnmappedHudum,
    /// Mapped exclusively via Private Use Area `U+E000..=U+F8FF` on a `Unicode` font (handled by `builtin_menk_pua` or a standalone PUA profile).
    /// 在 `Unicode` 字体中仅绑定了私用区 `U+E000..=U+F8FF` 码位、与 Unicode 胡都木塑形无关的字形（由内置 `menk-pua` 或独立 PUA 配置处理）。
    PuaOnly,
    /// `.notdef` (`GID #0`), whitespace, punctuation/digits, Latin/CJK, or Extended Mongolian (`U+1843..U+18AA`).
    /// `.notdef`（`GID #0`）、空白、标点数字、拉丁/汉字，或非纯胡都木可达的托忒/锡伯/满/阿礼嘎礼扩展字形。
    ExcludedOther,
}

/// Per-GID audit and calibration record covering a single glyph (`0 .. num_glyphs - 1`).
/// 单个 `GID`（`0 .. num_glyphs - 1`）的完整审计与标定元数据记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GidAuditEntry {
    /// Glyph ID (`0 .. num_glyphs - 1`) / 字形编号。
    pub gid: u16,
    /// Full-font accounting bucket / 所属四分类审计分桶。
    pub bucket: GidBucket,
    /// Non-synthesized `post` / `CFF` glyph name, if present / 非合成真实字形名（若有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyph_name: Option<String>,
    /// Candidate `glyph_names` to emit on export (includes `u18..` <-> `uni18..` alias when applicable) / 导出规则使用的字形名锚点列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_glyph_names: Vec<String>,
    /// All `cmap` Unicode/PUA codepoints mapped to this GID formatted as `"U+XXXX"` / 该 GID 在 `cmap` 中映射的全部码位。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cmap_codepoints: Vec<String>,
    /// Whether this glyph draws visible ink outlines / 是否包含可见笔墨轮廓。
    pub has_ink: bool,
    /// Whether this GID is reachable in `GSUB` from pure Hudum base/control codepoints / 是否可从纯胡都木码位经 `GSUB` 派生。
    pub in_hudum_gsub_closure: bool,
    /// Active rule kind (`None` means `ignore / unmapped`, excluded from JSON profile export) / 当前规则类别（`None` 表示忽略/未分配）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<RuleKind>,
    /// 4-slot positioned written units when `kind == Some(RuleKind::Units)` / 四槽位字形单元映射。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forms: Option<PositionalForms>,
    /// Structural control unit when `kind == Some(RuleKind::Control)` / 结构控制单元名（`Mvs`/`Nirugu`/`Zwnj`）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub control: String,
    /// Dynamic shaping probes hitting this exact GID / 命中该 GID 的动态塑形探针列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<ShapingProbe>,
    /// Flagged `true` when human verification or unit assignment is needed / 是否需要人工复核或分配单元。
    pub review: bool,
    /// Diagnostic / probe / collision / unmapped explanation note / 探针来源、同字母冲突或未映射原因说明。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Complete `0 .. num_glyphs` accounting report for a font against a [`FontProfile`].
/// 字体全量 `0 .. num_glyphs` GID 四分类完整对账报告。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontGidAuditReport {
    /// Internal PostScript or family name / 字体内部标识名称。
    pub font_name: String,
    /// Profile encoding class / 配置编码流派类别。
    pub encoding_class: EncodingClass,
    /// Total glyph count (`entries.len()`) / 字体总字形数。
    pub num_glyphs: usize,
    /// Count of GIDs in [`GidBucket::MappedHudum`] / 已映射胡都木字形数。
    pub mapped_hudum_count: usize,
    /// Count of [`GidBucket::MappedHudum`] GIDs flagged `review == true` / 已映射但需人工复核的字形数。
    pub review_mapped_count: usize,
    /// Count of GIDs in [`GidBucket::UnmappedHudum`] / 未映射胡都木候选字形数。
    pub unmapped_hudum_count: usize,
    /// Count of GIDs in [`GidBucket::PuaOnly`] / 纯私用区字形数。
    pub pua_only_count: usize,
    /// Count of GIDs in [`GidBucket::ExcludedOther`] / 其他非胡都木排除字形数。
    pub excluded_other_count: usize,
    /// Per-GID entries in strict ascending order `0 .. num_glyphs - 1` / 按 GID 严格升序排列的全量条目。
    pub entries: Vec<GidAuditEntry>,
}

fn is_hudum_unicode_cp(cp: u32) -> bool {
    matches!(
        cp,
        0x180A..=0x180F | 0x1820..=0x1842 | 0x200C..=0x200D | 0x202F | 0x25CC
    )
}

/// Extract all 4-hex-digit `18XX` codepoints embedded after `uni` / `U` / `u` prefixes in a glyph name
/// (including concatenated ligatures such as `uni18201843` -> `[0x1820, 0x1843]` and `Noto 1.x`
/// underscore-separated ligatures such as `u182A_1848.fin` -> `[0x182A, 0x1848]`).
fn extract_18xx_codepoints_from_name(name: &str) -> Vec<u32> {
    let bytes = name.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let prefix_len = if bytes[i..].starts_with(b"uni18")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            Some(3usize)
        } else if ((bytes[i..].starts_with(b"U18") || bytes[i..].starts_with(b"u18"))
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()))
            || (!out.is_empty() && bytes[i..].starts_with(b"_18"))
        {
            Some(1usize)
        } else {
            None
        };

        if let Some(plen) = prefix_len {
            let mut cur = i + plen;
            let mut parsed_any = false;
            while cur + 4 <= bytes.len() && &bytes[cur..cur + 2] == b"18" {
                if let Ok(hex_str) = std::str::from_utf8(&bytes[cur..cur + 4]) {
                    if hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
                        if let Ok(cp) = u32::from_str_radix(hex_str, 16) {
                            out.push(cp);
                            parsed_any = true;
                            cur += 4;
                            continue;
                        }
                    }
                }
                break;
            }
            if parsed_any {
                i = cur;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Returns `true` if `name` unambiguously identifies a visible/positional `U+180A` (`Nirugu`)
/// control glyph (excluding `.extend` / `.ignored` silent helper glyphs).
/// 判断字形名是否为明确的 `U+180A`（`Nirugu` 延音符）及其位置/延长变体（排除 `.extend` / `.ignored` 静默辅助字形）。
fn is_nirugu_control_glyph_name(name: &str) -> bool {
    if name.is_empty() || name == ".notdef" || name.starts_with('_') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("extend") || lower.contains("ignored") {
        return false;
    }
    let cps = extract_18xx_codepoints_from_name(name);
    if cps.as_slice() == [0x180A] {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("nirugu") {
        return rest.is_empty()
            || rest.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '_');
    }
    false
}

/// Extract the leading Hudum letter Unicode codepoint (`U+1820..=U+1842`) from Oyun-style
/// romanized glyph names (`a0.isol`, `sha2.medi`, `a_1.isol`, `ht_ba0`, `ht_ggoe7`, `ht_ngha`),
/// strictly rejecting Extended Mongolian (`T.`, `M.`, `Ali.`, `_T_`, `lvs`) and non-Hudum names.
/// 从奥云风格拉丁转写字形名（如 `a0.isol`、`sha2.medi`、`ht_ba0`、`ht_ngha`）提取首字母胡都木码位（`U+1820..=U+1842`），
/// 严格排除托忒/锡伯/满/阿礼嘎礼扩展字形与普通拉丁/符号字形名。
fn extract_oyun_hudum_base_cp(name: &str) -> Option<u32> {
    if name.is_empty() || name == ".notdef" || name.starts_with('_') {
        return None;
    }

    // Pattern 1: Oyun `ht_<consonant><follower><optional_digits>` Hudum ligatures
    // (e.g. `ht_ba0..3`, `ht_boe0..7`, `ht_hhe0..3`, `ht_ggoe0..7`, `ht_bm`, `ht_ml`, `ht_ngha`).
    if let Some(body) = name.strip_prefix("ht_") {
        let stem = body.trim_end_matches(|c: char| c.is_ascii_digit());
        if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        let prefixes: &[(&str, u32)] = &[
            ("kh", 0x183B),
            ("ng", 0x1829),
            ("hh", 0x182C),
            ("gg", 0x182D),
            ("b", 0x182A),
            ("p", 0x182B),
            ("h", 0x182C),
            ("g", 0x182D),
            ("f", 0x1839),
            ("k", 0x183A),
            ("m", 0x182E),
            ("l", 0x182F),
        ];
        for &(pref, cp) in prefixes {
            if let Some(rest) = stem.strip_prefix(pref) {
                if matches!(
                    rest,
                    "a" | "e"
                        | "i"
                        | "o"
                        | "u"
                        | "oe"
                        | "ue"
                        | "ee"
                        | "n"
                        | "h"
                        | "g"
                        | "m"
                        | "l"
                        | "t"
                        | "d"
                        | "y"
                        | "r"
                        | "w"
                        | "ha"
                        | "ga"
                ) {
                    return Some(cp);
                }
            }
        }
        return None;
    }

    // Pattern 2: Oyun positional Hudum glyph `<hudum_stem><variant>.(isol|init|medi|fina)`
    // (e.g. `a0.isol`, `na3.medi`, `haa0.fina`, `a_1.isol`, `ga_de_3.medi`).
    let (left, pos) = name.split_once('.')?;
    if !matches!(pos, "isol" | "init" | "medi" | "fina") {
        return None;
    }
    // Reject any uppercase script tags (`T`, `M`, `S`, `Ali`, e.g. `ee_T_1.isol`) or Todo `lvs`.
    if !left
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        || left.contains("lvs")
    {
        return None;
    }
    let alpha_len = left.bytes().take_while(|b| b.is_ascii_lowercase()).count();
    if alpha_len == 0 || alpha_len >= left.len() {
        return None;
    }
    let alpha_prefix = &left[..alpha_len];
    let variant_rest = &left[alpha_len..];
    if !variant_rest.starts_with(|c: char| c.is_ascii_digit() || c == '_')
        || !variant_rest.bytes().any(|b| b.is_ascii_digit())
    {
        return None;
    }

    let cp = match alpha_prefix {
        "a" => 0x1820,
        "e" => 0x1821,
        "i" => 0x1822,
        "o" => 0x1823,
        "u" => 0x1824,
        "oe" => 0x1825,
        "ue" => 0x1826,
        "ee" => 0x1827,
        "na" | "n" => 0x1828,
        "ng" | "ang" => 0x1829,
        "ba" | "b" => 0x182A,
        "pa" | "p" => 0x182B,
        "ha" | "qa" | "q" => 0x182C,
        "ga" | "g" => 0x182D,
        "ma" | "m" => 0x182E,
        "la" | "l" => 0x182F,
        "sa" | "s" => 0x1830,
        "sha" | "sh" => 0x1831,
        "ta" | "t" => 0x1832,
        "da" | "d" => 0x1833,
        "cha" | "ch" => 0x1834,
        "ja" | "j" => 0x1835,
        "ya" | "y" => 0x1836,
        "ra" | "r" => 0x1837,
        "wa" | "w" => 0x1838,
        "fa" | "f" => 0x1839,
        "ka" | "k" => 0x183A,
        "kha" | "kh" => 0x183B,
        "tsa" | "ts" => 0x183C,
        "za" | "z" => 0x183D,
        "haa" => 0x183E,
        "zra" | "zr" => 0x183F,
        "lha" | "lh" => 0x1840,
        "zhi" | "zh" => 0x1841,
        "chi" => 0x1842,
        _ => return None,
    };
    Some(cp)
}

/// Returns `true` if `name` is a real (non-component, non-synthetic) pure Hudum glyph name,
/// excluding Extended Mongolian (`U+1843..U+18AA`, `_LVS` Todo long vowel sign, `U+1807` Sibe)
/// and punctuation/digits (`U+1800..U+1809`, `U+1810..U+1819`).
fn is_pure_hudum_glyph_name(name: &str) -> bool {
    if name.is_empty() || name == ".notdef" || name.starts_with('_') {
        return false;
    }
    if let Some(digits) = name.strip_prefix("glyph") {
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    if is_nirugu_control_glyph_name(name) || extract_oyun_hudum_base_cp(name).is_some() {
        return true;
    }
    let upper = name.to_ascii_uppercase();
    // Exclude Todo Long Vowel Sign (`U+1843`, `LVS`) contextual glyphs unless GSUB-reachable from pure Hudum.
    if upper.ends_with("_LVS") || upper.contains("_LVS_") || upper.contains(".LVS") {
        return false;
    }
    let cps = extract_18xx_codepoints_from_name(name);
    if !cps.is_empty() {
        return cps
            .iter()
            .all(|&cp| (0x180A..=0x180F).contains(&cp) || (0x1820..=0x1842).contains(&cp));
    }
    [
        "FVS1",
        "FVS2",
        "FVS3",
        "FVS4",
        "UFVS1",
        "UFVS2",
        "UFVS3",
        "UFVS4",
        "DFVS1",
        "DFVS2",
        "DFVS3",
        "DFVS4",
        "MVS",
        "UMVS",
        "DMVS",
        "MSC",
        "MMSC",
        "DMSC",
        "NNBSP",
        "NIRUGU",
        "ZWJ",
        "ZWNJ",
        "DZWJ",
        "DZWNJ",
        "ZERO_WIDTH_JOINER",
        "ZERO_WIDTH_NON_JOINER",
        "U200C",
        "U200D",
        "U202F",
        "UNI200C",
        "UNI200D",
        "UNI202F",
    ]
    .iter()
    .any(|tok| {
        upper == *tok
            || upper.starts_with(&format!("{tok}."))
            || upper.starts_with(&format!("{tok}_"))
    })
}

/// Compute the transitive `GSUB` glyph closure starting from pure Hudum base & control `cmap` GIDs
/// (`U+180A..=U+180F`, `U+1820..=U+1842`, `U+200C..=U+200D`, `U+202F`, `U+25CC`), covering
/// `SingleSubst`, `MultipleSubst`, `AlternateSubst`, `LigatureSubst`, `Context`, `ChainedContext`,
/// `ReverseChainSingleSubst`, and `Extension` subtables.
fn compute_hudum_gsub_closure(
    font_ref: &FontRef<'_>,
    gid_to_cps: &HashMap<u16, Vec<u32>>,
) -> HashSet<u16> {
    let mut seeds: IntSet<GlyphId> = IntSet::empty();
    for (&gid, cps) in gid_to_cps {
        if gid != 0 && cps.iter().any(|&cp| is_hudum_unicode_cp(cp)) {
            seeds.insert(GlyphId::new(u32::from(gid)));
        }
    }
    if seeds.is_empty() {
        return HashSet::new();
    }

    if let Ok(gsub) = font_ref.gsub() {
        // Start strictly from top-level feature lookups (`collect_lookups(&IntSet::all())`) so nested
        // contextual child lookups (e.g. Todo `U+1843` LVS lookahead rules) only fire when their
        // parent `Context`/`ChainedContext` backtrack/input/lookahead conditions match `seeds`.
        let mut lookups = gsub
            .collect_lookups(&IntSet::all())
            .unwrap_or_else(|_| IntSet::empty());
        if lookups.is_empty() {
            if let Ok(lookup_list) = gsub.lookup_list() {
                let count = lookup_list.lookup_count();
                if count > 0 {
                    lookups.insert_range(0..=count - 1);
                }
            }
        }
        if gsub.closure_glyphs(&lookups, &mut seeds).is_err() {
            // Fault-tolerant per-lookup fallback if a single malformed lookup errors out.
            if let Ok(lookup_list) = gsub.lookup_list() {
                let count = lookup_list.lookup_count();
                for _stage in 0..8 {
                    let prev_len = seeds.len();
                    for idx in 0..count {
                        let mut one = IntSet::empty();
                        one.insert(idx);
                        let _ = gsub.closure_glyphs(&one, &mut seeds);
                    }
                    if seeds.len() == prev_len {
                        break;
                    }
                }
            }
        }
    }

    seeds
        .iter()
        .filter_map(|gid| u16::try_from(gid.to_u32()).ok())
        .filter(|&g| g != 0)
        .collect()
}

fn build_portable_glyph_names(gname: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    names.insert(gname.to_owned());
    // Add `mongfontbuilder` <-> Noto alias (`uni18XX.` <-> `u18XX.`) when applicable.
    if let Some(rest) = gname.strip_prefix("uni18") {
        if rest.len() >= 3 && rest.as_bytes()[2] == b'.' {
            names.insert(format!("u18{rest}"));
        }
    } else if let Some(rest) = gname.strip_prefix("u18") {
        if rest.len() >= 3 && rest.as_bytes()[2] == b'.' {
            names.insert(format!("uni18{rest}"));
        }
    }
    names.into_iter().collect()
}

fn infer_base_hudum_letter_cp(
    gid: u16,
    gid_to_name: &HashMap<u16, String>,
    gid_to_cps: &HashMap<u16, Vec<u32>>,
    probes: &[ShapingProbe],
) -> Option<u32> {
    if let Some(name) = gid_to_name.get(&gid) {
        if let Some(&first_cp) = extract_18xx_codepoints_from_name(name).first() {
            if (0x1820..=0x1842).contains(&first_cp) {
                return Some(first_cp);
            }
        }
        if let Some(oyun_cp) = extract_oyun_hudum_base_cp(name) {
            return Some(oyun_cp);
        }
    }
    if let Some(cps) = gid_to_cps.get(&gid) {
        if let Some(&cp) = cps.iter().find(|&&c| (0x1820..=0x1842).contains(&c)) {
            return Some(cp);
        }
    }
    if let Some(p) = probes.first() {
        let idx = p.cluster.unwrap_or(0);
        if let Some(ch) = p.text.chars().nth(idx) {
            let cp = ch as u32;
            if (0x1820..=0x1842).contains(&cp) {
                return Some(cp);
            }
        }
    }
    None
}

type SvgOutlineSig = (String, [i32; 4]);

struct SlotCollisionCtx<'a> {
    base_slot_groups: &'a HashMap<(u32, usize, String), Vec<u16>>,
    inferred_gids: &'a HashSet<u16>,
    resolved_forms_by_gid: &'a HashMap<u16, PositionalForms>,
    gid_to_svg: &'a HashMap<u16, SvgOutlineSig>,
}

/// Detect true competing `same-letter slot collision` siblings for a single `units` GID.
///
/// Only flags a sibling `sg` when:
/// 1. `sg` shares `(base_cp, observed_slot, slot_val)` with `gid`,
/// 2. `sg` does NOT draw the exact same non-empty normalized SVG path + bbox as `gid`, and
/// 3. `sg` resolves to DIFFERENT 4-slot `PositionalForms` than `gid`.
fn find_competing_slot_collisions(
    gid: u16,
    base_cp: u32,
    forms: &PositionalForms,
    observed_slots: &[bool; 4],
    ctx: &SlotCollisionCtx<'_>,
) -> (Vec<u16>, Vec<String>) {
    let slot_strs = [&forms.isol, &forms.init, &forms.medi, &forms.fina];
    let my_svg = ctx.gid_to_svg.get(&gid);
    let mut sib_set = BTreeSet::new();
    let mut collided_slots = Vec::new();

    for (s, slot_val) in slot_strs.iter().enumerate() {
        if !observed_slots[s] {
            continue;
        }
        let Some(group) = ctx.base_slot_groups.get(&(base_cp, s, (*slot_val).clone())) else {
            continue;
        };
        let competing: Vec<u16> = group
            .iter()
            .copied()
            .filter(|&sg| {
                if sg == gid {
                    return false;
                }
                if let (Some(s1), Some(s2)) = (my_svg, ctx.gid_to_svg.get(&sg)) {
                    if s1 == s2 {
                        return false;
                    }
                }
                ctx.resolved_forms_by_gid.get(&sg) != Some(forms)
            })
            .collect();
        if !competing.is_empty()
            && (ctx.inferred_gids.contains(&gid)
                || competing.iter().any(|g| ctx.inferred_gids.contains(g)))
        {
            collided_slots.push(format!("{}={}", SLOT_NAMES[s], slot_val));
            for sg in competing {
                sib_set.insert(sg);
            }
        }
    }

    (sib_set.into_iter().collect(), collided_slots)
}

fn generate_unicode_rules(
    font: &Font,
    font_ref: &FontRef<'_>,
    num_glyphs: usize,
    gid_to_name: &HashMap<u16, String>,
    gid_to_cps: &HashMap<u16, Vec<u32>>,
) -> Result<Vec<GlyphRuleSpec>, Error> {
    let hud_inventory: HashSet<(WrittenUnit, Position)> = utn57_shaper()
        .positioned_written_units()?
        .into_iter()
        .collect();
    let hudum_vocab = build_hudum_unit_vocab();
    let is_noto_1x_naming = is_noto_1x_glyph_naming(gid_to_name);

    let mut per_gid: HashMap<u16, GidInference> = HashMap::new();

    // Pass 1: Parse explicit glyph names (`post` / `CFF`), including both UTN #57 (`Noto 3.x` / `mongfontbuilder`)
    // and pre-UTN #57 `Noto Sans Mongolian 1.x / 2.00x` (`u18XX.*` / `u18XX_18YY.*`) naming tables.
    // 第一轮：直接解析明确的 `post` / `CFF` 字形名称（涵盖 UTN #57 标准命名与早期 `Noto 1.x / 2.00x` 命名体系及控制符）。
    for gid in 1..(num_glyphs.min(u16::MAX as usize) as u16) {
        if let Some(name) = gid_to_name.get(&gid) {
            let parsed_target =
                parse_known_glyph_name(font, gid, name, &hudum_vocab, &hud_inventory).or_else(
                    || {
                        if is_noto_1x_naming {
                            parse_noto_1x_glyph_name(name)
                        } else {
                            None
                        }
                    },
                );
            if let Some(target) = parsed_target {
                per_gid.entry(gid).or_default().exact_target = Some(target);
            }
        }
        // Also check direct cmap control characters (`U+25CC`, `U+180A`, `U+200C`, `U+200D`, `U+180E`, `U+202F`).
        if let Some(cps) = gid_to_cps.get(&gid) {
            for &cp in cps {
                let direct_target = match cp {
                    0x25CC => Some(ExactTarget::NonUnit(RuleKind::VisibleFvs)),
                    0x180A => Some(ExactTarget::Control(WrittenUnit::Nirugu)),
                    0x200C | 0x200D => Some(ExactTarget::NonUnit(RuleKind::Silent)),
                    0x180E | 0x202F => Some(ExactTarget::Control(WrittenUnit::Mvs)),
                    0x180B..=0x180D | 0x180F => {
                        let kind = if glyph_has_ink(font, GlyphId::new(u32::from(gid))) {
                            RuleKind::VisibleFvs
                        } else {
                            RuleKind::Silent
                        };
                        Some(ExactTarget::NonUnit(kind))
                    }
                    _ => None,
                };
                if let Some(t) = direct_target {
                    let entry = per_gid.entry(gid).or_default();
                    if entry.exact_target.is_none() {
                        entry.exact_target = Some(t);
                    }
                }
            }
        }
    }

    // Pass 2: Run canonical shaping probes to attach portable `ShapingProbe`s AND infer vendor/nameless glyphs!
    // 第二轮：运行内置标准蒙古文探针词库，为已有规则挂载便携 `probes`（通吃无名字形 `.otf`），并为蒙科立/奥云/德力海/Baiti 按槽位推断映射！
    let language = Language::new("mn");
    let shaper_font = ShaperFont::new(font);

    // 2a. Explicit invalid FVS probes (`B + FVS1..4`) to discover visible error FVS glyphs.
    for fvs_cp in ['\u{180B}', '\u{180C}', '\u{180D}', '\u{180F}'] {
        let probe_str = format!("\u{182A}{fvs_cp}");
        if let Some(glyphs) = shape_probe_raw(&shaper_font, language.as_ref(), &probe_str) {
            for (g_idx, &(gid, cluster)) in glyphs.iter().enumerate() {
                if cluster == 1 && gid != 0 {
                    let rank = if glyph_has_ink(font, GlyphId::new(u32::from(gid))) {
                        1u8 // VisibleFvs
                    } else {
                        0u8 // Silent
                    };
                    let entry = per_gid.entry(gid).or_default();
                    *entry.non_unit_votes.entry(rank).or_insert(0) += 1;
                    push_gid_probe(
                        &mut entry.probes,
                        ShapingProbe {
                            text: probe_str.clone(),
                            glyph_index: g_idx,
                            cluster: Some(1),
                            end_cluster: None,
                        },
                    );
                }
            }
        }
    }

    // 2a-bis. Legacy Birga (`U+1800`) + `FVS1..3` / `ZWJ` ligature probes (present in pre-UTN #57 `Noto 1.x` Lookup 0).
    for mod_cp in ['\u{180B}', '\u{180C}', '\u{180D}', '\u{200D}'] {
        let probe_str = format!("\u{1800}{mod_cp}");
        if let Some(glyphs) = shape_probe_raw(&shaper_font, language.as_ref(), &probe_str) {
            if glyphs.len() == 1 && glyphs[0].0 != 0 {
                let entry = per_gid.entry(glyphs[0].0).or_default();
                push_gid_probe(
                    &mut entry.probes,
                    ShapingProbe {
                        text: probe_str,
                        glyph_index: 0,
                        cluster: Some(0),
                        end_cluster: Some(2),
                    },
                );
            }
        }
    }

    // 2b. Canonical word & syllable probe suite (using `shape_detailed_raw` so raw HUD inventory
    //     units like `A:isol`, `G:fina`, `H:medi`, `Hx:medi`, `B2`, `Dd`, `Cr` are preserved before E1-E9 expansion).
    for probe_str in build_canonical_probe_words() {
        let Ok(tokens) = utn57_shaper().shape_detailed_raw(&probe_str) else {
            continue;
        };
        let Some(glyphs) = shape_probe_raw(&shaper_font, language.as_ref(), &probe_str) else {
            continue;
        };
        if glyphs.iter().any(|&(gid, _)| gid == 0) {
            continue;
        }
        align_probe_tokens_and_glyphs(
            font,
            &probe_str,
            &tokens,
            &glyphs,
            &hud_inventory,
            &mut per_gid,
        );
    }

    // Consolidate per-GID inferences in strict ascending GID order (one rule per mapped GID, never hiding sibling GIDs!).
    // 按严格 GID 升序逐字形生成独立规则（一 GID 一规则，绝不合并隐藏同目标兄弟字形！）。
    #[derive(Clone)]
    enum ResolvedPayload {
        Units(PositionalForms),
        Control(WrittenUnit),
        NonUnit(RuleKind),
    }

    struct ResolvedGid {
        gid: u16,
        payload: ResolvedPayload,
        is_inferred: bool,
        slot_conflict_notes: Vec<String>,
        base_cp: Option<u32>,
        svg_twin_conflict_note: Option<String>,
    }

    // Extract normalized SVG outline + bbox per GID for 100% identical-outline twin unification
    // and false slot-collision suppression.
    let upem = font.units_per_em();
    let max_gid = num_glyphs.min(u16::MAX as usize) as u16;
    let mut gid_to_svg: HashMap<u16, (String, [i32; 4])> = HashMap::new();
    for gid in 1..max_gid {
        if let Some(svg_sig) = extract_glyph_svg(font_ref, upem, GlyphId::new(u32::from(gid))) {
            if !svg_sig.0.is_empty() {
                gid_to_svg.insert(gid, svg_sig);
            }
        }
    }

    let mut sorted_gids: Vec<u16> = per_gid.keys().copied().collect();
    sorted_gids.sort_unstable();

    let mut resolved: Vec<ResolvedGid> = Vec::with_capacity(sorted_gids.len());
    let mut base_slot_groups: HashMap<(u32, usize, String), Vec<u16>> = HashMap::new();

    for gid in sorted_gids {
        if gid == 0 {
            continue;
        }
        let inf = &per_gid[&gid];
        let mut slot_conflict_notes: Vec<String> = Vec::new();

        let (payload, is_inferred) = if let Some(exact) = &inf.exact_target {
            let p = match exact {
                ExactTarget::Units(forms) => ResolvedPayload::Units(forms.clone()),
                ExactTarget::Control(u) => ResolvedPayload::Control(*u),
                ExactTarget::NonUnit(k) => ResolvedPayload::NonUnit(k.clone()),
            };
            (p, false)
        } else if inf.slot_votes.iter().any(|m| !m.is_empty()) {
            // Resolve per-slot winners `[isol, init, medi, fina]`.
            let mut observed: [Option<(String, usize)>; 4] = [None, None, None, None];
            for s in 0..4 {
                if !inf.slot_votes[s].is_empty() {
                    if inf.slot_votes[s].len() > 1 {
                        let detail = inf.slot_votes[s]
                            .iter()
                            .map(|(u, c)| format!("{u}:{c}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        slot_conflict_notes.push(format!("{}({detail})", SLOT_NAMES[s]));
                    }
                    let best = inf.slot_votes[s]
                        .iter()
                        .max_by_key(|(_, &cnt)| cnt)
                        .map(|(u, &cnt)| (u.clone(), cnt))
                        .unwrap();
                    observed[s] = Some(best);
                }
            }

            // Pick the highest-vote observed slot as the propagation seed, then overlay all observed slots.
            let seed_spec = observed
                .iter()
                .filter_map(|o| o.as_ref())
                .max_by_key(|(_, cnt)| *cnt)
                .map(|(u, _)| u.as_str())
                .unwrap_or("A:isol");

            let propagated = derive_positional_forms_from_str(seed_spec);
            let expected_arr = [
                &propagated.isol,
                &propagated.init,
                &propagated.medi,
                &propagated.fina,
            ];
            for s in 0..4 {
                if let Some((obs_u, _)) = &observed[s] {
                    if obs_u != expected_arr[s] {
                        slot_conflict_notes.push(format!(
                            "cross-slot {}: '{}' vs propagated '{}'",
                            SLOT_NAMES[s], obs_u, expected_arr[s]
                        ));
                    }
                }
            }

            let forms = PositionalForms {
                isol: observed[0]
                    .as_ref()
                    .map(|(u, _)| u.clone())
                    .unwrap_or(propagated.isol),
                init: observed[1]
                    .as_ref()
                    .map(|(u, _)| u.clone())
                    .unwrap_or(propagated.init),
                medi: observed[2]
                    .as_ref()
                    .map(|(u, _)| u.clone())
                    .unwrap_or(propagated.medi),
                fina: observed[3]
                    .as_ref()
                    .map(|(u, _)| u.clone())
                    .unwrap_or(propagated.fina),
            };
            (ResolvedPayload::Units(forms), true)
        } else if !inf.control_votes.is_empty() {
            if inf.control_votes.len() > 1 {
                slot_conflict_notes.push("multiple control votes".to_owned());
            }
            let best = *inf
                .control_votes
                .iter()
                .max_by_key(|(_, &cnt)| cnt)
                .unwrap()
                .0;
            (ResolvedPayload::Control(best), true)
        } else if !inf.non_unit_votes.is_empty() {
            let best_rank = *inf
                .non_unit_votes
                .iter()
                .max_by_key(|(_, &cnt)| cnt)
                .unwrap()
                .0;
            let kind = if best_rank == 1 {
                RuleKind::VisibleFvs
            } else {
                RuleKind::Silent
            };
            (ResolvedPayload::NonUnit(kind), true)
        } else {
            continue;
        };

        let base_cp = if let ResolvedPayload::Units(forms) = &payload {
            let cp = infer_base_hudum_letter_cp(gid, gid_to_name, gid_to_cps, &inf.probes);
            if let Some(c) = cp {
                let slot_strs = [&forms.isol, &forms.init, &forms.medi, &forms.fina];
                for (s, slot_val) in slot_strs.iter().enumerate() {
                    if !inf.slot_votes[s].is_empty() {
                        base_slot_groups
                            .entry((c, s, (*slot_val).clone()))
                            .or_default()
                            .push(gid);
                    }
                }
            }
            cp
        } else {
            None
        };

        resolved.push(ResolvedGid {
            gid,
            payload,
            is_inferred,
            slot_conflict_notes,
            base_cp,
            svg_twin_conflict_note: None,
        });
    }

    // Pass 3: 100% Identical SVG Outline Equivalence — unify any unmapped pure-Hudum twin
    // whose non-empty normalized SVG path + bbox byte-matches a mapped `units` glyph.
    struct MappedSvgTwin {
        gid: u16,
        base_cp: Option<u32>,
        forms: PositionalForms,
    }
    let hudum_gsub_closure = compute_hudum_gsub_closure(font_ref, gid_to_cps);
    let resolved_gids: HashSet<u16> = resolved.iter().map(|r| r.gid).collect();
    let mut svg_to_mapped_units: HashMap<&SvgOutlineSig, Vec<MappedSvgTwin>> = HashMap::new();
    for item in &resolved {
        if let ResolvedPayload::Units(forms) = &item.payload {
            if let Some(svg_sig) = gid_to_svg.get(&item.gid) {
                svg_to_mapped_units
                    .entry(svg_sig)
                    .or_default()
                    .push(MappedSvgTwin {
                        gid: item.gid,
                        base_cp: item.base_cp,
                        forms: forms.clone(),
                    });
            }
        }
    }

    let mut unified_twins: Vec<ResolvedGid> = Vec::new();
    for gid in 1..max_gid {
        if resolved_gids.contains(&gid) {
            continue;
        }
        let cps = gid_to_cps.get(&gid).map(Vec::as_slice).unwrap_or(&[]);
        let has_hudum_cmap = cps.iter().any(|&c| is_hudum_unicode_cp(c));
        let has_hudum_name = gid_to_name
            .get(&gid)
            .is_some_and(|n| is_pure_hudum_glyph_name(n));
        let in_gsub = hudum_gsub_closure.contains(&gid);
        if !(has_hudum_cmap || has_hudum_name || in_gsub) {
            continue;
        }
        let Some(svg_sig) = gid_to_svg.get(&gid) else {
            continue;
        };
        let Some(all_twins) = svg_to_mapped_units.get(svg_sig) else {
            continue;
        };
        if all_twins.is_empty() {
            continue;
        }
        let cand_base_cp = infer_base_hudum_letter_cp(gid, gid_to_name, gid_to_cps, &[]);
        let same_cp_twins: Vec<&MappedSvgTwin> = match cand_base_cp {
            Some(cp) => all_twins.iter().filter(|t| t.base_cp == Some(cp)).collect(),
            None => Vec::new(),
        };
        let has_same_cp = !same_cp_twins.is_empty();
        let chosen_pool: Vec<&MappedSvgTwin> = if has_same_cp {
            same_cp_twins
        } else {
            all_twins.iter().collect()
        };
        let first_twin = chosen_pool[0];
        let all_agree = chosen_pool.iter().all(|t| t.forms == first_twin.forms);
        // Only unify across different letters if all mapped twins with this exact SVG agree on 4-slot forms;
        // within the same base letter, always unify and flag for review if twins have distinct 4-slot forms.
        if !has_same_cp && !all_agree {
            continue;
        }
        let svg_twin_conflict_note = if !all_agree {
            Some(format!(
                "unified from identical-SVG twin #{} (multiple twin 4-slot forms exist; verify) / 与同轮廓字形 #{} 归并（存在多组候选四槽位，请核对）",
                first_twin.gid, first_twin.gid
            ))
        } else {
            None
        };
        per_gid.entry(gid).or_default();
        unified_twins.push(ResolvedGid {
            gid,
            payload: ResolvedPayload::Units(first_twin.forms.clone()),
            is_inferred: false,
            slot_conflict_notes: Vec::new(),
            base_cp: cand_base_cp.or(first_twin.base_cp),
            svg_twin_conflict_note,
        });
    }
    if !unified_twins.is_empty() {
        resolved.extend(unified_twins);
        resolved.sort_unstable_by_key(|r| r.gid);
    }

    let inferred_gids: HashSet<u16> = resolved
        .iter()
        .filter(|r| r.is_inferred)
        .map(|r| r.gid)
        .collect();
    let resolved_forms_by_gid: HashMap<u16, PositionalForms> = resolved
        .iter()
        .filter_map(|r| match &r.payload {
            ResolvedPayload::Units(f) => Some((r.gid, f.clone())),
            _ => None,
        })
        .collect();
    let collision_ctx = SlotCollisionCtx {
        base_slot_groups: &base_slot_groups,
        inferred_gids: &inferred_gids,
        resolved_forms_by_gid: &resolved_forms_by_gid,
        gid_to_svg: &gid_to_svg,
    };

    let mut out_rules = Vec::with_capacity(resolved.len());
    for item in resolved {
        let gid = item.gid;
        let inf = &per_gid[&gid];

        let conflicting_votes = item.is_inferred && !item.slot_conflict_notes.is_empty();
        let fvs_only = item.is_inferred && !inf.probes.is_empty() && !inf.reached_by_fvs_free_probe;
        let multi_vowel_ligature = item.is_inferred
            && matches!(item.payload, ResolvedPayload::Units(_))
            && is_multi_vowel_ligature_gid(gid, gid_to_name, &inf.probes);

        // Only flag `same-letter slot collision` when two GIDs under the same base codepoint collide
        // on an observed slot AND draw distinct outlines AND resolve to DIFFERENT 4-slot PositionalForms.
        let (collision_siblings, collided_slots) =
            if let (Some(cp), ResolvedPayload::Units(forms)) = (item.base_cp, &item.payload) {
                let observed_slots = [
                    !inf.slot_votes[0].is_empty(),
                    !inf.slot_votes[1].is_empty(),
                    !inf.slot_votes[2].is_empty(),
                    !inf.slot_votes[3].is_empty(),
                ];
                find_competing_slot_collisions(gid, cp, forms, &observed_slots, &collision_ctx)
            } else {
                (Vec::new(), Vec::new())
            };
        let has_collision = !collision_siblings.is_empty();
        let noto_1x_div_reason = if is_noto_1x_naming {
            gid_to_name
                .get(&gid)
                .and_then(|n| noto_1x_utn57_divergence_note(n, &inf.probes))
        } else {
            None
        };
        let needs_review = conflicting_votes
            || fvs_only
            || multi_vowel_ligature
            || has_collision
            || noto_1x_div_reason.is_some()
            || item.svg_twin_conflict_note.is_some();

        let glyph_names = gid_to_name
            .get(&gid)
            .map(|n| build_portable_glyph_names(n))
            .unwrap_or_default();

        let codepoints = if glyph_names.is_empty() && inf.probes.is_empty() {
            gid_to_cps
                .get(&gid)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&cp| {
                    !(0xE000..=0xF8FF).contains(&cp)
                        && matches!(cp, 0x180A..=0x180F | 0x200C..=0x200D | 0x202F | 0x25CC)
                })
                .map(|cp| format!("U+{cp:04X}"))
                .collect()
        } else {
            Vec::new()
        };

        let fallback_gid =
            if glyph_names.is_empty() && codepoints.is_empty() && inf.probes.is_empty() {
                Some(gid)
            } else {
                None
            };

        let mut reasons: Vec<String> = Vec::new();
        if let Some(p) = inf.probes.first() {
            reasons.push(format!("probe {}[{}]", p.text, p.glyph_index));
        }
        if let Some(div_msg) = noto_1x_div_reason {
            reasons.push(div_msg);
        }
        if let Some(twin_msg) = item.svg_twin_conflict_note {
            reasons.push(twin_msg);
        }
        if conflicting_votes {
            reasons.push(format!(
                "within-slot probe conflict ({}) / 同槽位探针投票分歧",
                item.slot_conflict_notes.join("; ")
            ));
        }
        if fvs_only {
            reasons.push("only reached via explicit FVS probe / 仅由显式 FVS 探针触发".to_owned());
        }
        if multi_vowel_ligature {
            reasons.push(
                "multi-vowel word ligature — verify tooth/harmony form / 多元音合字（如 ᠤᠤ/ᠦᠦ/ᠪᠦᠦ），请核对齿数与字形单元"
                    .to_owned(),
            );
        }
        if has_collision {
            let sib_desc = collision_siblings
                .iter()
                .take(5)
                .map(|&sg| match gid_to_name.get(&sg) {
                    Some(n) => format!("#{sg}({n})"),
                    None => format!("#{sg}"),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let suffix = if collision_siblings.len() > 5 {
                format!(", +{} more", collision_siblings.len() - 5)
            } else {
                String::new()
            };
            let cp = item.base_cp.unwrap_or(0);
            reasons.push(format!(
                "same-letter slot collision on U+{cp:04X} ({}) with {sib_desc}{suffix} / 同字母多字形在同一位置槽位归入相同目标，请核对变体差异",
                collided_slots.join(", ")
            ));
        }

        let note = if needs_review {
            format!("GID #{gid}: {}", reasons.join("; "))
        } else {
            String::new()
        };

        let (kind, forms, control) = match item.payload {
            ResolvedPayload::Units(f) => (RuleKind::Units, Some(f), String::new()),
            ResolvedPayload::Control(u) => (RuleKind::Control, None, u.as_str().to_owned()),
            ResolvedPayload::NonUnit(k) => (k, None, String::new()),
        };

        out_rules.push(GlyphRuleSpec {
            kind,
            forms,
            control,
            glyph_names,
            codepoints,
            probes: inf.probes.clone(),
            gid: fallback_gid,
            review: needs_review,
            note,
        });
    }

    Ok(out_rules)
}

fn generate_codepoint_rules(
    font: &Font,
    num_glyphs: usize,
    encoding_class: EncodingClass,
    gid_to_name: &HashMap<u16, String>,
    gid_to_cps: &HashMap<u16, Vec<u32>>,
) -> Result<Vec<GlyphRuleSpec>, Error> {
    if encoding_class == EncodingClass::Pua {
        let hud_inventory: HashSet<(WrittenUnit, Position)> = utn57_shaper()
            .positioned_written_units()?
            .into_iter()
            .collect();
        let hudum_vocab = build_hudum_unit_vocab();
        let mut rules = Vec::new();

        // Emit one rule per PUA-mapped GID in strict ascending GID order, matching exclusively by
        // PUA codepoints (`U+E000..=U+F8FF`) without font-specific GIDs, non-PUA cmap aliases, or
        // vendor `glyphNNNNN` post names so a PUA profile works identically across pure PUA,
        // subset, and dual-encoded fonts without colliding with standard Unicode `cmap` entries.
        // 按严格升序遍历全部绑定了私用区码位（`U+E000..=U+F8FF`）的 GID（包含零墨水 PUA 空白字符），
        // 仅输出纯私用区 `codepoints` 锚点，确保配置跨纯 PUA、子集与双编码字体通用且不误碰标准 Unicode。
        for gid in 1..(num_glyphs.min(u16::MAX as usize) as u16) {
            let Some(cps) = gid_to_cps.get(&gid) else {
                continue;
            };
            let pua_cps: Vec<u32> = cps
                .iter()
                .copied()
                .filter(|&cp| (0xE000..=0xF8FF).contains(&cp))
                .collect();
            if pua_cps.is_empty() {
                continue;
            }
            let primary_cp = pua_cps[0];
            let gname_opt = gid_to_name.get(&gid);

            let (kind, forms, control, review, note) = if let Some(target) = gname_opt
                .and_then(|n| parse_known_glyph_name(font, gid, n, &hudum_vocab, &hud_inventory))
            {
                let gname = gname_opt.map(String::as_str).unwrap_or("");
                match target {
                    ExactTarget::Units(f) => (
                        RuleKind::Units,
                        Some(f),
                        String::new(),
                        false,
                        format!(
                            "U+{primary_cp:04X}: inferred from glyph name '{gname}' / 由字形名自动解析"
                        ),
                    ),
                    ExactTarget::Control(u) => (
                        RuleKind::Control,
                        None,
                        u.as_str().to_owned(),
                        false,
                        format!(
                            "U+{primary_cp:04X}: control inferred from glyph name '{gname}' / 由字形名解析控制符"
                        ),
                    ),
                    ExactTarget::NonUnit(k) => (
                        k,
                        None,
                        String::new(),
                        false,
                        format!(
                            "U+{primary_cp:04X}: inferred from glyph name '{gname}' / 由字形名自动解析"
                        ),
                    ),
                }
            } else if !glyph_has_ink(font, GlyphId::new(u32::from(gid)))
                || gname_opt.is_some_and(|n| n.to_ascii_lowercase().contains("birga"))
            {
                (
                    RuleKind::Passthrough,
                    None,
                    String::new(),
                    true,
                    format!(
                        "PUA punctuation or zero-ink space candidate U+{primary_cp:04X} / 疑似私用区标点或空白码位，请核对"
                    ),
                )
            } else {
                (
                    RuleKind::Units,
                    Some(PositionalForms::uniform("A:isol")),
                    String::new(),
                    true,
                    format!(
                        "TODO: fill 4-slot PositionedWrittenUnits for U+{primary_cp:04X} / 待填写该私用区码位对应的四槽位字形单元"
                    ),
                )
            };

            rules.push(GlyphRuleSpec {
                kind,
                forms,
                control,
                glyph_names: Vec::new(),
                codepoints: pua_cps.iter().map(|cp| format!("U+{cp:04X}")).collect(),
                probes: Vec::new(),
                gid: None,
                review,
                note,
            });
        }
        return Ok(rules);
    }

    let mut cp_entries: Vec<(u32, u16)> = Vec::new();
    for (&gid, cps) in gid_to_cps {
        for &cp in cps {
            let include = match encoding_class {
                EncodingClass::Pua => (0xE000..=0xF8FF).contains(&cp),
                EncodingClass::Z52 => {
                    (0x1820..=0x18AA).contains(&cp) || (0xE000..=0xF8FF).contains(&cp)
                }
                EncodingClass::LatinMapped => (0x0021..=0x007E).contains(&cp),
                EncodingClass::Unicode => false,
            };
            if include && glyph_has_ink(font, GlyphId::new(u32::from(gid))) {
                cp_entries.push((cp, gid));
            }
        }
    }
    cp_entries.sort_unstable();

    let mut rules = Vec::with_capacity(cp_entries.len());
    for (cp, gid) in cp_entries {
        let gname_opt = gid_to_name.get(&gid).cloned();
        let is_known_punct = matches!(cp, 0xE234..=0xE243)
            || gname_opt
                .as_deref()
                .is_some_and(|n| n.to_ascii_lowercase().contains("birga"));

        let (kind, forms, review, note) = if is_known_punct {
            (
                RuleKind::Passthrough,
                None,
                true,
                format!("PUA punctuation candidate U+{cp:04X} / 疑似标点码位，请核对"),
            )
        } else {
            (
                RuleKind::Units,
                Some(PositionalForms::uniform("A:isol")),
                true,
                format!(
                    "TODO: fill 4-slot PositionedWrittenUnits for U+{cp:04X} (gid #{gid}) / 待填写该码位对应的四槽位字形单元"
                ),
            )
        };

        rules.push(GlyphRuleSpec {
            kind,
            forms,
            control: String::new(),
            glyph_names: gname_opt.into_iter().collect(),
            codepoints: vec![format!("U+{cp:04X}")],
            probes: Vec::new(),
            gid: None,
            review,
            note,
        });
    }
    Ok(rules)
}

fn is_multi_vowel_ligature_gid(
    gid: u16,
    gid_to_name: &HashMap<u16, String>,
    probes: &[ShapingProbe],
) -> bool {
    if let Some(name) = gid_to_name.get(&gid) {
        let vowel_count = extract_18xx_codepoints_from_name(name)
            .into_iter()
            .filter(|&cp| (0x1820..=0x1827).contains(&cp))
            .count();
        if vowel_count >= 2 {
            return true;
        }
    }
    probes.iter().any(|p| {
        let (Some(cs), Some(ce)) = (p.cluster, p.end_cluster) else {
            return false;
        };
        p.text
            .chars()
            .skip(cs)
            .take(ce.saturating_sub(cs))
            .filter(|&ch| (0x1820..=0x1827).contains(&(ch as u32)))
            .count()
            >= 2
    })
}

fn has_fvs_char(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c as u32, 0x180B..=0x180D | 0x180F))
}

fn push_gid_probe(probes: &mut Vec<ShapingProbe>, candidate: ShapingProbe) {
    if probes
        .iter()
        .any(|p| p.text == candidate.text && p.glyph_index == candidate.glyph_index)
    {
        return;
    }
    // Prefer FVS-free probes at index 0 so cross-font binding is maximally stable!
    if !has_fvs_char(&candidate.text) && probes.first().is_some_and(|p| has_fvs_char(&p.text)) {
        probes.insert(0, candidate);
        probes.truncate(3);
    } else if probes.len() < 3 {
        probes.push(candidate);
    }
}

fn shape_probe_raw(
    shaper_font: &ShaperFont<'_, '_>,
    language: Option<&Language>,
    text: &str,
) -> Option<Vec<(u16, usize)>> {
    let mut buffer = Buffer::new();
    buffer.set_cluster_level(ClusterLevel::MonotoneCharacters);
    buffer.set_flags(
        BufferFlags::BEGINNING_OF_TEXT
            | BufferFlags::END_OF_TEXT
            | BufferFlags::PRESERVE_DEFAULT_IGNORABLES,
    );
    for (idx, ch) in text.chars().enumerate() {
        buffer.push(ch as u32, idx as u32);
    }
    buffer.set_direction(Direction::LeftToRight);
    buffer.set_script(Some(Script::MONGOLIAN));
    buffer.set_language(language.cloned());
    shape(shaper_font, &mut buffer, ShapeOptions::new()).ok()?;
    let mut out = Vec::with_capacity(buffer.len());
    for info in buffer.glyph_infos() {
        out.push((u16::try_from(info.glyph_id).ok()?, info.cluster as usize));
    }
    Some(out)
}

/// Align `mongol-norm`'s `TokenDetail` sequence with `harfrust`'s output `(gid, cluster)` stream
/// to infer exact `PositionedWrittenUnit` mappings and record `ShapingProbe`s.
///
/// 将 `mongol-norm` 的 `TokenDetail` 序列与 `harfrust` 产出的 `(gid, cluster)` 字形流按字符簇对齐，
/// 自动提取准确的 `PositionedWrittenUnit` 映射并记录动态探针 `ShapingProbe`。
fn align_probe_tokens_and_glyphs(
    font: &Font,
    probe_str: &str,
    tokens: &[TokenDetail],
    glyphs: &[(u16, usize)],
    hud_inventory: &HashSet<(WrittenUnit, Position)>,
    per_gid: &mut HashMap<u16, GidInference>,
) {
    // Map each TokenDetail to its starting char index in `probe_str`.
    // 计算每个 `TokenDetail` 在 `probe_str` 中的起始字符下标及覆盖区间 `[start, end)`。
    let chars: Vec<char> = probe_str.chars().collect();
    let mut token_spans: Vec<(usize, usize, &TokenDetail)> = Vec::with_capacity(tokens.len());
    let mut cursor = 0usize;
    for tok in tokens {
        // Note: `mongol-norm` folds `U+202F` (NNBSP) into `U+180E` (MVS) during tokenization.
        // 注意：`mongol-norm` 分词阶段会将 `U+202F` 折叠为 `U+180E`，对齐探针字符簇时需兼容两者。
        while cursor < chars.len()
            && !(chars[cursor] == tok.cp || (chars[cursor] == '\u{202F}' && tok.cp == '\u{180E}'))
        {
            cursor += 1;
        }
        if cursor >= chars.len() {
            return;
        }
        let start = cursor;
        cursor += 1;
        while cursor < chars.len() && matches!(chars[cursor] as u32, 0x180B..=0x180D | 0x180F) {
            cursor += 1;
        }
        token_spans.push((start, cursor, tok));
    }

    let probe_has_fvs = has_fvs_char(probe_str);
    // Group output glyphs into non-silent primary glyphs + zero-ink trailing FVS/helper glyphs.
    let mut g_idx = 0usize;
    while g_idx < glyphs.len() {
        let (gid, c_start) = glyphs[g_idx];
        let ch = chars.get(c_start).copied().unwrap_or('\0');

        // Zero-ink FVS / ZWNJ / ZWJ helper glyph -> Silent.
        if matches!(ch as u32, 0x180B..=0x180D | 0x180F | 0x200C | 0x200D)
            && !glyph_has_ink(font, GlyphId::new(u32::from(gid)))
        {
            let entry = per_gid.entry(gid).or_default();
            if !probe_has_fvs {
                entry.reached_by_fvs_free_probe = true;
            }
            *entry.non_unit_votes.entry(0).or_insert(0) += 1;
            push_gid_probe(
                &mut entry.probes,
                ShapingProbe {
                    text: probe_str.to_owned(),
                    glyph_index: g_idx,
                    cluster: Some(c_start),
                    end_cluster: None,
                },
            );
            g_idx += 1;
            continue;
        }

        // Find next non-helper glyph's cluster to determine how many tokens `gid` ligated!
        let mut next_g = g_idx + 1;
        while next_g < glyphs.len() {
            let (ngid, nc) = glyphs[next_g];
            let nch = chars.get(nc).copied().unwrap_or('\0');
            let is_zero_fvs = (nc == c_start
                || matches!(nch as u32, 0x180B..=0x180D | 0x180F | 0x200C | 0x200D))
                && !glyph_has_ink(font, GlyphId::new(u32::from(ngid)));
            if is_zero_fvs {
                let entry = per_gid.entry(ngid).or_default();
                if !probe_has_fvs {
                    entry.reached_by_fvs_free_probe = true;
                }
                *entry.non_unit_votes.entry(0).or_insert(0) += 1;
                push_gid_probe(
                    &mut entry.probes,
                    ShapingProbe {
                        text: probe_str.to_owned(),
                        glyph_index: next_g,
                        cluster: Some(nc),
                        end_cluster: None,
                    },
                );
                next_g += 1;
            } else {
                break;
            }
        }

        let c_end = if next_g < glyphs.len() {
            glyphs[next_g].1
        } else {
            chars.len()
        };

        if c_end > c_start {
            // If this glyph's cluster span `[c_start, c_end)` straddles a `(letter, FVS)` token
            // (e.g. a font ligated `B + OE` into `[0..2)` while leaving an unconsumed visible FVS
            // glyph at `[2..3)`), skip observation rather than dropping the straddled letter and
            // emitting a truncated partial-ligature vote.
            let straddles_token = token_spans
                .iter()
                .any(|&(ts, te, _)| (ts < c_start && te > c_start) || (ts < c_end && te > c_end));
            if !straddles_token {
                let covered: Vec<&TokenDetail> = token_spans
                    .iter()
                    .filter(|&&(ts, te, _)| ts >= c_start && te <= c_end)
                    .map(|&(_, _, t)| t)
                    .collect();

                if let Some(obs) = infer_probe_observation(&covered, hud_inventory) {
                    let entry = per_gid.entry(gid).or_default();
                    if !probe_has_fvs {
                        entry.reached_by_fvs_free_probe = true;
                    }
                    match obs {
                        ProbeObservation::SlotUnits(slot, units_str) => {
                            *entry.slot_votes[slot_idx(slot)]
                                .entry(units_str)
                                .or_insert(0) += 1;
                        }
                        ProbeObservation::Control(ctrl) => {
                            *entry.control_votes.entry(ctrl).or_insert(0) += 1;
                        }
                        ProbeObservation::Silent => {
                            *entry.non_unit_votes.entry(0).or_insert(0) += 1;
                        }
                    }
                    push_gid_probe(
                        &mut entry.probes,
                        ShapingProbe {
                            text: probe_str.to_owned(),
                            glyph_index: g_idx,
                            cluster: Some(c_start),
                            end_cluster: Some(c_end),
                        },
                    );
                }
            }
        } else if c_end == c_start && matches!(ch, '\u{180E}' | '\u{202F}') {
            // Shared-cluster MVS + chachlag vowel (`[mvs.vert, U1820_MVS]` both at cluster `c_start`):
            // the leading glyph at `g_idx` is the `Mvs` separator glyph itself.
            let entry = per_gid.entry(gid).or_default();
            if !probe_has_fvs {
                entry.reached_by_fvs_free_probe = true;
            }
            *entry.control_votes.entry(WrittenUnit::Mvs).or_insert(0) += 1;
            push_gid_probe(
                &mut entry.probes,
                ShapingProbe {
                    text: probe_str.to_owned(),
                    glyph_index: g_idx,
                    cluster: Some(c_start),
                    end_cluster: None,
                },
            );
        }

        g_idx = next_g;
    }
}

enum ProbeObservation {
    SlotUnits(Position, String),
    Control(WrittenUnit),
    Silent,
}

fn infer_probe_observation(
    covered: &[&TokenDetail],
    hud_inventory: &HashSet<(WrittenUnit, Position)>,
) -> Option<ProbeObservation> {
    if covered.is_empty() {
        return None;
    }
    if covered.len() == 1 {
        let tok = covered[0];
        match tok.cp {
            '\u{180E}' | '\u{202F}' => return Some(ProbeObservation::Control(WrittenUnit::Mvs)),
            '\u{180A}' => return Some(ProbeObservation::Control(WrittenUnit::Nirugu)),
            '\u{200C}' | '\u{200D}' => return Some(ProbeObservation::Silent),
            _ => {}
        }
    }

    if covered
        .iter()
        .any(|t| is_hudum_unicode_cp(t.cp as u32) && t.written.is_empty())
    {
        return None;
    }

    let letter_toks: Vec<&&TokenDetail> = covered
        .iter()
        .filter(|t| {
            !t.written.is_empty()
                && !matches!(
                    t.cp,
                    '\u{200D}' | '\u{200C}' | '\u{180E}' | '\u{202F}' | '\u{180A}'
                )
        })
        .collect();
    if letter_toks.is_empty() {
        return None;
    }

    let units: Vec<WrittenUnit> = letter_toks
        .iter()
        .flat_map(|t| t.written.iter().copied())
        .collect();
    let first_pos = letter_toks[0].position;
    let last_pos = letter_toks[letter_toks.len() - 1].position;
    let effective_slot = combine_token_positions(first_pos, last_pos);
    let first_cp = letter_toks[0].cp;

    let positioned =
        build_positioned_letter_units(&units, None, effective_slot, Some(first_cp), hud_inventory)?;
    Some(ProbeObservation::SlotUnits(
        effective_slot,
        format_positioned_unit_list(&positioned),
    ))
}

fn combine_token_positions(first: Position, last: Position) -> Position {
    match (first, last) {
        (Position::Isol, Position::Isol) => Position::Isol,
        (Position::Init, Position::Fina) => Position::Isol,
        (Position::Init, _) => Position::Init,
        (_, Position::Fina) => Position::Fina,
        _ => Position::Medi,
    }
}

fn build_positioned_letter_units(
    units: &[WrittenUnit],
    explicit_form: Option<Position>,
    slot: Position,
    source_cp: Option<char>,
    hud_inventory: &HashSet<(WrittenUnit, Position)>,
) -> Option<Vec<PositionedWrittenUnit>> {
    if units.is_empty() {
        return None;
    }
    if units.len() == 1 {
        let u = units[0];
        let form = if let Some(f) = explicit_form {
            if hud_inventory.contains(&(u, f)) {
                f
            } else if matches!(u, WrittenUnit::Zr | WrittenUnit::Cr)
                && hud_inventory.contains(&(u, Position::Init))
            {
                Position::Init
            } else {
                return None;
            }
        } else if slot == Position::Isol
            && ((u == WrittenUnit::A
                && source_cp.is_some_and(|c| !matches!(c, '\u{1820}' | '\u{1821}')))
                || (u == WrittenUnit::I && source_cp.is_some_and(|c| c != '\u{1822}')))
        {
            Position::Init
        } else if hud_inventory.contains(&(u, slot)) {
            slot
        } else if hud_inventory.contains(&(u, Position::Init)) {
            Position::Init
        } else if hud_inventory.contains(&(u, Position::Medi)) {
            Position::Medi
        } else if hud_inventory.contains(&(u, Position::Fina)) {
            Position::Fina
        } else if hud_inventory.contains(&(u, Position::Isol)) {
            Position::Isol
        } else {
            return None;
        };
        if !hud_inventory.contains(&(u, form)) {
            return None;
        }
        Some(vec![PositionedWrittenUnit::new(u, to_unit_position(form))])
    } else {
        let joined_pos = explicit_form.unwrap_or(slot);
        let first_p = match joined_pos {
            Position::Isol | Position::Init => Position::Init,
            _ => Position::Medi,
        };
        let last_p = match joined_pos {
            Position::Isol | Position::Fina => Position::Fina,
            _ => Position::Medi,
        };
        let mut out = Vec::with_capacity(units.len());
        for (idx, &u) in units.iter().enumerate() {
            let p = if idx == 0 {
                first_p
            } else if idx + 1 == units.len() {
                last_p
            } else {
                Position::Medi
            };
            if !hud_inventory.contains(&(u, p)) {
                return None;
            }
            out.push(PositionedWrittenUnit::new(u, to_unit_position(p)));
        }
        Some(out)
    }
}

fn to_unit_position(pos: Position) -> UnitPosition {
    match pos {
        Position::Isol => UnitPosition::Isol,
        Position::Init => UnitPosition::Init,
        Position::Medi => UnitPosition::Medi,
        Position::Fina => UnitPosition::Fina,
    }
}

fn parse_pos_str(s: &str) -> Option<Position> {
    match s {
        "isol" => Some(Position::Isol),
        "init" => Some(Position::Init),
        "medi" => Some(Position::Medi),
        "fina" => Some(Position::Fina),
        _ => None,
    }
}

fn build_hudum_unit_vocab() -> Vec<(&'static str, WrittenUnit)> {
    let mut v: Vec<(&'static str, WrittenUnit)> = WrittenUnit::ALL
        .iter()
        .copied()
        .filter(|u| {
            !matches!(
                u,
                WrittenUnit::Mvs | WrittenUnit::Nirugu | WrittenUnit::Zwj | WrittenUnit::Zwnj
            )
        })
        .map(|u| (u.as_str(), u))
        .collect();
    // Noto Hudum uses `L2`, `S3`, and `K2Vi` as stylistic glyph names for `L`, `S`, and `K2`.
    v.push(("L2", WrittenUnit::L));
    v.push(("S3", WrittenUnit::S));
    v.push(("K2Vi", WrittenUnit::K2));
    v.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(b.0)));
    v
}

/// Unambiguously segment compact Hudum unit names such as `"BAa"` -> `[B, Aa]` or `"AGHx"` -> `[A, G, Hx]`.
/// 无歧义切分紧凑胡都木字形单元名（如 `"BAa"` -> `[B, Aa]`，`"AGHx"` -> `[A, G, Hx]`）。
fn segment_hudum_units(s: &str, vocab: &[(&'static str, WrittenUnit)]) -> Option<Vec<WrittenUnit>> {
    if s.is_empty() {
        return None;
    }
    let n = s.len();
    let mut ways = vec![0u8; n + 1];
    let mut next_choice: Vec<Option<(WrittenUnit, usize)>> = vec![None; n + 1];
    ways[n] = 1;
    for i in (0..n).rev() {
        if !s.is_char_boundary(i) {
            continue;
        }
        let mut count = 0u8;
        let mut pick = None;
        for &(name, unit) in vocab {
            let end = i + name.len();
            if end <= n && s[i..].starts_with(name) && ways[end] > 0 {
                if count == 0 && ways[end] == 1 {
                    pick = Some((unit, end));
                } else {
                    pick = None;
                }
                count = (count + ways[end]).min(2);
                if count == 2 {
                    break;
                }
            }
        }
        ways[i] = count;
        if count == 1 {
            next_choice[i] = pick;
        }
    }
    if ways[0] != 1 {
        return None;
    }
    let mut out = Vec::new();
    let mut cur = 0;
    while cur < n {
        let (u, nxt) = next_choice[cur]?;
        out.push(u);
        cur = nxt;
    }
    Some(out)
}

/// Parse well-known `post` / `CFF` glyph names (Noto Sans Mongolian, `mongfontbuilder`, and standard controls).
/// 解析行业通用的明确字形名（Noto Sans Mongolian、`mongfontbuilder` 以及常见控制符名称）。
fn parse_known_glyph_name(
    font: &Font,
    gid: u16,
    name: &str,
    vocab: &[(&'static str, WrittenUnit)],
    hud_inventory: &HashSet<(WrittenUnit, Position)>,
) -> Option<ExactTarget> {
    if name.starts_with('_') || name == ".notdef" {
        return None;
    }

    match name {
        "mvs" | "mvs.vert" | "mvs.narrow" | "mvs.nominal" | "mvs.wide" | "nnbsp" | "NNBSP"
        | "MVS" | "UMVS" | "MSC" | "MMSC" => return Some(ExactTarget::Control(WrittenUnit::Mvs)),
        "nirugu" | "NIRUGU" | "uni180A.nirugu" | "u180A" | "uni180A" | "U180A" | "U180A_ISOL"
        | "U180A_INIT" | "U180A_MEDI" | "U180A_FINA" | "U180A_FINA_EX" => {
            return Some(ExactTarget::Control(WrittenUnit::Nirugu))
        }
        "nirugu.extend"
        | "zwnj"
        | "zwnj.ignored"
        | "ZWNJ"
        | "zwj"
        | "zwj.ignored"
        | "zero_width_joiner"
        | "zero_width_non_joiner"
        | "nirugu.ignored"
        | "lvs.ignored"
        | "ZWJ"
        | "zerowidth"
        | "masculine"
        | "feminine"
        | ".null"
        | "null"
        | "NUL"
        | "NULL"
        | "nonmarkingreturn"
        | "fvs1.effective"
        | "fvs2.effective"
        | "fvs3.effective"
        | "fvs4.effective" => return Some(ExactTarget::NonUnit(RuleKind::Silent)),
        "u1800.V1" | "u1800.V2" | "u1800.V3" | "u1800.V4" | "uni1800.V1" | "uni1800.V2"
        | "uni1800.V3" | "uni1800.V4" => return Some(ExactTarget::NonUnit(RuleKind::Passthrough)),
        "uni25CC" | "dottedcircle" | "DFVS1" | "DFVS2" | "DFVS3" | "DFVS4" | "UFVS1" | "UFVS2"
        | "UFVS3" | "UFVS4" | "DZWJ" | "DZWNJ" | "DMVS" | "DMSC" | "fvs1.ignored"
        | "fvs2.ignored" | "fvs3.ignored" | "fvs4.ignored" | "fvs1" | "fvs2" | "fvs3" | "fvs4"
        | "FVS1" | "FVS2" | "FVS3" | "FVS4" => {
            let kind = if glyph_has_ink(font, GlyphId::new(u32::from(gid))) {
                RuleKind::VisibleFvs
            } else {
                RuleKind::Silent
            };
            return Some(ExactTarget::NonUnit(kind));
        }
        "N.fina.mvs" => {
            return Some(ExactTarget::Units(PositionalForms::uniform("N:fina")));
        }
        "Hx.fina.mvs" => {
            return Some(ExactTarget::Units(PositionalForms::uniform("Hx:fina")));
        }
        _ => {}
    }

    if is_nirugu_control_glyph_name(name) {
        return Some(ExactTarget::Control(WrittenUnit::Nirugu));
    }

    // Recognize vendor/Delehi/Menk positional & contextual control/format glyph naming conventions:
    // - FVS1..FVS3 (`U+180B..=U+180D`): `uni180B.fvs1_00`, `uni180B.E80B_fvs1.init`, `U180B*`, etc. (ink -> `VisibleFvs`, zero-ink -> `Silent`);
    // - MVS (`U+180E`) & NNBSP (`U+202F`): `uni180E.mvs*`, `uni180E.E80E_mvs`, `uni202F.msc`, `uni202F.nobreak`, `U202F*`;
    // - Zero-ink ZWNJ (`U+200C`) & ZWJ (`U+200D`): `uni200C*`, `uni200D*`, `U200C*`, `U200D*` (`Silent` per `mongol-norm 0.5.0`).
    let upper = name.to_ascii_uppercase();
    let name_cps = extract_18xx_codepoints_from_name(name);
    if matches!(name_cps.as_slice(), [0x180B] | [0x180C] | [0x180D]) {
        let kind = if glyph_has_ink(font, GlyphId::new(u32::from(gid))) {
            RuleKind::VisibleFvs
        } else {
            RuleKind::Silent
        };
        return Some(ExactTarget::NonUnit(kind));
    }
    if name_cps.as_slice() == [0x180E]
        || upper == "UNI202F"
        || upper == "U202F"
        || upper.starts_with("UNI202F.")
        || upper.starts_with("UNI202F_")
        || upper.starts_with("U202F.")
        || upper.starts_with("U202F_")
    {
        return Some(ExactTarget::Control(WrittenUnit::Mvs));
    }
    if (upper == "UNI200C"
        || upper == "UNI200D"
        || upper == "U200C"
        || upper == "U200D"
        || upper.starts_with("UNI200C.")
        || upper.starts_with("UNI200C_")
        || upper.starts_with("U200C.")
        || upper.starts_with("U200C_")
        || upper.starts_with("UNI200D.")
        || upper.starts_with("UNI200D_")
        || upper.starts_with("U200D.")
        || upper.starts_with("U200D_"))
        && !glyph_has_ink(font, GlyphId::new(u32::from(gid)))
    {
        return Some(ExactTarget::NonUnit(RuleKind::Silent));
    }

    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() >= 3 && (parts[0].starts_with("uni18") || parts[0].starts_with("u18")) {
        let first_hex = parts[0]
            .split('_')
            .next()
            .unwrap_or("")
            .trim_start_matches("uni")
            .trim_start_matches('u');
        if let Ok(cp) = u32::from_str_radix(first_hex, 16) {
            if !(0x1820..=0x1842).contains(&cp) {
                return None;
            }
        }
        let units = segment_hudum_units(parts[1], vocab)?;
        let form = parse_pos_str(parts[2])?;
        let slot = if parts.len() >= 4 {
            parts[3]
                .strip_prefix('_')
                .and_then(parse_pos_str)
                .unwrap_or(form)
        } else {
            form
        };
        let positioned =
            build_positioned_letter_units(&units, Some(form), slot, None, hud_inventory)?;
        return Some(ExactTarget::Units(derive_positional_forms(&positioned)));
    }

    if parts.len() == 2 {
        let units = segment_hudum_units(parts[0], vocab)?;
        let form = parse_pos_str(parts[1])?;
        let positioned =
            build_positioned_letter_units(&units, Some(form), form, None, hud_inventory)?;
        return Some(ExactTarget::Units(derive_positional_forms(&positioned)));
    }

    None
}

/// Detect pre-UTN #57 `Noto Sans Mongolian 1.x / 2.00x` glyph naming (`u1820.ini` / `u1820.fin`
/// without 3-part UTN #57 `.A.isol` names).
fn is_noto_1x_glyph_naming(gid_to_name: &HashMap<u16, String>) -> bool {
    let mut has_ini = false;
    let mut has_fin = false;
    for name in gid_to_name.values() {
        if name == "u1820.A.isol" || name == "uni1820.A.isol" {
            return false;
        }
        if name == "u1820.ini" {
            has_ini = true;
        } else if name == "u1820.fin" {
            has_fin = true;
        }
    }
    has_ini && has_fin
}

/// Parse pre-UTN #57 `Noto Sans Mongolian 1.x` (`Version 1.04` / `2.00x`) pure-Hudum glyph names
/// into outline-verified 4-slot [`PositionalForms`].
///
/// Unlike UTN #57 (`Noto 3.x`), `Noto 1.x` uses legacy `.ini`/`.med`/`.fin`/`.V1..3` suffixes where
/// many shapes diverge from UTN #57 (e.g. `u182C.iniV1` is feminine `G:init`, `u1828.medV1` is
/// undotted `A:medi`, `u1822.medV1` is `A:medi I:medi`, `u1836.medV2` is upward-tail `I:fina`, and
/// `u182D_1822.fin` / `.finV1` composite-reference `u182C_1827` `W:fina`).
fn parse_noto_1x_glyph_name(name: &str) -> Option<ExactTarget> {
    let spec: String = match name {
        // 1. Special multi-codepoint / consonant / 2-letter FVS1 ligatures
        "u1829_182F.med" => "A:medi G:medi L:medi".to_owned(),
        "u182E_182E.med" => "M:medi M:medi".to_owned(),
        "u182E_182F.med" => "M:medi L:medi".to_owned(),
        "u182F_182F.med" => "L:medi L:medi".to_owned(),
        "u182D_182F.med" => "G:medi L:medi".to_owned(),
        "u182E_1820_1.finV1" => "M:init Aa:fina".to_owned(),
        "u182Cv1_1820_1.finV1" => "G:init Aa:fina".to_owned(),
        "u182A_182F.ini" => "B:init L:medi".to_owned(),
        "u182A_182F.med" => "B:medi L:medi".to_owned(),

        // 2. Single / base & variant Hudum letters (U+1820..U+1842)
        // U+1820 A
        "u1820" => "A:init A:fina".to_owned(),
        "u1820.V1" => "A:isol".to_owned(),
        "u1820.ini" => "A:init A:medi".to_owned(),
        "u1820.iniV1" => "A:init".to_owned(),
        "u1820.med" => "A:medi".to_owned(),
        "u1820.medV1" => "A:medi A:medi".to_owned(),
        "u1820.medV2" => "A:init".to_owned(),
        "u1820.fin" => "A:fina".to_owned(),
        "u1820.finV1" => "Aa:fina".to_owned(),
        // U+1821 E
        "u1821" => "A:isol".to_owned(),
        "u1821.ini" => "A:init".to_owned(),
        "u1821.iniV1" => "A:init A:medi".to_owned(),
        "u1821.med" => "A:medi".to_owned(),
        "u1821.fin" => "A:fina".to_owned(),
        "u1821.finV1" => "Aa:fina".to_owned(),
        // U+1822 I
        "u1822" => "A:init I:fina".to_owned(),
        "u1822.ini" => "A:init I:medi".to_owned(),
        "u1822.med" => "I:medi".to_owned(),
        "u1822.medV1" => "A:medi I:medi".to_owned(),
        "u1822.fin" => "I:fina".to_owned(),
        // U+1823 O
        "u1823" => "A:init O:fina".to_owned(),
        "u1823.ini" => "A:init O:medi".to_owned(),
        "u1823.med" => "O:medi".to_owned(),
        "u1823.medV1" => "A:medi O:medi".to_owned(),
        "u1823.fin" => "U:fina".to_owned(),
        "u1823.finV1" => "O:fina".to_owned(),
        // U+1824 U
        "u1824" => "A:init O:medi".to_owned(),
        "u1824.iso" => "A:init O:fina".to_owned(),
        "u1824.ini" => "A:init O:medi".to_owned(),
        "u1824.med" => "O:medi".to_owned(),
        "u1824.medV1" => "A:medi O:medi".to_owned(),
        "u1824.fin" => "U:fina".to_owned(),
        // U+1825 OE
        "u1825" => "A:init Ue:fina".to_owned(),
        "u1825.ini" => "A:init O:medi I:medi".to_owned(),
        "u1825.med" => "O:medi".to_owned(),
        "u1825.medV1" => "O:medi I:medi".to_owned(),
        "u1825.medV2" => "A:medi O:medi I:medi".to_owned(),
        "u1825.fin" => "U:fina".to_owned(),
        "u1825.finV1" => "Ue:fina".to_owned(),
        // U+1826 UE
        "u1826" => "A:init O:medi I:medi".to_owned(),
        "u1826.iso" => "A:init Ue:fina".to_owned(),
        "u1826.isoV1" => "A:init U:fina".to_owned(),
        "u1826.ini" => "A:init O:medi I:medi".to_owned(),
        "u1826.iniV1" => "O:init".to_owned(),
        "u1826.med" => "O:medi".to_owned(),
        "u1826.medV1" => "O:medi I:medi".to_owned(),
        "u1826.medV2" => "A:medi O:medi I:medi".to_owned(),
        "u1826.fin" => "U:fina".to_owned(),
        "u1826.finV1" => "Ue:fina".to_owned(),
        // U+1827 EE
        "u1827" => "A:init W:fina".to_owned(),
        "u1827.ini" => "A:init W:medi".to_owned(),
        "u1827.med" => "W:medi".to_owned(),
        "u1827.fin" => "W:fina".to_owned(),
        // U+1828 NA
        "u1828" | "u1828.ini" => "N:init".to_owned(),
        "u1828.iniV1" => "A:init".to_owned(),
        "u1828.med" | "u1828.medV3" => "N:medi".to_owned(),
        "u1828.medV1" => "A:medi".to_owned(),
        "u1828.medV2" | "u1828.finV1" => "N:fina".to_owned(),
        "u1828.fin" => "A:fina".to_owned(),
        // U+1829 ANG
        "u1829" | "u1829.ini" | "u1829.med" => "A:medi G:medi".to_owned(),
        "u1829.fin" => "A:medi G:fina".to_owned(),
        // U+182A BA
        "u182A" | "u182A.ini" => "B:init".to_owned(),
        "u182A.med" => "B:medi".to_owned(),
        "u182A.fin" => "B:fina".to_owned(),
        "u182A.finV1" => "B2:fina".to_owned(),
        // U+182B PA
        "u182B" | "u182B.ini" => "P:init".to_owned(),
        "u182B.med" => "P:medi".to_owned(),
        "u182B.fin" => "P:fina".to_owned(),
        // U+182C QA
        "u182C" | "u182C.ini" => "H:init".to_owned(),
        "u182C.isoV1" | "u182C.iniFem" | "u182C.iniV1" => "G:init".to_owned(),
        "u182C.isoV2" => "Gx:init".to_owned(),
        "u182C.iniV2" => "Hx:init".to_owned(),
        "u182C.med" => "H:medi".to_owned(),
        "u182C.medV1" => "G:medi".to_owned(),
        "u182C.medV2" => "Hx:medi".to_owned(),
        "u182C.medV3" | "u182C.finV1" => "Hx:fina".to_owned(),
        "u182C.fin" => "H:fina".to_owned(),
        // U+182D GA
        "u182D" | "u182D.ini" => "Hx:init".to_owned(),
        "u182D.isoV2" | "u182D.iniFem" | "u182D.iniV2" => "G:init".to_owned(),
        "u182D.iniV1" => "H:init".to_owned(),
        "u182D.med" | "u182D.medNV" => "Hx:medi".to_owned(),
        "u182D.medV1" => "H:medi".to_owned(),
        "u182D.medV2" => "G:medi".to_owned(),
        "u182D.medV3" => "Hx:fina".to_owned(),
        "u182D.fin" => "H:fina".to_owned(),
        "u182D.finV2" => "G:fina".to_owned(),
        // U+182E MA
        "u182E" | "u182E.ini" => "M:init".to_owned(),
        "u182E.med" => "M:medi".to_owned(),
        "u182E.fin" => "M:fina".to_owned(),
        // U+182F LA
        "u182F" | "u182F.ini" => "L:init".to_owned(),
        "u182F.med" => "L:medi".to_owned(),
        "u182F.fin" => "L:fina".to_owned(),
        // U+1830 SA
        "u1830" | "u1830.ini" => "S:init".to_owned(),
        "u1830.med" => "S:medi".to_owned(),
        "u1830.fin" | "u1830.finV2" => "S:fina".to_owned(),
        "u1830.finV1" => "Sz:fina".to_owned(),
        // U+1831 SHA
        "u1831" | "u1831.ini" => "Sh:init".to_owned(),
        "u1831.med" => "Sh:medi".to_owned(),
        "u1831.fin" => "Sh:fina".to_owned(),
        // U+1832 TA
        "u1832" | "u1832.ini" => "T:init".to_owned(),
        "u1832.med" => "D:medi".to_owned(),
        "u1832.medV1" => "T:medi".to_owned(),
        "u1832.fin" => "T:fina".to_owned(),
        // U+1833 DA
        "u1833" | "u1833.iniV1" => "D:init".to_owned(),
        "u1833.ini" => "T:init".to_owned(),
        "u1833.med" => "D:medi".to_owned(),
        "u1833.medV1" => "Dd:medi".to_owned(),
        "u1833.fin" => "Dd:fina".to_owned(),
        "u1833.finV1" => "D:fina".to_owned(),
        // U+1834 CHA
        "u1834" | "u1834.ini" => "Ch:init".to_owned(),
        "u1834.med" => "Ch:medi".to_owned(),
        "u1834.fin" => "Ch:fina".to_owned(),
        // U+1835 JA
        "u1835" | "u1835.ini" => "I:init".to_owned(),
        "u1835.V1" | "u1835.medV1" => "I:fina".to_owned(),
        "u1835.med" => "J:medi".to_owned(),
        "u1835.fin" => "J:fina".to_owned(),
        // U+1836 YA
        "u1836" | "u1836.ini" | "u1836.med" => "Y:init".to_owned(),
        "u1836.iniV1" | "u1836.medV1" => "I:init".to_owned(),
        "u1836.medV2" | "u1836.fin" => "I:fina".to_owned(),
        // U+1837 RA
        "u1837" | "u1837.ini" => "R:init".to_owned(),
        "u1837.med" => "R:medi".to_owned(),
        "u1837.fin" => "R:fina".to_owned(),
        // U+1838 WA
        "u1838" | "u1838.ini" | "u1838.med" => "W:init".to_owned(),
        "u1838.fin" => "W:fina".to_owned(),
        "u1838.finV1" => "U:fina".to_owned(),
        // U+1839 FA
        "u1839" | "u1839.ini" => "F:init".to_owned(),
        "u1839.med" => "F:medi".to_owned(),
        "u1839.fin" => "F:fina".to_owned(),
        // U+183A KA
        "u183A" | "u183A.ini" => "K2:init".to_owned(),
        "u183A.iniV1" => "G:init".to_owned(),
        "u183A.med" => "K2:medi".to_owned(),
        "u183A.medV1" => "G:medi".to_owned(),
        "u183A.fin" => "K2:fina".to_owned(),
        // U+183B KHA
        "u183B" | "u183B.ini" => "K:init".to_owned(),
        "u183B.med" => "K:medi".to_owned(),
        "u183B.fin" => "K:fina".to_owned(),
        // U+183C TSA
        "u183C" | "u183C.ini" => "C:init".to_owned(),
        "u183C.med" => "C:medi".to_owned(),
        "u183C.fin" => "C:fina".to_owned(),
        // U+183D ZA
        "u183D" | "u183D.ini" => "Z:init".to_owned(),
        "u183D.med" => "Z:medi".to_owned(),
        "u183D.fin" => "Z:fina".to_owned(),
        // U+183E HAA
        "u183E" | "u183E.ini" => "A:init Hr:medi".to_owned(),
        "u183E.med" => "Hr:medi".to_owned(),
        "u183E.fin" => "Hr:fina".to_owned(),
        // U+183F ZRA
        "u183F" | "u183F.ini" => "Rh:init".to_owned(),
        "u183F.med" => "Rh:medi".to_owned(),
        "u183F.fin" => "Rh:fina".to_owned(),
        // U+1840 LHA
        "u1840" | "u1840.ini" => "L:init Hr:medi".to_owned(),
        "u1840.med" | "u1840.fin" => "L:medi Hr:medi".to_owned(),
        // U+1841 ZHI
        "u1841" | "u1841.ini" | "u1841.med" | "u1841.fin" => "Zr:init".to_owned(),
        // U+1842 CHI
        "u1842" | "u1842.ini" | "u1842.med" | "u1842.fin" => "Cr:init".to_owned(),

        // 3. Bowed consonant (`u182A..u182D`, `u1839..u183B`) + vowel (`1820..1827`) ligatures
        _ => parse_noto_1x_bowed_ligature(name)?,
    };

    Some(ExactTarget::Units(derive_positional_forms_from_str(&spec)))
}

fn parse_noto_1x_bowed_ligature(name: &str) -> Option<String> {
    let (stem_pair, suf) = match name.split_once('.') {
        Some((a, b)) if !b.contains('.') => (a, b),
        Some(_) => return None,
        None => (name, ""),
    };
    let (c_stem, v_hex) = stem_pair.split_once('_')?;
    if v_hex.contains('_') {
        return None;
    }

    if let Some(c_unit) = match c_stem {
        "u182A" => Some("B"),
        "u182B" => Some("P"),
        "u1839" => Some("F"),
        "u183A" => Some("K2"),
        "u183B" => Some("K"),
        _ => None,
    } {
        let s = match v_hex {
            "1820" | "1821" => match suf {
                "" => format!("{c_unit}:init Aa:fina"),
                "ini" => format!("{c_unit}:init A:medi"),
                "med" => format!("{c_unit}:medi A:medi"),
                "fin" => format!("{c_unit}:medi Aa:fina"),
                _ => return None,
            },
            "1822" => match suf {
                "" => format!("{c_unit}:init I:fina"),
                "ini" => format!("{c_unit}:init I:medi"),
                "med" => format!("{c_unit}:medi I:medi"),
                "fin" => format!("{c_unit}:medi I:fina"),
                _ => return None,
            },
            "1823" | "1824" => match suf {
                "" => format!("{c_unit}:init O:fina"),
                "ini" => format!("{c_unit}:init O:medi"),
                "med" => format!("{c_unit}:medi O:medi"),
                "fin" => format!("{c_unit}:medi O:fina"),
                _ => return None,
            },
            "1825" | "1826" => match suf {
                "" => format!("{c_unit}:init O:fina"),
                "V1" => format!("{c_unit}:init Ue:fina"),
                "ini" => format!("{c_unit}:init O:medi I:medi"),
                "med" => format!("{c_unit}:medi O:medi"),
                "medV1" => format!("{c_unit}:medi O:medi I:medi"),
                "fin" => format!("{c_unit}:medi O:fina"),
                "finV1" => format!("{c_unit}:medi Ue:fina"),
                _ => return None,
            },
            "1827" => match suf {
                "" => format!("{c_unit}:init W:fina"),
                "ini" => format!("{c_unit}:init W:medi"),
                "med" => format!("{c_unit}:medi W:medi"),
                "fin" => format!("{c_unit}:medi W:fina"),
                _ => return None,
            },
            _ => return None,
        };
        return Some(s);
    }

    if matches!(c_stem, "u182C" | "u182D") {
        if matches!(v_hex, "1821" | "1822" | "1827") {
            let is_dotted = matches!(suf, "V1" | "iniV1" | "iniV2" | "medV1" | "finV1");
            let cu = if is_dotted { "Gx" } else { "G" };
            let base_pos = match suf {
                "" | "V1" => Position::Isol,
                "ini" | "iniV1" | "iniV2" => Position::Init,
                "med" | "medV1" => Position::Medi,
                "fin" | "finV1" => Position::Fina,
                _ => return None,
            };
            let c_p = if matches!(base_pos, Position::Isol | Position::Init) {
                "init"
            } else {
                "medi"
            };
            let v_u = match v_hex {
                "1821" => {
                    if matches!(base_pos, Position::Isol | Position::Fina) {
                        "Aa:fina"
                    } else {
                        "A:medi"
                    }
                }
                "1822" => {
                    // Noto 1.04 glyf composite bug: u182D_1822.fin & .finV1 reference u182C_1827 (W:fina)!
                    if c_stem == "u182D" && base_pos == Position::Fina {
                        "W:fina"
                    } else if matches!(base_pos, Position::Isol | Position::Fina) {
                        "I:fina"
                    } else {
                        "I:medi"
                    }
                }
                "1827" => {
                    if matches!(base_pos, Position::Isol | Position::Fina) {
                        "W:fina"
                    } else {
                        "W:medi"
                    }
                }
                _ => return None,
            };
            return Some(format!("{cu}:{c_p} {v_u}"));
        }

        if c_stem == "u182C" && v_hex == "1825" {
            let s = match suf {
                "" => "G:init Ue:fina",
                "V1" | "V3" => "G:init O:fina",
                "V2" => "Gx:init Ue:fina",
                "ini" => "G:init O:medi I:medi",
                "iniV1" => "G:init O:medi",
                "iniV2" => "Gx:init O:medi I:medi",
                "iniV3" => "Gx:init O:medi",
                "med" => "G:medi O:medi",
                "medV1" => "G:medi O:medi I:medi",
                "medV2" => "Gx:medi O:medi",
                "medV3" => "Gx:medi O:medi I:medi",
                "fin" => "G:medi O:fina",
                "finV1" => "G:medi Ue:fina",
                "finV2" => "Gx:medi O:fina",
                "finV3" => "Gx:medi Ue:fina",
                _ => return None,
            };
            return Some(s.to_owned());
        }

        if c_stem == "u182C" && v_hex == "1826" {
            let s = match suf {
                "" => "G:init O:fina",
                "V1" => "G:init Ue:fina",
                "V2" => "Gx:init O:fina",
                "V3" => "Gx:init Ue:fina",
                "ini" => "G:init O:medi I:medi",
                "iniV1" => "Gx:init O:medi I:medi",
                "iniV2" => "G:init O:medi",
                "iniV3" => "Gx:init O:medi",
                "med" => "G:medi O:medi",
                "medV1" => "G:medi O:medi I:medi",
                "medV2" => "Gx:medi O:medi",
                "medV3" => "Gx:medi O:medi I:medi",
                "fin" => "G:medi O:fina",
                "finV1" => "G:medi Ue:fina",
                "finV2" => "Gx:medi O:fina",
                "finV3" => "Gx:medi Ue:fina",
                _ => return None,
            };
            return Some(s.to_owned());
        }

        if c_stem == "u182D" && matches!(v_hex, "1825" | "1826") {
            let s = match suf {
                "" => "G:init O:fina",
                "V1" => "G:init Ue:fina",
                "V2" => "Gx:init O:fina",
                "V3" => "Gx:init Ue:fina",
                "ini" => "G:init O:medi I:medi",
                "iniV1" => "Gx:init O:medi I:medi",
                "med" => "G:medi O:medi",
                "medV1" => "G:medi O:medi I:medi",
                "medV2" => "Gx:medi O:medi",
                "medV3" => "Gx:medi O:medi I:medi",
                "fin" => "G:medi O:fina",
                "finV1" => "G:medi Ue:fina",
                "finV2" => "Gx:medi O:fina",
                "finV3" => "Gx:medi Ue:fina",
                _ => return None,
            };
            return Some(s.to_owned());
        }
    }

    None
}

/// Return a detailed human-review explanation (`review: true`) whenever a `Noto Sans Mongolian 1.x`
/// glyph diverges from UTN #57 (`Noto 2.x/3.x`) in FVS, MVS/NNBSP, `QA`/`GA`, `OE`/`UE`, `I`/`Y`/`W`,
/// `NA`/`DA`/`TA`, or ligature behavior, has a composite outline quirk, or is unprobed in `GSUB`.
fn noto_1x_utn57_divergence_note(name: &str, probes: &[ShapingProbe]) -> Option<String> {
    let mut notes: Vec<&'static str> = Vec::new();

    match name {
        // MVS / NNBSP / Birga
        "MVS" => notes.push(
            "UTN #57 divergence [MVS]: U+180E draws a visible [MVS] box glyph and triggers only chachlag (-a/-e), never case suffixes",
        ),
        "NNBSP" => notes.push(
            "UTN #57 divergence [MVS/NNBSP]: U+202F triggers only case suffixes (-un/-yin/-du/-aca), never chachlag (-a/-e)",
        ),
        "u1800.V1" | "u1800.V2" | "u1800.V3" | "u1800.V4" => notes.push(
            "UTN #57 divergence [Birga FVS/ZWJ]: legacy Lookup 0 U+1800 + FVS1..3 / ZWJ Birga ligature",
        ),

        // A / E variants
        "u1820.V1" | "u1820.iniV1" | "u1820.medV1" | "u1821.iniV1" => notes.push(
            "UTN #57 divergence [A/E FVS]: legacy FVS1 override on A/E",
        ),
        "u1820.medV2" => notes.push(
            "UTN #57 divergence [NNBSP -aca / A+FVS2]: Lookup 9 NNBSP -aca initial A or medial A+FVS2 -> crowned A:init",
        ),
        "u1820.finV1" | "u1821.finV1" => notes.push(
            "UTN #57 divergence [MVS/FVS1 chachlag]: triggered only by U+180E MVS or A/E+FVS1 (never by U+202F NNBSP)",
        ),

        // I / O / U / OE / UE
        "u1822.med" => notes.push(
            "UTN #57 divergence [I diphthong/suffix]: post-vocalic medial I (sain, bain-a) and NNBSP -iyar stay single-shin I:medi instead of UTN #57 double-shin I+I",
        ),
        "u1822.medV1" => notes.push(
            "UTN #57 divergence [I+FVS1 / hyphen]: medial I+FVS1 (or Lookup 12 after hyphen/dash) -> crowned A:medi I:medi",
        ),
        "u1823.medV1" | "u1824.medV1" => notes.push(
            "UTN #57 divergence [O/U FVS1 / hyphen]: O/U+FVS1 (or Lookup 12 after hyphen/dash) -> crowned A:medi O:medi",
        ),
        "u1823.fin" | "u1824.fin" => notes.push(
            "UTN #57 divergence [O/U after QA/GA]: masculine QA/GA + O/U does not ligate and renders U:fina tail instead of UTN #57 O:fina belly",
        ),
        "u1823.finV1" => notes.push(
            "UTN #57 divergence [O FVS1]: final O+FVS1 -> round O:fina",
        ),
        "u1825.med" | "u1826.med" => notes.push(
            "UTN #57 divergence [OE/UE context]: medial OE/UE defaults to O:medi; first-syllable OI shin only fires directly after non-bowed initial consonant",
        ),
        "u1825.medV1" | "u1826.medV1" => notes.push(
            "UTN #57 divergence [OE/UE first-syllable / FVS1]: O:medi I:medi triggered after non-bowed initial consonant or via +FVS1",
        ),
        "u1825.medV2" | "u1826.medV2" => notes.push(
            "UTN #57 divergence [OE/UE FVS2 / hyphen]: OE/UE+FVS2 (or Lookup 12 after hyphen/dash) -> crowned A:medi O:medi I:medi",
        ),
        "u1825.fin" | "u1826.fin" => notes.push(
            "UTN #57 divergence [OE/UE fina]: un-ligated final OE/UE defaults to U:fina (requires +FVS1 for Ue:fina)",
        ),
        "u1825.finV1" | "u1826.finV1" => notes.push(
            "UTN #57 divergence [OE/UE FVS1]: final OE/UE+FVS1 -> Ue:fina",
        ),
        "u1826.isoV1" => notes.push(
            "UTN #57 divergence [UE FVS1]: isolated UE+FVS1 -> A:init U:fina (UTN #57 uses O:fina)",
        ),
        "u1826.iniV1" => notes.push(
            "UTN #57 divergence [NNBSP -uen / UE+FVS1]: Lookup 9 NNBSP suffix initial UE or UE+FVS1 -> crownless O:init",
        ),

        // NA / BA / SA / TA / DA / JA / YA / WA / KA
        "u1828.iniV1" => notes.push(
            "UTN #57 divergence [NA FVS1]: initial NA+FVS1 -> undotted A:init",
        ),
        "u1828.med" => notes.push(
            "UTN #57 divergence [NA context]: dotted N:medi used only before vowels (pre-consonantal NA switches to undotted u1828.medV1)",
        ),
        "u1828.medV1" => notes.push(
            "UTN #57 divergence [NA FVS1 swap]: pre-consonantal NA and NA+FVS1 -> undotted A:medi (UTN #57 maps NA+FVS1 to dotted N:medi)",
        ),
        "u1828.medV2" => notes.push(
            "UTN #57 divergence [NA MVS/FVS2]: NA before U+180E MVS and medial NA+FVS2 -> N:fina",
        ),
        "u1828.medV3" => notes.push(
            "UTN #57 divergence [NA FVS2/3]: initial NA+FVS2 or medial NA+FVS3 (and Todo NNBSP -na) -> crownless dotted N:medi",
        ),
        "u1828.finV1" => notes.push(
            "UTN #57 divergence [NA FVS2]: dotted final N:fina uses NA+FVS2 (NA+FVS1 leaves final u1828.fin unchanged)",
        ),
        "u182A.finV1" => notes.push(
            "UTN #57 divergence [BA FVS1]: final BA+FVS1 -> B2:fina",
        ),
        "u1830.finV1" | "u1830.finV2" => notes.push(
            "UTN #57 divergence [SA FVS1/2]: final SA+FVS1 -> Sz:fina, SA+FVS2 -> S:fina",
        ),
        "u1832.med" => notes.push(
            "UTN #57 divergence [TA context]: pre-consonantal medial TA stays D:medi loop instead of UTN #57 T:medi",
        ),
        "u1832.medV1" => notes.push(
            "UTN #57 divergence [TA FVS1]: medial TA+FVS1 -> T:medi",
        ),
        "u1833.ini" => notes.push(
            "UTN #57 divergence [DA context]: initial DA defaults to T:init even after U+180E MVS (only U+202F NNBSP -du triggers D:init)",
        ),
        "u1833.iniV1" | "u1833.medV1" | "u1833.finV1" => notes.push(
            "UTN #57 divergence [DA FVS1 / NNBSP -du]: legacy DA FVS1 or NNBSP -du/-due variant",
        ),
        "u1835.V1" | "u1835.medV1" => notes.push(
            "UTN #57 divergence [JA FVS1]: JA+FVS1 -> I:isol / I:fina",
        ),
        "u1836.iniV1" | "u1836.medV1" => notes.push(
            "UTN #57 divergence [YA FVS1 / NNBSP -yin]: unhooked I:init / I:medi",
        ),
        "u1836.medV2" => notes.push(
            "UTN #57 divergence [YA FVS2]: medial YA+FVS2 renders upward-tail I:fina instead of UTN #57 double-shin I:medi I:medi",
        ),
        "u1838.fin" => notes.push(
            "UTN #57 divergence [WA MVS bug]: Lookup 9 checks u1838 instead of u1838.fin before MVS, so WA before MVS stays W:fina without +FVS1",
        ),
        "u1838.finV1" => notes.push(
            "UTN #57 divergence [WA FVS1]: final WA+FVS1 -> U:fina",
        ),
        "u183A.iniV1" | "u183A.medV1" => notes.push(
            "UTN #57 divergence [KA FVS1]: KA+FVS1 -> feminine G:init / G:medi",
        ),

        // QA (U+182C) & GA (U+182D)
        "u182C.isoV1" | "u182C.isoV2" => notes.push(
            "UTN #57 divergence [QA FVS]: isolated QA+FVS1 -> G:init, QA+FVS2 -> two-dotted Gx:init",
        ),
        "u182C.ini" | "u182C.med" => notes.push(
            "UTN #57 divergence [QA context]: pre-consonantal QA (e.g. QA+NA/MA/LA) stays masculine H instead of UTN #57 feminine G",
        ),
        "u182C.iniFem" => notes.push(
            "UTN #57 divergence [QA dead Fem target]: defined in Lookup 19 (u182C.ini -> u182C.iniFem) but never invoked by Lookup 11",
        ),
        "u182C.iniV1" | "u182C.medV1" => notes.push(
            "UTN #57 divergence [QA FVS1/FVS2 swap]: QA+FVS1 selects feminine G (UTN #57 uses FVS1 for two-dotted Hx)",
        ),
        "u182C.iniV2" | "u182C.medV2" => notes.push(
            "UTN #57 divergence [QA FVS1/FVS2 swap]: QA+FVS2 selects two-dotted Hx (UTN #57 uses FVS1)",
        ),
        "u182C.medV3" | "u182C.finV1" => notes.push(
            "UTN #57 divergence [QA FVS/MVS]: two-dotted Hx:fina variant",
        ),
        "u182D" => notes.push(
            "UTN #57 divergence [GA isol]: isolated GA defaults to two-dotted Hx:init",
        ),
        "u182D.isoV2" => notes.push(
            "UTN #57 divergence [GA FVS2]: isolated GA+FVS2 -> feminine G:init",
        ),
        "u182D.ini" => notes.push(
            "UTN #57 divergence [GA context]: initial GA before consonants (except RA+fem vowel) stays two-dotted Hx:init instead of UTN #57 G:init",
        ),
        "u182D.iniFem" => notes.push(
            "UTN #57 divergence [GA context]: Lookup 11 feminine G:init triggered before feminine vowels or RA+feminine vowel",
        ),
        "u182D.iniV1" | "u182D.medV1" => notes.push(
            "UTN #57 divergence [GA FVS1]: GA+FVS1 selects undotted masculine H",
        ),
        "u182D.iniV2" | "u182D.medV2" => notes.push(
            "UTN #57 divergence [GA FVS2]: GA+FVS2 selects feminine G (UTN #57 uses FVS3 in medial)",
        ),
        "u182D.med" => notes.push(
            "UTN #57 divergence [GA context]: post-consonantal medial GA before masculine vowel stays dotted Hx:medi instead of UTN #57 G:medi",
        ),
        "u182D.medNV" => notes.push(
            "UTN #57 divergence [GA ZWJ]: Lookup 6 medial GA+ZWJ stays dotted Hx:medi",
        ),
        "u182D.medV3" => notes.push(
            "UTN #57 divergence [GA MVS/FVS3]: Lookup 9 maps ALL final GA before MVS (including masculine ag-a) and GA+FVS3 to dotted Hx:fina instead of UTN #57 undotted H:fina",
        ),
        "u182D.fin" => notes.push(
            "UTN #57 divergence [GA harmony]: final GA after consonants in feminine words (e.g. emg) lacks long-distance vowel harmony and stays masculine H:fina",
        ),
        "u182D.finV2" => notes.push(
            "UTN #57 divergence [GA FVS2]: feminine final G:fina uses GA+FVS2 (UTN #57 uses FVS1)",
        ),

        // Composite outline bugs & special ligatures
        "u182D_1822.fin" => notes.push(
            "Noto 1.x glyf composite bug + UTN #57 divergence: u182D_1822.fin references component u182C_1827 (W:fina tail instead of I:fina), visually rendering G:medi W:fina on word-final GA+I",
        ),
        "u182D_1822.finV1" => notes.push(
            "Noto 1.x glyf composite bug + FVS1 divergence: u182D_1822.finV1 references component u182C_1827 (W:fina tail instead of I:fina), visually rendering Gx:medi W:fina on GA+FVS1+I",
        ),
        "u182A_182F.ini" | "u182A_182F.med" | "u182D_182F.med" | "u182E_182E.med"
        | "u182E_182F.med" | "u182F_182F.med" => notes.push(
            "UTN #57 divergence [consonant ligature]: legacy Lookup 21/23 consonant-liquid/nasal ligature (BL/GL/MM/ML/LL)",
        ),
        "u182E_1820_1.finV1" | "u182Cv1_1820_1.finV1" => notes.push(
            "UTN #57 divergence [2-letter FVS1 ligature]: legacy Lookup 17 2-letter MA+A/E+FVS1 or QA+FVS1+A/E+FVS1 chachlag ligature",
        ),
        _ => {}
    }

    // Bowed OE/UE (`_1825` / `_1826`) and dotted feminine velar (`u182C_` / `u182D_` `.V*`) ligatures.
    if notes.is_empty() {
        let (stem_pair, suf) = match name.split_once('.') {
            Some((a, b)) => (a, b),
            None => (name, ""),
        };
        if let Some((c_stem, v_hex)) = stem_pair.split_once('_') {
            if matches!(v_hex, "1825" | "1826") {
                if c_stem == "u182C" && v_hex == "1825" && suf.is_empty() {
                    notes.push(
                        "UTN #57 divergence [QA+OE asymmetry]: bare 2-letter QA+OE includes Ue:fina tail (unlike QA+UE and GA/B/P/F/K+OE/UE which omit Ue tail)",
                    );
                } else if suf.is_empty() {
                    notes.push(
                        "UTN #57 divergence [bowed OE/UE]: bare 2-letter bowed+OE/UE omits Ue tail (O:fina; requires +FVS1 for Ue:fina)",
                    );
                } else if suf == "med" {
                    notes.push(
                        "UTN #57 divergence [bowed OE/UE]: post-initial medial bowed+OE/UE omits OI shin (O:medi; requires +FVS1 for O:medi I:medi)",
                    );
                } else if suf == "fin" {
                    notes.push(
                        "UTN #57 divergence [bowed OE/UE]: word-final bowed+OE/UE defaults to O:fina (requires +FVS1 for Ue:fina)",
                    );
                } else if suf.contains('V') {
                    notes.push(
                        "UTN #57 divergence [bowed OE/UE FVS]: legacy FVS variant controlling Ue tail, OI shin, or two-dotted Gx",
                    );
                }
            } else if matches!(c_stem, "u182C" | "u182D") && suf.contains('V') {
                notes.push(
                    "UTN #57 divergence [QA/GA feminine FVS ligature]: two-dotted Gx ligature triggered via legacy QA/GA+FVS1/2",
                );
            }
        }
    }

    // Unprobed / GSUB-shadowed / nominal cmap-only Hudum glyphs.
    if probes.is_empty() && name.starts_with("u18") && !name.starts_with("u180A") {
        match name {
            "u1829_182F.med" => notes.push(
                "unprobed in Hudum GSUB: AGL.medi composite base referenced only by Extended Mongolian (Todo/Sibe) glyphs",
            ),
            "u1824" | "u1826" => notes.push(
                "unprobed nominal cmap glyph: substituted by .iso in GSUB isol; nominal outline lacks final tail",
            ),
            "u182C.iniFem" => notes.push(
                "unprobed in GSUB: Lookup 19 target never invoked by Lookup 11",
            ),
            "u183A_1825.V1" | "u183A_1825.finV1" | "u183A_1825.medV1" | "u183A_1826.V1"
            | "u183A_1826.finV1" | "u183A_1826.medV1" => notes.push(
                "unprobed/shadowed in GSUB: Lookup 21 ligature expects u1825/1826.finV1/.medV1 before Lookup 22 creates it",
            ),
            _ => notes.push("unprobed Hudum glyph: verify outline vs 4-slot assignment"),
        }
    }

    if notes.is_empty() {
        None
    } else {
        Some(notes.join("; "))
    }
}

/// Generate a thorough canonical Mongolian probe corpus covering:
/// - All Hudum base letters (`U+1820..U+1842`) in `isol`, `init`, `medi`, `fina` contexts;
/// - All FVS1..FVS4 combinations on base letters in `isol`, `init`, `medi`, `fina`;
/// - All bowed consonant (`B`, `P`, `H`, `G`, `F`, `K`, `K2`) + vowel/liquid (`A..W`, `M`, `L`) ligatures;
/// - MVS chachlag (`-a`/`-e` after `N`, `H`, `G`, `B`, `S`, `R`, `L`, `M`) and NNBSP (`U+202F`) case suffixes;
/// - Nirugu (`U+180A`) and `ZWNJ` (`U+200C`) contexts.
///
/// 生成全面覆盖胡都木字形与连写环境的标准探针词表（孤立/词首/词中/词尾、全部 FVS1..4 组合、
/// 弯头辅音+元音合字、MVS 隔音尾与 U+202F 附加格后缀、Nirugu 延音符及 ZWNJ 断连环境）。
fn build_canonical_probe_words() -> Vec<String> {
    let mut probes = Vec::with_capacity(640);

    let hudum_letters: Vec<char> = (0x1820u32..=0x1842u32).filter_map(char::from_u32).collect();

    // 1. Bare letters in isolated, initial, medial (pre-vocalic & pre-consonantal), and final contexts.
    // 1. 无变体选择符的基础字母（孤立、词首、元音前/辅音前词中、词尾语境）。
    for &ch in &hudum_letters {
        probes.push(format!("{ch}"));
        probes.push(format!("{ch}\u{1820}\u{182F}")); // X + a + l (init masculine / 阳性词首)
        probes.push(format!("{ch}\u{1821}\u{182F}")); // X + e + l (init feminine / 阴性词首)
        probes.push(format!("{ch}\u{1828}")); // X + n (init pre-consonantal / 辅音前词首)
        probes.push(format!("\u{1830}\u{1820}{ch}\u{1820}\u{182F}")); // sa + X + al (medi masc / 阳性元音前词中)
        probes.push(format!("\u{1830}\u{1821}{ch}\u{1821}\u{182F}")); // se + X + el (medi fem / 阴性元音前词中)
        probes.push(format!("\u{1830}\u{1820}{ch}\u{1828}")); // sa + X + n (medi masc pre-consonantal / 阳性辅音前词中)
        probes.push(format!("\u{1830}\u{1821}{ch}\u{1828}")); // se + X + n (medi fem pre-consonantal / 阴性辅音前词中)
        probes.push(format!("\u{1830}\u{1820}{ch}")); // sa + X (fina masc / 阳性词尾)
        probes.push(format!("\u{1830}\u{1821}{ch}")); // se + X (fina fem / 阴性词尾)
        if (0x1820..=0x1827).contains(&(ch as u32)) {
            probes.push(format!("\u{1830}{ch}\u{182F}")); // s + V + l (1st-syllable medi vowel, e.g. soel / suel)
            probes.push(format!("\u{1830}{ch}")); // s + V (1st-syllable fina vowel, e.g. soe / sue)
        }
    }

    // 2. FVS-free natural contextual words (diphthongs, velar clusters, all consonant MVS chachlag
    //    contexts, and NNBSP case suffixes) placed BEFORE FVS probes so natural contextual shapes
    //    are recorded ahead of explicit FVS overrides.
    // 2. 无 FVS 的自然上下文探针词（双元音、舌根音连写、全辅音 MVS 隔音尾、全套 U+202F 格后缀），
    //    置于 FVS 探针之前，使跨字体兼容的自然上下文探针优先于显式 FVS 探针。
    for cp in 0x1828u32..=0x1842u32 {
        if let Some(ch) = char::from_u32(cp) {
            probes.push(format!("\u{1820}{ch}\u{180E}\u{1820}")); // a + C + MVS + a (e.g. aq-a)
            probes.push(format!("\u{1821}{ch}\u{180E}\u{1821}")); // e + C + MVS + e (e.g. ek-e)
            probes.push(format!("\u{1830}\u{1820}{ch}\u{180E}\u{1820}")); // sa + C + MVS + a
            probes.push(format!("\u{1830}\u{1821}{ch}\u{180E}\u{1821}")); // se + C + MVS + e
        }
    }

    probes.extend(
        [
            "\u{1820}\u{1822}",                                 // ai (diphthong / 双元音)
            "\u{1821}\u{1822}",                                 // ei
            "\u{1823}\u{1822}",                                 // oi
            "\u{1824}\u{1822}",                                 // ui
            "\u{1825}\u{1822}",                                 // oei
            "\u{1826}\u{1822}",                                 // uei
            "\u{1830}\u{1820}\u{1822}\u{1828}", // sain (medi double-shin I / 词中双齿 I)
            "\u{1832}\u{1821}\u{1822}\u{1828}", // tein (medi fem double-shin I / 阴性词中双齿 I)
            "\u{1830}\u{1820}\u{1822}",         // sai (fina double-shin I / 词尾双元音)
            "\u{1832}\u{1821}\u{1822}",         // tei
            "\u{1829}",                         // ng isol
            "\u{1829}\u{1820}",                 // nga
            "\u{1820}\u{1829}\u{1828}\u{1820}", // angna (NG + N cluster)
            "\u{1820}\u{1829}\u{182C}\u{1820}", // angqa (NG + Q cluster)
            "\u{1820}\u{1829}\u{182C}\u{180E}\u{1820}", // angq-a (NG + Q + MVS + a)
            "\u{1820}\u{1829}\u{182D}\u{180E}\u{1820}", // angg-a
            "\u{1821}\u{1829}\u{182D}\u{180E}\u{1821}", // engg-e
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}", // monggol
            "\u{1820}\u{1829}\u{182E}\u{1820}", // angma (NG + M cluster)
            "\u{1820}\u{1829}\u{182F}\u{1820}", // angla (NG + L cluster)
            "\u{1820}\u{1829}\u{1832}\u{1820}", // angta (NG + T cluster)
            "\u{1820}\u{1829}\u{1833}\u{1820}", // angda (NG + D cluster)
            "\u{1820}\u{1829}\u{1836}\u{1820}", // angya (NG + Y cluster)
            "\u{1820}\u{1829}\u{1837}\u{1820}", // angra (NG + R cluster)
            "\u{1820}\u{1829}\u{1838}\u{1820}", // angwa (NG + W cluster)
            "\u{1820}\u{182E}\u{182F}\u{1820}", // amla (M + L cluster)
            "\u{1820}\u{182E}\u{182E}\u{1820}", // amma (M + M cluster)
            "\u{1820}\u{182F}\u{182F}\u{1820}", // alla (L + L cluster)
            "\u{1821}\u{182D}\u{1832}\u{1821}", // egte (fem G + T cluster)
            "\u{1821}\u{182D}\u{1833}\u{1821}", // egde (fem G + D cluster)
            "\u{1821}\u{182D}\u{1836}\u{1821}", // egye (fem G + Y cluster)
            "\u{1821}\u{182D}\u{1837}\u{1821}", // egre (fem G + R cluster)
            "\u{1821}\u{182D}\u{1838}\u{1821}", // egwe (fem G + W cluster)
            "\u{1820}\u{1830}\u{182D}\u{180E}\u{1820}", // asg-a (post-consonantal G + MVS + a)
            "\u{1830}\u{182D}\u{180E}\u{1820}", // sg-a (init S + G + MVS + a; Baiti G.finavar2)
            "\u{1833}\u{182D}\u{180E}\u{1820}", // dg-a (init D + G + MVS + a; Baiti G.finavar2)
            "\u{1835}\u{180E}\u{1820}",         // j-a (initial J + MVS + a)
            "\u{1830}\u{1822}\u{1828}\u{180E}\u{1820}", // sin-a (N.fina.mvs + mvs + Aa.isol)
            "\u{182A}\u{1820}\u{1822}\u{1828}\u{180E}\u{1820}", // bain-a
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{202F}\u{1822}", // monggol-i
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{202F}\u{1822}\u{180B}", // monggol-i(FVS1)
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{202F}\u{1824}",         // monggol-u
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{202F}\u{1824}\u{1828}", // monggol-un
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{1826}\u{1828}",                         // ger-uen
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{202F}\u{1822}\u{1828}", // monggol-in
            "\u{1820}\u{182C}\u{1820}\u{202F}\u{1836}\u{1822}\u{1828}",                 // aqa-yin
            "\u{1821}\u{182C}\u{1821}\u{202F}\u{1836}\u{1822}\u{1828}",                 // eke-yin
            "\u{1824}\u{182F}\u{1824}\u{1830}\u{202F}\u{1832}\u{1824}",                 // ulus-tu
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{1832}\u{1826}",                         // ger-tue
            "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{202F}\u{1833}\u{1824}", // monggol-du
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{1833}\u{1826}",                         // ger-due
            "\u{182D}\u{1820}\u{1836}\u{1820}\u{1837}\u{202F}\u{1820}\u{1834}\u{1820}", // gayar-aca
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{1821}\u{1834}\u{1821}",                 // ger-ece
            "\u{182D}\u{1820}\u{1837}\u{202F}\u{1820}", // gar-a (NNBSP dative-locative -a)
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{1821}", // ger-e (NNBSP dative-locative -e)
            "\u{182D}\u{1820}\u{1837}\u{202F}\u{182A}\u{1820}\u{1837}", // gar-bar
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{182A}\u{1821}\u{1837}", // ger-ber
            "\u{182D}\u{1820}\u{1837}\u{202F}\u{1822}\u{1836}\u{1820}\u{1837}", // gar-iyar
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{1822}\u{1836}\u{1821}\u{1837}", // ger-iyer
            "\u{182D}\u{1820}\u{1837}\u{202F}\u{182F}\u{1824}\u{182D}\u{180E}\u{1820}", // gar-lug-a
            "\u{182D}\u{1821}\u{1837}\u{202F}\u{182F}\u{1826}\u{182D}\u{180E}\u{1821}", // ger-lueg-e
            "\u{1821}\u{1828}\u{1821}",                                                 // ene
            "\u{1821}\u{1828}\u{1833}\u{1821}", // ende (e + pre-consonantal n + de)
            "\u{1831}\u{1822}\u{182F}",         // shil (sh + i + l)
            "\u{1824}\u{1824}",                 // uu (question particle)
            "\u{1826}\u{1826}",                 // ueue (question particle)
            "\u{182A}\u{1826}\u{1826}",         // bueue (prohibitive particle)
            "\u{180A}",                         // nirugu isol
            "\u{180A}\u{1820}",                 // nirugu init
            "\u{1830}\u{180A}\u{1820}",         // nirugu medi
            "\u{1830}\u{180A}",                 // nirugu fina
            "\u{1830}\u{180A}\u{180B}",         // nirugu fina_ex
            "\u{182A}\u{200C}\u{1820}",         // zwnj
            "\u{1820}\u{182D}\u{200D}\u{1820}", // ag<ZWJ>a (Noto 1.x u182D.medNV)
            "\u{182D}\u{1837}\u{1821}",         // gre (Noto 1.x u182D.iniFem)
            "\u{1821}\u{182E}\u{182D}",         // emg (post-consonantal fem final GA)
            "\u{1830}\u{1821}\u{182D}\u{1822}", // segi (word-final GA+I)
            "\u{1820}\u{182E}\u{182E}\u{1820}", // amma (MM consonant ligature)
            "\u{1820}\u{182E}\u{182F}\u{1820}", // amla (ML consonant ligature)
            "\u{1820}\u{182F}\u{182F}\u{1820}", // alla (LL consonant ligature)
            "\u{1821}\u{182D}\u{182F}\u{1821}", // egle (GL consonant ligature)
            "\u{182A}\u{200D}",                 // trailing zwj
            "\u{200D}\u{1824}\u{1828}",         // leading zwj
        ]
        .into_iter()
        .map(str::to_owned),
    );

    // 2b. Natural FVS-free consonant-cluster contexts (`NG`, bowed `B/P/H/G/F/K2/K`, and `M/L`
    //     followed by Hudum consonants) for fonts with consonant-cluster `rlig` ligatures (e.g. Delehi).
    let cluster_leads = [
        '\u{1829}', '\u{182A}', '\u{182B}', '\u{182C}', '\u{182D}', '\u{182E}', '\u{182F}',
        '\u{1839}', '\u{183A}', '\u{183B}',
    ];
    for c1 in cluster_leads {
        for cp2 in 0x1828u32..=0x1842u32 {
            let Some(c2) = char::from_u32(cp2) else {
                continue;
            };
            if c1 != '\u{1829}' {
                probes.push(format!("{c1}{c2}\u{1820}")); // initial masc cluster (e.g. bra)
                probes.push(format!("{c1}{c2}\u{1821}")); // initial fem cluster (e.g. gse, gre)
            }
            probes.push(format!("\u{1820}{c1}{c2}\u{1820}")); // medial masc cluster (e.g. abda, abga, angsa)
            probes.push(format!("\u{1821}{c1}{c2}\u{1821}")); // medial fem cluster (e.g. egde, egci, emle)
            if matches!(c2, '\u{182C}' | '\u{182D}') {
                probes.push(format!("\u{1820}{c1}{c2}\u{180E}\u{1820}")); // pre-MVS cluster (e.g. angq-a, abg-a)
            }
        }
    }

    // 3. Bowed consonants (`B`, `P`, `H`, `G`, `F`, `K2`, `K`, plus FVS variants) + vowels & `M`/`L`/`NG`/`LH`.
    // 3. 弯头辅音（B/P/H/G/F/K2/K 及其 FVS 变体）与元音及 M/L/NG/LH 的合字探针。
    let bowed = [
        "\u{182A}",
        "\u{182B}",
        "\u{182C}",
        "\u{182C}\u{180B}",
        "\u{182C}\u{180C}",
        "\u{182D}",
        "\u{182D}\u{180B}",
        "\u{182D}\u{180C}",
        "\u{1839}",
        "\u{183A}",
        "\u{183B}",
    ];
    let followers = [
        "\u{1820}",
        "\u{1821}",
        "\u{1822}",
        "\u{1823}",
        "\u{1824}",
        "\u{1825}",
        "\u{1825}\u{180B}",
        "\u{1825}\u{180C}",
        "\u{1825}\u{180D}",
        "\u{1826}",
        "\u{1826}\u{180B}",
        "\u{1826}\u{180C}",
        "\u{1826}\u{180D}",
        "\u{1826}\u{1822}",
        "\u{1826}\u{1826}",
        "\u{1827}",
        "\u{182E}",
        "\u{182F}",
        "\u{1829}",
        "\u{1840}",
    ];
    for b in bowed {
        for v in followers {
            probes.push(format!("{b}{v}")); // isol / 孤立
            probes.push(format!("{b}{v}\u{182F}")); // init / 词首
            probes.push(format!("\u{1830}{b}{v}\u{182F}")); // medi post-consonantal / 辅音后词中
            probes.push(format!("\u{1830}\u{1820}{b}{v}\u{182F}")); // medi masc 2nd syllable / 阳性非首音节词中
            probes.push(format!("\u{1830}\u{1821}{b}{v}\u{182F}")); // medi fem post-vocalic / 阴性非首音节词中
            probes.push(format!("\u{1830}\u{1820}{b}{v}")); // fina masc / 阳性词尾
            probes.push(format!("\u{1830}\u{1821}{b}{v}")); // fina fem / 阴性词尾
        }
    }

    // 4. FVS1..FVS4 variants in isolated, initial, medial, and final positions.
    // 4. FVS1..FVS4 自由变体选择符在孤立、词首、词中、词尾位置的显式探针。
    for &ch in &hudum_letters {
        for &fvs in &['\u{180B}', '\u{180C}', '\u{180D}', '\u{180F}'] {
            probes.push(format!("{ch}{fvs}"));
            probes.push(format!("{ch}{fvs}\u{1820}\u{182F}"));
            probes.push(format!("{ch}{fvs}\u{1821}\u{182F}"));
            probes.push(format!("\u{1830}\u{1820}{ch}{fvs}\u{1820}\u{182F}"));
            probes.push(format!("\u{1830}\u{1821}{ch}{fvs}\u{1821}\u{182F}"));
            probes.push(format!("\u{1830}\u{1820}{ch}{fvs}"));
            probes.push(format!("\u{1830}\u{1821}{ch}{fvs}"));
        }
    }

    probes.extend(
        [
            "\u{182E}\u{1820}\u{180B}", // ma+FVS1 (Noto 1.x u182E_1820_1.finV1)
            "\u{182C}\u{180B}\u{1820}\u{180B}", // q(FVS1)a(FVS1) (Noto 1.x u182Cv1_1820_1.finV1)
            "\u{1830}\u{1821}\u{182D}\u{180B}\u{1822}", // seg(FVS1)i (Noto 1.x u182D_1822.finV1)
            "\u{1820}\u{1829}\u{1828}\u{180B}\u{1820}", // a + NG + N(FVS1) + a (Baiti NG+N ligature)
            "\u{1820}\u{1829}\u{182C}\u{180B}", // a + NG + Q(FVS1) (Baiti NG+Q fina ligature)
            "\u{1820}\u{1829}\u{182C}\u{180C}\u{1820}", // a + NG + Q(FVS2) + a (Baiti NG+Q medi ligature)
            "\u{1820}\u{1829}\u{182D}\u{180C}\u{1820}", // a + NG + G(FVS2) + a (Baiti NG+G ligature)
            "\u{1820}\u{182D}\u{180C}\u{182A}\u{1820}", // a + G(FVS2) + B + a (Baiti G.medivar2 pre-bowed)
            "\u{1821}\u{182D}\u{180D}\u{182F}\u{1821}", // e + G(FVS3) + L + e (Baiti fem G+L ligature)
        ]
        .into_iter()
        .map(str::to_owned),
    );

    probes
}

/// Audit every glyph (`0 .. num_glyphs - 1`) of a font against `profile`, partitioning 100% of GIDs
/// into 4 mutually-exclusive buckets (`mapped_hudum`, `unmapped_hudum`, `pua_only`, `excluded_other`).
///
/// 对字体的全部字形（`0 .. num_glyphs - 1`）执行 100% 完整对账审计，按互斥四分类归入
/// `mapped_hudum`（已映射胡都木）、`unmapped_hudum`（未映射胡都木候选）、`pua_only`（纯私用区）、`excluded_other`（其他非胡都木）。
pub fn audit_font_gids(
    font_bytes: &[u8],
    face_index: u32,
    profile: &FontProfile,
) -> Result<FontGidAuditReport, Error> {
    let font = Font::new(font_bytes.to_vec(), face_index).ok_or_else(|| {
        Error::InvalidFont(
            "failed to parse font for GID audit / 无法解析字体以执行全字形审计".to_owned(),
        )
    })?;
    let font_ref = FontRef::from_index(font_bytes, face_index)
        .map_err(|e| Error::InvalidFont(format!("FontRef error: {e}")))?;

    let font_name = extract_font_identity_name(&font);
    let num_glyphs = font.num_glyphs() as usize;

    let mut gid_to_name: HashMap<u16, String> = HashMap::new();
    let mut name_to_gids: HashMap<String, Vec<u16>> = HashMap::new();
    for (gid, gname) in font.glyph_names() {
        if !gname.is_synthesized() {
            if let Ok(id16) = u16::try_from(gid.to_u32()) {
                let s = gname.as_str().to_owned();
                gid_to_name.insert(id16, s.clone());
                name_to_gids.entry(s).or_default().push(id16);
            }
        }
    }

    let charmap = font.charmap();
    let mut gid_to_cps: HashMap<u16, Vec<u32>> = HashMap::new();
    for (cp, gid) in charmap.iter_unicodes() {
        if let Ok(id16) = u16::try_from(gid.to_u32()) {
            if id16 != 0 {
                gid_to_cps.entry(id16).or_default().push(cp);
            }
        }
    }
    for cps in gid_to_cps.values_mut() {
        cps.sort_unstable();
        cps.dedup();
    }

    let hudum_gsub_closure = if profile.encoding_class == EncodingClass::Unicode {
        compute_hudum_gsub_closure(&font_ref, &gid_to_cps)
    } else {
        HashSet::new()
    };

    let mut gid_has_pua_cp = vec![false; num_glyphs];
    let mut gid_has_non_pua_cp = vec![false; num_glyphs];
    if profile.encoding_class == EncodingClass::Pua {
        for (&gid, cps) in &gid_to_cps {
            let g = gid as usize;
            if g > 0 && g < num_glyphs {
                for &cp in cps {
                    if (0xE000..=0xF8FF).contains(&cp) {
                        gid_has_pua_cp[g] = true;
                    } else {
                        gid_has_non_pua_cp[g] = true;
                    }
                }
            }
        }
    }

    #[derive(Clone)]
    struct BoundRuleInfo {
        kind: RuleKind,
        forms: Option<PositionalForms>,
        control: String,
        probes: Vec<ShapingProbe>,
        review: bool,
        note: String,
    }

    let language = Language::new(&profile.language);
    let shaper_font = ShaperFont::new(&font);
    let mut bound_by_gid: HashMap<u16, BoundRuleInfo> = HashMap::new();

    let mut bind_rule = |spec: &GlyphRuleSpec, is_override: bool| -> Result<(), Error> {
        let mut matched_gids: Vec<u16> = Vec::new();
        let mut from_probe = false;

        if profile.encoding_class == EncodingClass::Pua {
            let mut has_pua_spec_cp = false;
            for cp_s in &spec.codepoints {
                let cp = crate::profile::parse_codepoint_str(cp_s)?;
                if (0xE000..=0xF8FF).contains(&cp) {
                    has_pua_spec_cp = true;
                    if let Some(gid) = charmap.map_unicode(cp) {
                        if let Ok(id16) = u16::try_from(gid.to_u32()) {
                            if (id16 as usize) < num_glyphs && id16 != 0 {
                                matched_gids.push(id16);
                            }
                        }
                    }
                }
            }
            if matched_gids.is_empty() && !has_pua_spec_cp {
                for gname in &spec.glyph_names {
                    if let Some(gids) = name_to_gids.get(gname) {
                        for &gid in gids {
                            let g = gid as usize;
                            if is_override || gid_has_pua_cp[g] || !gid_has_non_pua_cp[g] {
                                matched_gids.push(gid);
                            }
                        }
                    }
                }
            }
        } else {
            for gname in &spec.glyph_names {
                if let Some(gids) = name_to_gids.get(gname) {
                    matched_gids.extend(gids.iter().copied());
                }
            }
            if matched_gids.is_empty() {
                for cp_s in &spec.codepoints {
                    let cp = crate::profile::parse_codepoint_str(cp_s)?;
                    if let Some(gid) = charmap.map_unicode(cp) {
                        if let Ok(id16) = u16::try_from(gid.to_u32()) {
                            if (id16 as usize) < num_glyphs && id16 != 0 {
                                matched_gids.push(id16);
                            }
                        }
                    }
                }
            }
        }
        if matched_gids.is_empty() && profile.encoding_class != EncodingClass::Pua {
            from_probe = true;
            for p in &spec.probes {
                if let Some(gid) =
                    crate::profile::run_single_probe(&font, &shaper_font, language.as_ref(), p)
                {
                    if (gid as usize) < num_glyphs && gid != 0 {
                        matched_gids.push(gid);
                    }
                }
            }
        }
        if matched_gids.is_empty()
            && spec.glyph_names.is_empty()
            && spec.codepoints.is_empty()
            && spec.probes.is_empty()
        {
            if let Some(gid) = spec.gid {
                let g = gid as usize;
                if g < num_glyphs
                    && gid != 0
                    && (profile.encoding_class != EncodingClass::Pua
                        || is_override
                        || gid_has_pua_cp[g]
                        || !gid_has_non_pua_cp[g])
                {
                    matched_gids.push(gid);
                }
            }
        }

        matched_gids.sort_unstable();
        matched_gids.dedup();
        let multi_gid_rule = matched_gids.len() > 1;

        for gid in matched_gids {
            if from_probe && !is_override && bound_by_gid.contains_key(&gid) {
                continue;
            }
            let effective_kind = if spec.kind == RuleKind::VisibleFvs
                && !glyph_has_ink(&font, GlyphId::new(u32::from(gid)))
            {
                RuleKind::Silent
            } else {
                spec.kind.clone()
            };

            // Isolate probes that specifically produce `gid` when expanding a multi-GID rule.
            let specific_probes = if multi_gid_rule && !spec.probes.is_empty() {
                spec.probes
                    .iter()
                    .filter(|p| {
                        crate::profile::run_single_probe(&font, &shaper_font, language.as_ref(), p)
                            == Some(gid)
                    })
                    .cloned()
                    .collect()
            } else {
                spec.probes.clone()
            };

            bound_by_gid.insert(
                gid,
                BoundRuleInfo {
                    kind: effective_kind,
                    forms: spec.forms.clone(),
                    control: spec.control.clone(),
                    probes: specific_probes,
                    review: spec.review,
                    note: spec.note.clone(),
                },
            );
        }
        Ok(())
    };

    for rule in &profile.rules {
        bind_rule(rule, false)?;
    }
    let font_ident = font_name.to_ascii_lowercase();
    for ov in &profile.overrides {
        if font_ident.contains(&ov.font_name_contains.to_ascii_lowercase()) {
            for rule in &ov.rules {
                bind_rule(rule, true)?;
            }
        }
    }

    let mut entries = Vec::with_capacity(num_glyphs);
    let mut mapped_hudum_count = 0usize;
    let mut review_mapped_count = 0usize;
    let mut unmapped_hudum_count = 0usize;
    let mut pua_only_count = 0usize;
    let mut excluded_other_count = 0usize;

    for gid_usize in 0..num_glyphs {
        let gid = u16::try_from(gid_usize).unwrap_or(u16::MAX);
        let has_ink = gid_usize != 0 && glyph_has_ink(&font, GlyphId::new(gid_usize as u32));
        let in_gsub = hudum_gsub_closure.contains(&gid);
        let glyph_name = gid_to_name.get(&gid).cloned();
        let rule_glyph_names = if profile.encoding_class == EncodingClass::Pua {
            Vec::new()
        } else {
            glyph_name
                .as_deref()
                .map(build_portable_glyph_names)
                .unwrap_or_default()
        };
        let cps = gid_to_cps.get(&gid).cloned().unwrap_or_default();
        let cmap_codepoints: Vec<String> = cps.iter().map(|c| format!("U+{c:04X}")).collect();

        if gid_usize == 0 {
            excluded_other_count += 1;
            entries.push(GidAuditEntry {
                gid,
                bucket: GidBucket::ExcludedOther,
                glyph_name,
                rule_glyph_names,
                cmap_codepoints,
                has_ink,
                in_hudum_gsub_closure: false,
                kind: None,
                forms: None,
                control: String::new(),
                probes: Vec::new(),
                review: false,
                note: ".notdef (GID #0) / 缺字占位符".to_owned(),
            });
            continue;
        }

        if let Some(bound) = bound_by_gid.remove(&gid) {
            mapped_hudum_count += 1;
            if bound.review {
                review_mapped_count += 1;
            }
            entries.push(GidAuditEntry {
                gid,
                bucket: GidBucket::MappedHudum,
                glyph_name,
                rule_glyph_names,
                cmap_codepoints,
                has_ink,
                in_hudum_gsub_closure: in_gsub,
                kind: Some(bound.kind),
                forms: bound.forms,
                control: bound.control,
                probes: bound.probes,
                review: bound.review,
                note: bound.note,
            });
            continue;
        }

        if profile.encoding_class == EncodingClass::Pua {
            if cps.iter().any(|&c| (0xE000..=0xF8FF).contains(&c)) {
                unmapped_hudum_count += 1;
                entries.push(GidAuditEntry {
                    gid,
                    bucket: GidBucket::UnmappedHudum,
                    glyph_name,
                    rule_glyph_names,
                    cmap_codepoints,
                    has_ink,
                    in_hudum_gsub_closure: false,
                    kind: None,
                    forms: None,
                    control: String::new(),
                    probes: Vec::new(),
                    review: true,
                    note: "Unmapped PUA glyph: mapped in PUA cmap (U+E000..U+F8FF) without a profile rule — assign 4-slot units, control, or passthrough! / 未映射私用区字形：请核对轮廓并填写四槽位单元、控制符或标点透传！".to_owned(),
                });
            } else {
                excluded_other_count += 1;
                entries.push(GidAuditEntry {
                    gid,
                    bucket: GidBucket::ExcludedOther,
                    glyph_name,
                    rule_glyph_names,
                    cmap_codepoints,
                    has_ink,
                    in_hudum_gsub_closure: false,
                    kind: None,
                    forms: None,
                    control: String::new(),
                    probes: Vec::new(),
                    review: false,
                    note: "Excluded: Non-PUA glyph (ASCII / Unicode / helper, outside PUA profile scope) / 非私用区字形（ASCII / 标准 Unicode / 辅助字形，不在 PUA 配置范围内）".to_owned(),
                });
            }
            continue;
        }

        let has_hudum_cmap = cps.iter().any(|&c| is_hudum_unicode_cp(c));
        let has_hudum_name = glyph_name.as_deref().is_some_and(is_pure_hudum_glyph_name);

        if profile.encoding_class == EncodingClass::Unicode
            && (has_hudum_cmap || in_gsub || has_hudum_name)
        {
            unmapped_hudum_count += 1;
            let reason = if cps.iter().any(|&c| (0x1820..=0x1842).contains(&c)) {
                "Unmapped Hudum: nominal base cmap glyph (normally substituted by GSUB isol/init/medi/fina) / 胡都木基础码位默认字形（正常由 GSUB 替换；若需兜底可填四槽位单元）"
            } else if in_gsub {
                "Unmapped Hudum: GSUB-reachable from pure Hudum inputs (missed by probe corpus — assign 4-slot units, control, or silent!) / 胡都木 GSUB 可达变体（探针未命中，请核对轮廓并填写四槽位单元！）"
            } else {
                "Unmapped Hudum: Hudum glyph name but unreferenced in GSUB closure (orphan/unused variant?) / 胡都木命名但未在 GSUB 闭包中引用（疑似冗余字形）"
            };
            entries.push(GidAuditEntry {
                gid,
                bucket: GidBucket::UnmappedHudum,
                glyph_name,
                rule_glyph_names,
                cmap_codepoints,
                has_ink,
                in_hudum_gsub_closure: in_gsub,
                kind: None,
                forms: None,
                control: String::new(),
                probes: Vec::new(),
                review: true,
                note: reason.to_owned(),
            });
            continue;
        }

        if profile.encoding_class == EncodingClass::Unicode
            && !cps.is_empty()
            && cps.iter().all(|&c| (0xE000..=0xF8FF).contains(&c))
        {
            pua_only_count += 1;
            entries.push(GidAuditEntry {
                gid,
                bucket: GidBucket::PuaOnly,
                glyph_name,
                rule_glyph_names,
                cmap_codepoints,
                has_ink,
                in_hudum_gsub_closure: false,
                kind: None,
                forms: None,
                control: String::new(),
                probes: Vec::new(),
                review: false,
                note: "PUA-only glyph (handled by builtin menk-pua or standalone PUA profile) / 纯私用区字形（由内置 menk-pua 或独立 PUA 配置处理）".to_owned(),
            });
            continue;
        }

        excluded_other_count += 1;
        let name_cps = glyph_name
            .as_deref()
            .map(extract_18xx_codepoints_from_name)
            .unwrap_or_default();
        let is_ext_mong = cps
            .iter()
            .chain(name_cps.iter())
            .any(|&c| (0x1843..=0x18AA).contains(&c) || c == 0x1807)
            || glyph_name
                .as_deref()
                .is_some_and(|n| n.to_ascii_uppercase().contains("LVS"));
        let is_mong_punct_digit = cps
            .iter()
            .chain(name_cps.iter())
            .any(|&c| (0x1800..=0x1809).contains(&c) || (0x1810..=0x1819).contains(&c));

        let other_note = if is_ext_mong {
            "Excluded: Extended Mongolian (Todo/Sibe/Manchu/AliGali) / 托忒/锡伯/满/阿礼嘎礼扩展字形"
        } else if is_mong_punct_digit {
            "Excluded: Mongolian punctuation or digit (passthrough) / 蒙古文标点或数字（原样透传）"
        } else {
            "Excluded: Non-Hudum punctuation / Latin / CJK / helper / 非胡都木符号、外文或底层组件"
        };

        entries.push(GidAuditEntry {
            gid,
            bucket: GidBucket::ExcludedOther,
            glyph_name,
            rule_glyph_names,
            cmap_codepoints,
            has_ink,
            in_hudum_gsub_closure: false,
            kind: None,
            forms: None,
            control: String::new(),
            probes: Vec::new(),
            review: false,
            note: other_note.to_owned(),
        });
    }

    debug_assert_eq!(
        mapped_hudum_count + unmapped_hudum_count + pua_only_count + excluded_other_count,
        num_glyphs
    );

    Ok(FontGidAuditReport {
        font_name,
        encoding_class: profile.encoding_class,
        num_glyphs,
        mapped_hudum_count,
        review_mapped_count,
        unmapped_hudum_count,
        pua_only_count,
        excluded_other_count,
        entries,
    })
}

// ============================================================================
// Local Offline Interactive HTML/SVG Calibration Page Generator
// 本地离线交互式 HTML/SVG 字形轮廓标定工作台生成器（绝不提交至公开仓库）
// ============================================================================

struct FlipYSvgPen {
    path: String,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

impl FlipYSvgPen {
    fn new() -> Self {
        Self {
            path: String::new(),
            min_x: f32::INFINITY,
            min_y: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            max_y: f32::NEG_INFINITY,
        }
    }

    fn record(&mut self, sx: f32, sy: f32) {
        self.min_x = self.min_x.min(sx);
        self.min_y = self.min_y.min(sy);
        self.max_x = self.max_x.max(sx);
        self.max_y = self.max_y.max(sy);
    }
}

impl OutlinePen for FlipYSvgPen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (sx, sy) = (x, -y);
        self.record(sx, sy);
        let _ = write!(self.path, "M{sx:.0} {sy:.0}");
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (sx, sy) = (x, -y);
        self.record(sx, sy);
        let _ = write!(self.path, "L{sx:.0} {sy:.0}");
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (scx, scy, sx, sy) = (cx0, -cy0, x, -y);
        self.record(scx, scy);
        self.record(sx, sy);
        let _ = write!(self.path, "Q{scx:.0} {scy:.0} {sx:.0} {sy:.0}");
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (scx0, scy0, scx1, scy1, sx, sy) = (cx0, -cy0, cx1, -cy1, x, -y);
        self.record(scx0, scy0);
        self.record(scx1, scy1);
        self.record(sx, sy);
        let _ = write!(
            self.path,
            "C{scx0:.0} {scy0:.0} {scx1:.0} {scy1:.0} {sx:.0} {sy:.0}"
        );
    }

    fn close(&mut self) {
        self.path.push('Z');
    }
}

fn extract_glyph_svg(
    font_ref: &FontRef<'_>,
    upem: u16,
    gid: GlyphId,
) -> Option<(String, [i32; 4])> {
    let mut pen = FlipYSvgPen::new();
    if let Ok(tables) = OutlineTables::new(font_ref) {
        let mut outline = Outline::<Unscaled>::new();
        if let Ok(loaded) = outline.load(&tables, gid) {
            let _ = loaded.to_path(PathContourStart::ScanBackward, &mut pen);
        }
    } else if let Some(cff_data) = font_ref
        .data_for_tag(Tag::new(b"CFF2"))
        .or_else(|| font_ref.data_for_tag(Tag::new(b"CFF ")))
    {
        if let Ok(cff) = CffFontRef::new(cff_data.as_ref(), 0, Some(i32::from(upem))) {
            let sub_idx = cff.subfont_index(gid).unwrap_or(0);
            if let Ok(subfont) = cff.subfont(sub_idx, &[]) {
                let _ = cff.draw(&subfont, gid, &[], None, &mut pen);
            }
        }
    }

    if pen.path.is_empty() || !pen.min_x.is_finite() {
        return None;
    }
    let pad = f32::from(upem) * 0.08;
    let bx = (pen.min_x - pad).floor() as i32;
    let by = (pen.min_y - pad).floor() as i32;
    let bw = ((pen.max_x - pen.min_x).max(1.0) + pad * 2.0).ceil() as i32;
    let bh = ((pen.max_y - pen.min_y).max(1.0) + pad * 2.0).ceil() as i32;
    Some((pen.path, [bx, by, bw, bh]))
}

/// Serialize a value to JSON safely for embedding inside an HTML `<script>` block
/// (preventing `</script>` or `<!--` breakout from untrusted font metadata strings).
fn safe_script_json<T: Serialize>(value: &T) -> Result<String, Error> {
    let raw = serde_json::to_string(value)?;
    Ok(raw.replace("</", "<\\/").replace("<!--", "<\\!--"))
}

/// Deterministic 64-bit FNV-1a hex fingerprint of `(font_bytes, face_index)` so `localStorage`
/// calibration drafts are scoped to the exact font binary and never misapply GID-indexed edits
/// when regenerating the same `profile.id` from a different font file.
fn font_bytes_fingerprint(font_bytes: &[u8], face_index: u32) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &face_index.to_le_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for &b in font_bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Render a local offline interactive HTML/SVG calibration page for human verification and editing
/// of a [`FontProfile`], featuring strict per-GID ascending cards and 100% full-font GID accounting.
///
/// **Copyright Notice**: Because this HTML embeds vector glyph previews extracted from `font_bytes`,
/// save it only to a gitignored local scratch path (such as `var/calibration/`). Never commit it!
///
/// 生成按 `GID` 严格升序排列且覆盖 100% 全量字形对账的本地离线 HTML/SVG 可视化人工标定工作台。
/// **版权提示**：该网页包含从本地字体提取的矢量预览路径，请仅保存在被 `.gitignore` 忽略的本地目录（如 `var/calibration/`），切勿提交至公开仓库！
pub fn render_calibration_html(
    font_bytes: &[u8],
    face_index: u32,
    profile: &FontProfile,
) -> Result<String, Error> {
    render_calibration_html_with_options(font_bytes, face_index, profile, None, None)
}

fn render_calibration_html_with_options(
    font_bytes: &[u8],
    face_index: u32,
    profile: &FontProfile,
    save_token: Option<&str>,
    csp_nonce: Option<&str>,
) -> Result<String, Error> {
    let font = Font::new(font_bytes.to_vec(), face_index).ok_or_else(|| {
        Error::InvalidFont(
            "failed to parse font for HTML calibration / 无法解析字体以生成标定页".to_owned(),
        )
    })?;
    let font_ref = FontRef::from_index(font_bytes, face_index)
        .map_err(|e| Error::InvalidFont(format!("FontRef error: {e}")))?;

    let upem = font.units_per_em();
    let audit = audit_font_gids(font_bytes, face_index, profile)?;

    #[derive(Serialize)]
    struct ProfileMeta<'a> {
        schema: &'a str,
        id: &'a str,
        description: &'a str,
        encoding_class: EncodingClass,
        language: &'a str,
        overrides: &'a [crate::profile::FontOverrideSpec],
        font_fingerprint: String,
    }

    #[derive(Serialize)]
    struct HtmlGidCard {
        gid: u16,
        bucket: GidBucket,
        #[serde(skip_serializing_if = "Option::is_none")]
        gname: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        rnames: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        cps: Vec<String>,
        gsub: bool,
        kind: String,
        forms: PositionalForms,
        #[serde(skip_serializing_if = "String::is_empty")]
        control: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        probes: Vec<ShapingProbe>,
        review: bool,
        #[serde(skip_serializing_if = "String::is_empty")]
        note: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        svg: String,
        bbox: [i32; 4],
    }

    let mut cards = Vec::with_capacity(audit.entries.len());
    for entry in &audit.entries {
        let (svg, bbox) = if entry.has_ink {
            extract_glyph_svg(&font_ref, upem, GlyphId::new(u32::from(entry.gid)))
                .unwrap_or_else(|| (String::new(), [0, 0, 100, 100]))
        } else {
            (String::new(), [0, 0, 100, 100])
        };

        let kind_str = match &entry.kind {
            Some(RuleKind::Units) => "units",
            Some(RuleKind::Control) => "control",
            Some(RuleKind::Silent) => "silent",
            Some(RuleKind::Passthrough) => "passthrough",
            Some(RuleKind::VisibleFvs) => "visible_fvs",
            Some(RuleKind::NotDef) => "not_def",
            None => "ignore",
        }
        .to_owned();

        cards.push(HtmlGidCard {
            gid: entry.gid,
            bucket: entry.bucket,
            gname: entry.glyph_name.clone(),
            rnames: entry.rule_glyph_names.clone(),
            cps: entry.cmap_codepoints.clone(),
            gsub: entry.in_hudum_gsub_closure,
            kind: kind_str,
            forms: entry.forms.clone().unwrap_or_default(),
            control: entry.control.clone(),
            probes: entry.probes.clone(),
            review: entry.review,
            note: entry.note.clone(),
            svg,
            bbox,
        });
    }

    let meta = ProfileMeta {
        schema: &profile.schema,
        id: &profile.id,
        description: &profile.description,
        encoding_class: profile.encoding_class,
        language: &profile.language,
        overrides: &profile.overrides,
        font_fingerprint: font_bytes_fingerprint(font_bytes, face_index),
    };

    let meta_json = safe_script_json(&meta)?;
    let cards_json = safe_script_json(&cards)?;
    let escaped_font_name = html_escape(&audit.font_name);
    let escaped_profile_id = html_escape(&profile.id);
    let total_gids = audit.num_glyphs;
    let save_token_meta = match save_token {
        Some(tok) => format!(
            "\n<meta name=\"m-save-token\" content=\"{}\">",
            html_escape(tok)
        ),
        None => String::new(),
    };
    let nonce_attr = match csp_nonce {
        Some(n) => format!(" nonce=\"{}\"", html_escape(n)),
        None => String::new(),
    };
    let filter_options_html = if profile.encoding_class == EncodingClass::Pua {
        format!(
            "      <option value=\"hudum_all\" selected>All Hudum PUA (Letters + Controls + 🚨 Unmapped) / 全部胡都木私用区</option>\n\
                   <option value=\"review_unmapped\">Needs Review + 🚨 Unmapped PUA / 仅看需复核与未映射</option>\n\
                   <option value=\"unmapped_only\">🚨 Unmapped PUA Only / 仅看未映射私用区</option>\n\
                   <option value=\"mapped_only\">Mapped Hudum PUA Only / 仅看已映射胡都木私用区</option>\n\
                   <option value=\"pua_punct\">PUA Punctuation &amp; Symbols / 私用区标点·数字·空白</option>\n\
                   <option value=\"pua_ext\">Todo / Sibe / Manchu / Ali Gali PUA / 托忒·锡伯·满·阿礼嘎礼私用区</option>\n\
                   <option value=\"excluded_other\">Non-PUA / ASCII / Helpers / 非私用区辅助字形</option>\n\
                   <option value=\"all_gids\">All {total_gids} GIDs (0 .. N-1) / 全字体总表</option>"
        )
    } else {
        format!(
            "      <option value=\"hudum_all\" selected>All Hudum (Mapped + 🚨 Unmapped) / 全部胡都木字形</option>\n\
                   <option value=\"review_unmapped\">Needs Review + 🚨 Unmapped Only / 仅看需复核与未映射</option>\n\
                   <option value=\"unmapped_only\">🚨 Unmapped Hudum Only / 仅看未映射胡都木候选</option>\n\
                   <option value=\"mapped_only\">Mapped Hudum Only / 仅看已映射胡都木</option>\n\
                   <option value=\"pua_only\">PUA-Only (Deferred to menk-pua) / 仅看纯私用区字形</option>\n\
                   <option value=\"excluded_other\">Excluded / Non-Hudum / 其他非胡都木字形</option>\n\
                   <option value=\"all_gids\">All {total_gids} GIDs (0 .. N-1) / 全字体总表</option>"
        )
    };

    // TODO(security): Standalone offline local calibration HTML (`file://`) embeds an inline `<script>`
    // so it operates with zero network dependencies; when served over `http://127.0.0.1` via `--serve`,
    // `csp_nonce` locks both `<style>` and `<script>` via strict `Content-Security-Policy` nonces.
    // All untrusted font strings are script-safe JSON-escaped (`<\/`) and rendered strictly via DOM
    // `textContent` / `createElementNS` (zero `innerHTML`, zero `alert()`/`confirm()`/`prompt()`).
    Ok(format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">{save_token_meta}
<title>Mongol Font Profile Calibration / 蒙古文字体全字形标定台 — {escaped_profile_id}</title>
<style{nonce_attr}>
  :root {{
    --m-bg: #0f172a;
    --m-panel: #1e293b;
    --m-card: #1e293b;
    --m-input: #0b1120;
    --m-border: #334155;
    --m-text: #f8fafc;
    --m-muted: #94a3b8;
    --m-accent: #38bdf8;
    --m-warn: #f59e0b;
    --m-danger: #f87171;
    --m-ok: #34d399;
    --m-pua: #a78bfa;
    --m-svg-bg: #020617;
    --m-svg-fill: #f1f5f9;
  }}
  @media (prefers-color-scheme: light) {{
    :root {{
      --m-bg: #f8fafc;
      --m-panel: #ffffff;
      --m-card: #ffffff;
      --m-input: #f1f5f9;
      --m-border: #cbd5e1;
      --m-text: #0f172a;
      --m-muted: #475569;
      --m-accent: #0284c7;
      --m-warn: #d97706;
      --m-danger: #dc2626;
      --m-ok: #059669;
      --m-pua: #7c3aed;
      --m-svg-bg: #f1f5f9;
      --m-svg-fill: #0f172a;
    }}
  }}
  * {{ box-sizing: border-box; }}
  .m-hidden {{ display: none !important; }}
  body {{
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
    background: var(--m-bg);
    color: var(--m-text);
    padding: 14px 20px 36px;
    line-height: 1.45;
  }}
  header {{
    background: var(--m-panel);
    border: 1px solid var(--m-border);
    border-radius: 10px;
    padding: 14px 18px;
    margin-bottom: 10px;
  }}
  .m-sticky-bar {{
    position: sticky;
    top: 0;
    z-index: 40;
    background: var(--m-panel);
    border: 1px solid var(--m-border);
    border-radius: 10px;
    padding: 10px 14px;
    margin-bottom: 14px;
    box-shadow: 0 4px 14px rgba(2, 6, 23, 0.28);
  }}
  .m-title-row {{
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }}
  .m-brand-icon {{
    width: 20px;
    height: 20px;
    fill: var(--m-accent);
    flex-shrink: 0;
  }}
  h1 {{ margin: 0; font-size: 17px; font-weight: 650; }}
  .m-warn-banner {{ color: var(--m-warn); font-size: 12.5px; margin-top: 6px; }}
  .m-ledger {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    margin-top: 10px;
    padding: 9px 12px;
    background: var(--m-input);
    border: 1px solid var(--m-border);
    border-radius: 8px;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }}
  .m-pill-btn {{
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 9px;
    border-radius: 999px;
    border: 1px solid var(--m-border);
    background: var(--m-panel);
    color: var(--m-text);
    font-size: 12px;
    cursor: pointer;
  }}
  .m-pill-btn:hover {{ border-color: var(--m-accent); }}
  .m-pill-mapped {{ border-color: var(--m-ok); color: var(--m-ok); }}
  .m-pill-review {{ border-color: var(--m-warn); color: var(--m-warn); }}
  .m-pill-unmapped {{ border-color: var(--m-danger); color: var(--m-danger); font-weight: 600; }}
  .m-pill-pua {{ border-color: var(--m-pua); color: var(--m-pua); }}
  .m-pill-group {{ border-color: var(--m-accent); color: var(--m-accent); font-weight: 600; }}
  .m-view-switch {{
    display: inline-flex;
    align-items: center;
    border: 1px solid var(--m-border);
    border-radius: 6px;
    overflow: hidden;
    background: var(--m-input);
  }}
  .m-view-btn {{
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--m-muted);
    padding: 6px 10px;
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
  }}
  .m-view-btn + .m-view-btn {{ border-left: 1px solid var(--m-border); }}
  .m-view-btn.is-active {{
    background: var(--m-accent);
    color: #ffffff;
    font-weight: 650;
  }}
  .m-save-row {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    justify-content: space-between;
    padding-bottom: 8px;
    margin-bottom: 8px;
    border-bottom: 1px solid var(--m-border);
  }}
  .m-save-actions {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }}
  .m-save-pill {{
    display: inline-flex;
    align-items: center;
    padding: 4px 10px;
    border-radius: 999px;
    border: 1px solid var(--m-border);
    background: var(--m-input);
    color: var(--m-muted);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }}
  .m-save-pill.is-dirty {{
    border-color: var(--m-ok);
    color: var(--m-ok);
    font-weight: 600;
  }}
  .m-toolbar {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }}
  button, select, input[type="search"] {{
    background: var(--m-input);
    color: var(--m-text);
    border: 1px solid var(--m-border);
    border-radius: 6px;
    padding: 6px 10px;
    font-size: 12.5px;
    cursor: pointer;
  }}
  input[type="search"] {{ cursor: text; min-width: 220px; flex: 1; }}
  button.m-primary {{
    background: var(--m-accent);
    color: #ffffff;
    font-weight: 600;
    border-color: transparent;
  }}
  button.m-save-cta {{
    background: var(--m-ok);
    color: #ffffff;
    font-weight: 650;
    border-color: transparent;
    padding: 6px 14px;
  }}
  button.m-danger-btn {{
    border-color: var(--m-danger);
    color: var(--m-danger);
  }}
  .m-confirm-bar {{
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 8px;
    padding: 8px 12px;
    border-radius: 6px;
    border: 1px solid var(--m-warn);
    background: var(--m-input);
    color: var(--m-warn);
    font-size: 12.5px;
  }}
  .m-status-msg {{
    margin-top: 8px;
    padding: 8px 12px;
    border-radius: 6px;
    font-size: 12.5px;
    border: 1px solid var(--m-border);
    background: var(--m-input);
  }}
  .m-status-msg.is-error {{ border-color: var(--m-danger); color: var(--m-danger); }}
  .m-status-msg.is-ok {{ border-color: var(--m-ok); color: var(--m-ok); }}
  .m-status-msg.is-info {{ border-color: var(--m-accent); color: var(--m-accent); }}
  .m-modal-backdrop {{
    position: fixed;
    inset: 0;
    z-index: 80;
    background: rgba(2, 6, 23, 0.75);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }}
  .m-modal-panel {{
    background: var(--m-panel);
    border: 1px solid var(--m-border);
    border-radius: 10px;
    width: 100%;
    max-width: 860px;
    max-height: 92%;
    overflow-y: auto;
    padding: 16px 18px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    box-shadow: 0 12px 32px rgba(2, 6, 23, 0.55);
  }}
  .m-modal-head {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    border-bottom: 1px solid var(--m-border);
    padding-bottom: 10px;
  }}
  .m-modal-head h2 {{ margin: 0; font-size: 15.5px; font-weight: 650; }}
  .m-io-sec {{
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border: 1px solid var(--m-border);
    border-radius: 8px;
    background: var(--m-input);
  }}
  .m-io-title {{ font-size: 13px; font-weight: 600; }}
  .m-io-hint {{ font-size: 11.5px; color: var(--m-muted); }}
  .m-io-btns {{ display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }}
  .m-json-area {{
    width: 100%;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 11.5px;
    background: var(--m-card);
    color: var(--m-text);
    border: 1px solid var(--m-border);
    border-radius: 6px;
    padding: 8px;
    resize: vertical;
  }}
  .m-pager {{
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-bottom: 12px;
    font-size: 12.5px;
    color: var(--m-muted);
    font-variant-numeric: tabular-nums;
  }}
  .m-pager-btns {{ display: flex; gap: 6px; align-items: center; }}
  .m-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
    gap: 12px;
  }}
  .m-card {{
    background: var(--m-card);
    border: 1px solid var(--m-border);
    border-radius: 8px;
    padding: 11px 12px;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }}
  .m-card.is-group {{ border-left: 3px solid var(--m-accent); }}
  @media (min-width: 720px) {{
    .m-card.is-group-wide {{ grid-column: span 2; }}
  }}
  .m-card.is-review {{ border-color: var(--m-warn); box-shadow: 0 0 0 1px rgba(245, 158, 11, 0.2); }}
  .m-card.is-unmapped {{ border-color: var(--m-danger); box-shadow: 0 0 0 1px rgba(248, 113, 113, 0.25); }}
  .m-card-head {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-wrap: wrap;
  }}
  .m-gid-tag {{ font-weight: 700; font-size: 13px; font-variant-numeric: tabular-nums; }}
  .m-badges {{ display: flex; gap: 4px; flex-wrap: wrap; align-items: center; }}
  .m-badge {{
    font-size: 10.5px;
    padding: 2px 6px;
    border-radius: 4px;
    border: 1px solid var(--m-border);
    color: var(--m-muted);
  }}
  .m-badge.b-mapped {{ border-color: var(--m-ok); color: var(--m-ok); }}
  .m-badge.b-unmapped {{ border-color: var(--m-danger); color: var(--m-danger); font-weight: 600; }}
  .m-badge.b-pua {{ border-color: var(--m-pua); color: var(--m-pua); }}
  .m-badge.b-review {{ border-color: var(--m-warn); color: var(--m-warn); }}
  .m-badge.b-gsub {{ border-color: var(--m-accent); color: var(--m-accent); }}
  .m-badge.b-group {{ border-color: var(--m-accent); color: var(--m-accent); font-weight: 650; }}
  .m-rejoin-btn {{
    font-size: 10.5px;
    padding: 2px 7px;
    border-radius: 4px;
    border: 1px solid var(--m-accent);
    background: var(--m-input);
    color: var(--m-accent);
    cursor: pointer;
    font-weight: 600;
  }}
  .m-rejoin-btn:hover {{ background: var(--m-accent); color: #ffffff; }}
  .m-tile-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(96px, 1fr));
    gap: 6px;
    padding: 6px;
    background: var(--m-input);
    border: 1px solid var(--m-border);
    border-radius: 6px;
  }}
  .m-member-tile {{
    background: var(--m-card);
    border: 1px solid var(--m-border);
    border-radius: 6px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }}
  .m-member-tile.is-tile-review {{ border-color: var(--m-warn); }}
  .m-tile-top {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 3px;
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
  }}
  .m-tile-gid {{ font-weight: 700; color: var(--m-text); }}
  .m-tile-tags {{ display: inline-flex; align-items: center; gap: 3px; }}
  .m-mini-tag {{
    font-size: 9.5px;
    padding: 0 4px;
    border-radius: 3px;
    border: 1px solid var(--m-border);
    color: var(--m-muted);
  }}
  .m-mini-tag.t-same-svg {{ border-color: var(--m-ok); color: var(--m-ok); }}
  .m-review-dot {{
    width: 7px;
    height: 7px;
    border-radius: 999px;
    background: var(--m-warn);
    display: inline-block;
    flex-shrink: 0;
  }}
  .m-tile-svg-box {{
    height: 68px;
    background: var(--m-svg-bg);
    border: 1px solid var(--m-border);
    border-radius: 4px;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }}
  .m-tile-svg {{
    width: 58px;
    height: 58px;
  }}
  .m-tile-name {{
    font-size: 10px;
    color: var(--m-muted);
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .m-tile-probe {{
    font-size: 11px;
    color: var(--m-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-family: "Noto Sans Mongolian", "Menk Qagan Tig", "Mongolian Baiti", sans-serif;
  }}
  .m-split-btn {{
    font-size: 10px;
    padding: 2px 5px;
    border-radius: 4px;
    border: 1px solid var(--m-border);
    background: var(--m-input);
    color: var(--m-muted);
    cursor: pointer;
    margin-top: auto;
  }}
  .m-split-btn:hover {{ border-color: var(--m-warn); color: var(--m-warn); }}
  .m-svg-box {{
    height: 116px;
    background: var(--m-svg-bg);
    border: 1px solid var(--m-border);
    border-radius: 6px;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }}
  .m-glyph-svg {{
    width: 96px;
    height: 96px;
    fill: var(--m-svg-fill);
    transition: transform 0.15s ease;
  }}
  body.vertical .m-glyph-svg {{ transform: rotate(90deg); }}
  .m-zero-ink {{ font-size: 11.5px; color: var(--m-muted); }}
  .m-meta-line {{
    font-size: 11.5px;
    color: var(--m-muted);
    word-break: break-word;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }}
  .m-probe-line {{
    font-size: 13px;
    color: var(--m-text);
    background: var(--m-input);
    border-radius: 4px;
    padding: 4px 7px;
    word-break: break-word;
    font-family: "Noto Sans Mongolian", "Menk Qagan Tig", "Mongolian Baiti", sans-serif;
  }}
  .m-note-box {{
    font-size: 11px;
    color: var(--m-warn);
    word-break: break-word;
  }}
  .m-field {{ display: flex; gap: 6px; align-items: center; font-size: 11.5px; }}
  .m-field label {{ width: 58px; color: var(--m-muted); flex-shrink: 0; }}
  .m-field input[type="text"], .m-field select {{
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    font-size: 12px;
    background: var(--m-input);
    color: var(--m-text);
    border: 1px solid var(--m-border);
    border-radius: 4px;
  }}
  .m-slots-grid {{
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 5px 7px;
    padding: 6px;
    background: var(--m-input);
    border: 1px solid var(--m-border);
    border-radius: 6px;
  }}
  .m-slot-cell {{
    display: flex;
    flex-direction: column;
    gap: 2px;
  }}
  .m-slot-lbl {{
    font-size: 10px;
    font-weight: 600;
    color: var(--m-muted);
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }}
  .m-slot-inp {{
    width: 100%;
    padding: 4px 6px;
    font-size: 11.5px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    background: var(--m-card);
    color: var(--m-text);
    border: 1px solid var(--m-border);
    border-radius: 4px;
  }}
  .m-slot-inp.is-empty-slot {{
    border-color: var(--m-danger);
    box-shadow: 0 0 0 1px rgba(248, 113, 113, 0.35);
  }}
  .m-check-row {{
    font-size: 11.5px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    color: var(--m-muted);
    margin-top: 2px;
  }}
  .m-chk-left {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }}
</style>
</head>
<body class="vertical">
<header>
  <div class="m-title-row">
    <svg class="m-brand-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M7 3h10v2h-4v14h4v2H7v-2h4V5H7V3z"/></svg>
    <h1>Mongol Font Shaper Calibration Studio / 蒙古文字体全字形标定台 — <code>{escaped_profile_id}</code> ({escaped_font_name})</h1>
  </div>
  <div class="m-warn-banner">⚠️ Local Calibration Only (Copyright Notice): This HTML embeds local font outline previews — do NOT commit to public Git (export pure JSON profile instead). / 仅供本地标定核对（版权提示）：此 HTML 含有本地字体矢量轮廓预览，请勿提交到公开 Git 仓库（导出纯 JSON 配置文件即可安全提交）。</div>
  <div class="m-ledger" id="ledgerBar"></div>
</header>

<div class="m-sticky-bar">
  <div class="m-save-row">
    <div class="m-save-actions">
      <button type="button" class="m-save-cta" id="saveBtn">💾 Save / 保存 (⌘S)</button>
      <button type="button" class="m-primary" id="exportBtn">📄 导出 / 复制 JSON</button>
      <button type="button" class="m-danger-btn" id="resetDraftBtn">🗑️ 重置草稿</button>
    </div>
    <span class="m-save-pill" id="saveStatePill">💾 本地进度：未修改</span>
  </div>
  <div class="m-toolbar">
    <div class="m-view-switch" role="group" aria-label="View mode">
      <button type="button" class="m-view-btn is-active" id="viewGroupedBtn" data-view="grouped">🔗 同映射聚合组 (Grouped View)</button>
      <button type="button" class="m-view-btn" id="viewPerGidBtn" data-view="per_gid">📋 单字形明细 (Per-GID View)</button>
    </div>
    <button type="button" id="regroupBtn">🔄 重新归组 (Regroup)</button>
    <button type="button" id="toggleOrient">Orientation: Vertical (90° CW) / 方向：竖排蒙文</button>
    <select id="filterMode" aria-label="Filter GIDs">
{filter_options_html}
    </select>
    <select id="sortMode" aria-label="Sort order">
      <option value="gid_asc" selected>Sort: GID Ascending (Default) / 按 GID 升序</option>
      <option value="by_unit">Sort: By Unit -> GID / 按字形单元排序</option>
    </select>
    <select id="pageSizeSel" aria-label="Cards per page">
      <option value="120" selected>120 / page</option>
      <option value="250">250 / page</option>
      <option value="400">400 / page</option>
    </select>
    <input type="search" id="searchBox" placeholder="Search #GID, glyph name, unit, U+XXXX, probe / 搜索编号、字形名、单元..." />
  </div>
  <div class="m-confirm-bar m-hidden" id="resetConfirmBar">
    <span id="resetConfirmText">确认清空所有本地未导出的草稿修改并恢复初始状态？ / Clear all local draft edits and restore initial state?</span>
    <div class="m-save-actions">
      <button type="button" class="m-danger-btn" id="confirmResetYesBtn">确认清空 / Confirm Reset</button>
      <button type="button" id="confirmResetNoBtn">取消 / Cancel</button>
    </div>
  </div>
  <div class="m-status-msg m-hidden" id="statusMsg"></div>
</div>

<div class="m-modal-backdrop m-hidden" id="ioDrawer" role="dialog" aria-modal="true" aria-labelledby="ioModalTitle">
  <div class="m-modal-panel">
    <div class="m-modal-head">
      <h2 id="ioModalTitle">📄 导出 / 复制 / 导入 JSON 配置 (WebView 安全面板 · 绝不离开当前页)</h2>
      <button type="button" id="closeIoBtn">✕ 关闭 (Esc)</button>
    </div>
    <div class="m-io-sec">
      <div class="m-io-title" id="exportSummaryLine">导出当前完整 FontProfile JSON</div>
      <div class="m-io-hint">💡 在 Orca 内嵌浏览器或 file:// 模式下，点击「📋 一键复制完整 JSON」100% 可靠且绝不会丢失当前页面；也可在启动时加 <code>--serve</code> 实现 ⌘S 直接写入磁盘文件。</div>
      <div class="m-io-btns">
        <button type="button" class="m-primary" id="copyJsonBtn">📋 一键复制完整 JSON</button>
        <button type="button" id="downloadJsonBtn">⬇️ 下载 .profile.json 文件</button>
      </div>
      <textarea class="m-json-area" id="exportJsonArea" rows="9" readonly aria-label="Exported Profile JSON"></textarea>
    </div>
    <div class="m-io-sec">
      <div class="m-io-title">📥 导入已有 JSON 进度 (支持 *.profile.json 或 *.state.json)</div>
      <div class="m-io-btns">
        <input type="file" id="importFileInput" accept=".json,application/json" aria-label="Select JSON file to import" />
        <button type="button" class="m-primary" id="applyImportBtn">📥 应用导入的 JSON</button>
      </div>
      <textarea class="m-json-area" id="importJsonArea" rows="5" placeholder="在此粘贴已有的 *.profile.json 或 *.state.json 文本后点击「📥 应用导入的 JSON」..."></textarea>
    </div>
    <div class="m-status-msg m-hidden" id="modalStatusMsg"></div>
  </div>
</div>

<div class="m-hidden" id="downloadSandbox"></div>

<div class="m-pager">
  <span id="pagerInfo"></span>
  <div class="m-pager-btns">
    <button type="button" id="prevPageBtn">&larr; Prev</button>
    <span id="pageIndicator"></span>
    <button type="button" id="nextPageBtn">Next &rarr;</button>
  </div>
</div>

<div class="m-grid" id="cardGrid"></div>

<script{nonce_attr}>
const PROFILE_META = {meta_json};
const CARDS = {cards_json};
const IS_PUA_PROFILE = PROFILE_META.encoding_class === 'pua';
const SVG_NS = 'http://www.w3.org/2000/svg';
const LEGACY_STORAGE_KEY = 'mongol-font-shaper:calib:v3:' + (PROFILE_META.id || 'draft');
const STORAGE_KEY = LEGACY_STORAGE_KEY + (PROFILE_META.font_fingerprint ? (':' + PROFILE_META.font_fingerprint) : '');
const SAVE_TOKEN_EL = document.querySelector('meta[name="m-save-token"]');
const SAVE_TOKEN = SAVE_TOKEN_EL ? (SAVE_TOKEN_EL.getAttribute('content') || '') : '';

const ledgerBar = document.getElementById('ledgerBar');
const grid = document.getElementById('cardGrid');
const viewGroupedBtn = document.getElementById('viewGroupedBtn');
const viewPerGidBtn = document.getElementById('viewPerGidBtn');
const filterMode = document.getElementById('filterMode');
const sortMode = document.getElementById('sortMode');
const pageSizeSel = document.getElementById('pageSizeSel');
const searchBox = document.getElementById('searchBox');
const pagerInfo = document.getElementById('pagerInfo');
const pageIndicator = document.getElementById('pageIndicator');
const prevPageBtn = document.getElementById('prevPageBtn');
const nextPageBtn = document.getElementById('nextPageBtn');
const statusMsg = document.getElementById('statusMsg');
const saveStatePill = document.getElementById('saveStatePill');
const resetConfirmBar = document.getElementById('resetConfirmBar');
const ioDrawer = document.getElementById('ioDrawer');
const exportSummaryLine = document.getElementById('exportSummaryLine');
const exportJsonArea = document.getElementById('exportJsonArea');
const importJsonArea = document.getElementById('importJsonArea');
const importFileInput = document.getElementById('importFileInput');
const modalStatusMsg = document.getElementById('modalStatusMsg');
const downloadSandbox = document.getElementById('downloadSandbox');

let viewMode = 'grouped';
let currentPage = 0;
let filteredList = [];
let displayItems = [];
let statusTimer = null;
const detachedGids = new Set();

// Capture immutable initial baseline before applying localStorage so diffs and resets are exact.
const INITIAL_MAP = new Map();
const GNAME_TO_GID = new Map();
const GNAME_TO_GIDS = new Map();
function indexGname(name, gid) {{
  if (!name) return;
  if (!GNAME_TO_GID.has(name)) GNAME_TO_GID.set(name, gid);
  let set = GNAME_TO_GIDS.get(name);
  if (!set) {{
    set = new Set();
    GNAME_TO_GIDS.set(name, set);
  }}
  set.add(gid);
}}
for (let i = 0; i < CARDS.length; i++) {{
  const c = CARDS[i];
  if (!c.forms) c.forms = {{ isol: '', init: '', medi: '', fina: '' }};
  INITIAL_MAP.set(c.gid, {{
    gname: c.gname || '',
    kind: c.kind || 'ignore',
    forms: {{
      isol: c.forms.isol || '',
      init: c.forms.init || '',
      medi: c.forms.medi || '',
      fina: c.forms.fina || ''
    }},
    control: c.control || '',
    note: c.note || '',
    review: !!c.review
  }});
  if (c.gname) indexGname(c.gname, c.gid);
  if (Array.isArray(c.rnames)) {{
    for (const rn of c.rnames) {{
      indexGname(rn, c.gid);
    }}
  }}
}}

const GID_TO_CARD = new Map();
const CP_TO_CARD = new Map();
const CP_TO_CARDS = new Map();
for (let i = 0; i < CARDS.length; i++) {{
  const c = CARDS[i];
  GID_TO_CARD.set(c.gid, c);
  if (Array.isArray(c.cps)) {{
    for (const cpStr of c.cps) {{
      const normCp = String(cpStr || '').toUpperCase();
      if (!normCp) continue;
      if (!CP_TO_CARD.has(normCp)) CP_TO_CARD.set(normCp, c);
      let list = CP_TO_CARDS.get(normCp);
      if (!list) {{
        list = [];
        CP_TO_CARDS.set(normCp, list);
      }}
      list.push(c);
    }}
  }}
}}

function parseCpHex(s) {{
  const hex = String(s || '').replace(/^U\+/i, '').replace(/^0x/i, '');
  const cp = parseInt(hex, 16);
  return Number.isNaN(cp) ? -1 : cp;
}}

function cardPuaCodepoints(c) {{
  if (!Array.isArray(c.cps)) return [];
  return c.cps.filter(s => {{
    const cp = parseCpHex(s);
    return cp >= 0xE000 && cp <= 0xF8FF;
  }});
}}

function isExtendedMongolianPuaCp(cp) {{
  return (cp >= 0xE23A && cp <= 0xE23D) || (cp >= 0xE350 && cp <= 0xE71D) || (cp >= 0x1843 && cp <= 0x18AA);
}}

function puaLedgerCategory(c) {{
  const puaStrs = cardPuaCodepoints(c);
  const puaNums = puaStrs.map(parseCpHex).filter(n => n >= 0);
  if (!c.kind || c.kind === 'ignore') {{
    return puaNums.length > 0 ? 'pua_unmapped' : 'excluded_other';
  }}
  if (puaNums.length > 0 && puaNums.every(isExtendedMongolianPuaCp)) {{
    return 'pua_ext';
  }}
  if (c.kind === 'passthrough') {{
    return 'pua_punct';
  }}
  return 'pua_hudum';
}}

function formatTimeHMS(d) {{
  const pad = n => String(n).padStart(2, '0');
  return pad(d.getHours()) + ':' + pad(d.getMinutes()) + ':' + pad(d.getSeconds());
}}

function effectiveBucket(c) {{
  if (c.kind !== 'ignore') return 'mapped_hudum';
  if (c.bucket === 'mapped_hudum') return 'unmapped_hudum';
  return c.bucket;
}}

function showBanner(el, msg, tone, autoHideMs) {{
  if (!msg) {{
    el.className = 'm-status-msg m-hidden';
    el.textContent = '';
    return;
  }}
  const cls = tone === 'ok' ? 'is-ok' : (tone === 'info' ? 'is-info' : 'is-error');
  el.className = 'm-status-msg ' + cls;
  el.textContent = msg;
  if (el === statusMsg) {{
    if (statusTimer) clearTimeout(statusTimer);
    if (autoHideMs && autoHideMs > 0) {{
      statusTimer = setTimeout(() => {{
        statusMsg.className = 'm-status-msg m-hidden';
      }}, autoHideMs);
    }}
  }}
}}

function setStatusError(msg) {{
  showBanner(statusMsg, msg, 'error', 0);
}}

function computeCardDiff(c) {{
  const base = INITIAL_MAP.get(c.gid);
  if (!base) return null;
  const f = c.forms || {{ isol: '', init: '', medi: '', fina: '' }};
  const same = (c.kind || 'ignore') === base.kind
    && (f.isol || '') === base.forms.isol
    && (f.init || '') === base.forms.init
    && (f.medi || '') === base.forms.medi
    && (f.fina || '') === base.forms.fina
    && (c.control || '') === base.control
    && (c.note || '') === base.note
    && (!!c.review) === base.review;
  if (same) return null;
  const puaCps = cardPuaCodepoints(c);
  return {{
    gname: c.gname || '',
    pua_cp: puaCps.length > 0 ? puaCps[0].toUpperCase() : '',
    kind: c.kind || 'ignore',
    forms: {{
      isol: f.isol || '',
      init: f.init || '',
      medi: f.medi || '',
      fina: f.fina || ''
    }},
    control: c.control || '',
    note: c.note || '',
    review: !!c.review
  }};
}}

function buildDiffSnapshot() {{
  const edits = {{}};
  let count = 0;
  for (let i = 0; i < CARDS.length; i++) {{
    const c = CARDS[i];
    const d = computeCardDiff(c);
    if (d) {{
      edits[String(c.gid)] = d;
      count++;
    }}
  }}
  const now = new Date();
  return {{
    version: 2,
    profile_id: PROFILE_META.id || 'draft',
    font_fingerprint: PROFILE_META.font_fingerprint || '',
    total_gids: CARDS.length,
    saved_at: now.toISOString(),
    time_hms: formatTimeHMS(now),
    edit_count: count,
    detached_gids: Array.from(detachedGids).sort((a, b) => a - b),
    edits
  }};
}}

function updateSavePill(count, hms, extraPrefix) {{
  const srvTag = SAVE_TOKEN ? '🟢 直写服务 · ' : '';
  const detCount = detachedGids.size;
  const detSuffix = detCount > 0 ? (' · ' + detCount + ' 项已拆出') : '';
  if (count > 0 || detCount > 0) {{
    saveStatePill.className = 'm-save-pill is-dirty';
    saveStatePill.textContent = (extraPrefix || (srvTag + '✅ 已自动保存本地进度')) + ' (' + count + ' 项修改' + detSuffix + ' · ' + hms + ')';
  }} else {{
    saveStatePill.className = 'm-save-pill';
    saveStatePill.textContent = srvTag + '💾 本地进度：未修改';
  }}
}}

function persistToLocalStorage() {{
  const snap = buildDiffSnapshot();
  try {{
    if (snap.edit_count === 0 && snap.detached_gids.length === 0) {{
      localStorage.removeItem(STORAGE_KEY);
    }} else {{
      localStorage.setItem(STORAGE_KEY, JSON.stringify(snap));
    }}
    updateSavePill(snap.edit_count, snap.time_hms, '');
  }} catch (_err) {{
    saveStatePill.className = 'm-save-pill';
    saveStatePill.textContent = '⚠️ localStorage 不可用，请用「📄 导出 / 复制 JSON」保存';
  }}
  return snap;
}}

function applyCardEditObject(targetCard, ed) {{
  if (!targetCard || !ed || typeof ed !== 'object') return false;
  if (typeof ed.kind === 'string') targetCard.kind = ed.kind;
  if (ed.forms && typeof ed.forms === 'object') {{
    targetCard.forms = {{
      isol: typeof ed.forms.isol === 'string' ? ed.forms.isol : (targetCard.forms.isol || ''),
      init: typeof ed.forms.init === 'string' ? ed.forms.init : (targetCard.forms.init || ''),
      medi: typeof ed.forms.medi === 'string' ? ed.forms.medi : (targetCard.forms.medi || ''),
      fina: typeof ed.forms.fina === 'string' ? ed.forms.fina : (targetCard.forms.fina || '')
    }};
  }}
  if (typeof ed.control === 'string') targetCard.control = ed.control;
  if (typeof ed.note === 'string') targetCard.note = ed.note;
  if (typeof ed.review === 'boolean') targetCard.review = ed.review;
  return true;
}}

function canSafelyMigrateLegacySnapshot(parsed) {{
  if (!parsed || typeof parsed !== 'object') return false;
  if (parsed.font_fingerprint && PROFILE_META.font_fingerprint && parsed.font_fingerprint !== PROFILE_META.font_fingerprint) {{
    return false;
  }}
  if (typeof parsed.total_gids === 'number' && parsed.total_gids !== CARDS.length) {{
    return false;
  }}
  const editsObj = (parsed.edits && typeof parsed.edits === 'object') ? parsed.edits : parsed;
  if (!editsObj || typeof editsObj !== 'object') return false;
  const entries = Object.entries(editsObj);
  if (entries.length === 0) return false;
  for (const [gidStr, ed] of entries) {{
    const gidNum = Number(gidStr);
    if (!Number.isInteger(gidNum) || !GID_TO_CARD.has(gidNum)) return false;
    const card = GID_TO_CARD.get(gidNum);
    if (ed && typeof ed === 'object') {{
      if (ed.gname && card.gname && ed.gname !== card.gname) return false;
      if (ed.gname && !card.gname && !GNAME_TO_GID.has(ed.gname)) return false;
      if (ed.pua_cp) {{
        const normPua = String(ed.pua_cp).toUpperCase();
        const cardPuas = cardPuaCodepoints(card).map(s => s.toUpperCase());
        if (!cardPuas.includes(normPua)) return false;
      }}
    }}
  }}
  return true;
}}

function restoreFromLocalStorage() {{
  try {{
    let raw = localStorage.getItem(STORAGE_KEY);
    let migratedFromLegacy = false;
    if (!raw && STORAGE_KEY !== LEGACY_STORAGE_KEY) {{
      const legacyRaw = localStorage.getItem(LEGACY_STORAGE_KEY);
      if (legacyRaw) {{
        const legacyParsed = JSON.parse(legacyRaw);
        if (canSafelyMigrateLegacySnapshot(legacyParsed)) {{
          raw = legacyRaw;
          migratedFromLegacy = true;
        }}
      }}
    }}
    if (!raw) {{
      updateSavePill(0, '', '');
      return;
    }}
    const parsed = JSON.parse(raw);
    const editsObj = (parsed && typeof parsed === 'object' && parsed.edits && typeof parsed.edits === 'object')
      ? parsed.edits
      : parsed;
    if (!editsObj || typeof editsObj !== 'object') return;
    detachedGids.clear();
    if (parsed && Array.isArray(parsed.detached_gids)) {{
      for (const dg of parsed.detached_gids) {{
        const n = Number(dg);
        if (Number.isInteger(n) && GID_TO_CARD.has(n)) detachedGids.add(n);
      }}
    }}
    let applied = 0;
    const fpMismatch = Boolean(
      parsed && typeof parsed === 'object' && parsed.font_fingerprint && PROFILE_META.font_fingerprint
      && parsed.font_fingerprint !== PROFILE_META.font_fingerprint
    );
    for (const [gidStr, ed] of Object.entries(editsObj)) {{
      const gidNum = Number(gidStr);
      let target = (!fpMismatch && Number.isInteger(gidNum)) ? GID_TO_CARD.get(gidNum) : null;
      if (ed && ed.pua_cp) {{
        const normPua = String(ed.pua_cp).toUpperCase();
        const targetPuas = target ? cardPuaCodepoints(target).map(s => s.toUpperCase()) : [];
        if (!target || !targetPuas.includes(normPua)) {{
          target = CP_TO_CARD.get(normPua) || null;
        }}
      }} else if (target && ed && ed.gname && target.gname && ed.gname !== target.gname) {{
        const byNameGid = GNAME_TO_GID.get(ed.gname);
        target = byNameGid !== undefined ? GID_TO_CARD.get(byNameGid) : null;
      }} else if (!target && ed && ed.gname) {{
        const byNameGid = GNAME_TO_GID.get(ed.gname);
        target = byNameGid !== undefined ? GID_TO_CARD.get(byNameGid) : null;
      }}
      if (target && applyCardEditObject(target, ed)) {{
        applied++;
      }}
    }}
    const snap = migratedFromLegacy ? persistToLocalStorage() : buildDiffSnapshot();
    const hms = (parsed && parsed.time_hms) ? parsed.time_hms : snap.time_hms;
    updateSavePill(snap.edit_count, hms, '');
    if ((applied > 0 && snap.edit_count > 0) || snap.detached_gids.length > 0) {{
      const migNote = migratedFromLegacy ? '（已自动迁移旧版缓存）' : '';
      showBanner(statusMsg, '✅ 已自动恢复上次保存的本地进度' + migNote + '（共 ' + snap.edit_count + ' 项修改 · ' + hms + '）', 'ok', 5000);
    }}
  }} catch (_err) {{
    updateSavePill(0, '', '');
  }}
}}

function makePill(label, cls, targetFilter) {{
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'm-pill-btn ' + (cls || '');
  btn.textContent = label;
  btn.addEventListener('click', () => {{
    filterMode.value = targetFilter;
    currentPage = 0;
    recomputeAndRender();
  }});
  return btn;
}}

function computeGroupKey(c) {{
  if (detachedGids.has(c.gid)) return null;
  const k = c.kind || 'ignore';
  if (k === 'units') {{
    const f = c.forms || {{ isol: '', init: '', medi: '', fina: '' }};
    return 'units|' + (f.isol || '').trim() + '|' + (f.init || '').trim() + '|' + (f.medi || '').trim() + '|' + (f.fina || '').trim();
  }}
  if (k === 'control') {{
    return 'control|' + ((c.control && c.control.trim()) ? c.control.trim() : 'Mvs');
  }}
  if (k === 'silent' || k === 'visible_fvs' || k === 'not_def') {{
    return 'kind|' + k;
  }}
  if (k === 'passthrough') {{
    return null;
  }}
  // Never lump `ignore` / unmapped candidates with different outlines together:
  // only group strictly by 100% identical non-empty SVG path + bbox within the same bucket.
  if (c.svg && Array.isArray(c.bbox)) {{
    const bTag = IS_PUA_PROFILE ? puaLedgerCategory(c) : effectiveBucket(c);
    return 'ignore|' + bTag + '|svg:' + c.svg + '|' + c.bbox.join(',');
  }}
  return null;
}}

function cardSortUnitKey(c) {{
  const f = c.forms || {{}};
  return (f.medi || f.init || f.isol || f.fina || c.control || ('~' + (c.kind || 'ignore'))).trim();
}}

function buildDisplayItems(cardsList, mode) {{
  const asc = [...cardsList].sort((a, b) => a.gid - b.gid);
  if (mode !== 'grouped') {{
    return asc.map(c => ({{
      type: 'single',
      card: c,
      minGid: c.gid,
      sortUnit: cardSortUnitKey(c)
    }}));
  }}

  const groupsByKey = new Map();
  const items = [];
  for (let i = 0; i < asc.length; i++) {{
    const c = asc[i];
    const gk = computeGroupKey(c);
    if (!gk) {{
      items.push({{
        type: 'single',
        card: c,
        minGid: c.gid,
        sortUnit: cardSortUnitKey(c)
      }});
      continue;
    }}
    let grp = groupsByKey.get(gk);
    if (!grp) {{
      grp = {{
        type: 'group',
        key: gk,
        members: [c],
        minGid: c.gid,
        sortUnit: cardSortUnitKey(c)
      }};
      groupsByKey.set(gk, grp);
      items.push(grp);
    }} else {{
      grp.members.push(c);
    }}
  }}
  for (let i = 0; i < items.length; i++) {{
    const it = items[i];
    if (it.type === 'group' && it.members.length === 1) {{
      items[i] = {{
        type: 'single',
        card: it.members[0],
        minGid: it.members[0].gid,
        sortUnit: it.sortUnit
      }};
    }}
  }}
  return items;
}}

function countGroupedStats(cardsSubset) {{
  const items = buildDisplayItems(cardsSubset, 'grouped');
  let reviewGroups = 0;
  for (let i = 0; i < items.length; i++) {{
    const it = items[i];
    const hasRev = it.type === 'group'
      ? it.members.some(m => !!m.review)
      : !!it.card.review;
    if (hasRev) reviewGroups++;
  }}
  return {{ totalGroups: items.length, reviewGroups }};
}}

function updateLedger() {{
  if (IS_PUA_PROFILE) {{
    let hudum = 0, unmapped = 0, punct = 0, ext = 0, other = 0, totalReview = 0;
    const hudumCards = [];
    for (let i = 0; i < CARDS.length; i++) {{
      const c = CARDS[i];
      const cat = puaLedgerCategory(c);
      if (cat === 'pua_hudum') {{
        hudum++;
        hudumCards.push(c);
      }} else if (cat === 'pua_unmapped') {{
        unmapped++;
      }} else if (cat === 'pua_punct') {{
        punct++;
      }} else if (cat === 'pua_ext') {{
        ext++;
      }} else {{
        other++;
      }}
      if (c.kind && c.kind !== 'ignore' && c.review) totalReview++;
    }}
    const grpStats = countGroupedStats(hudumCards);
    ledgerBar.replaceChildren();
    ledgerBar.appendChild(makePill('Total GIDs: ' + CARDS.length, '', 'all_gids'));
    const eq = document.createElement('span');
    eq.textContent = '=';
    ledgerBar.appendChild(eq);
    ledgerBar.appendChild(makePill('Hudum PUA: ' + hudum, 'm-pill-mapped', 'mapped_only'));
    ledgerBar.appendChild(makePill('🔗 Groups: ' + grpStats.totalGroups + ' (← ' + hudum + ' GIDs)', 'm-pill-group', 'mapped_only'));
    ledgerBar.appendChild(makePill('Review: ' + totalReview + ' GIDs / ' + grpStats.reviewGroups + ' groups (+' + unmapped + ' unmapped)', 'm-pill-review', 'review_unmapped'));
    const p1 = document.createElement('span');
    p1.textContent = '+';
    ledgerBar.appendChild(p1);
    ledgerBar.appendChild(makePill('🚨 Unmapped PUA: ' + unmapped, 'm-pill-unmapped', 'unmapped_only'));
    const p2 = document.createElement('span');
    p2.textContent = '+';
    ledgerBar.appendChild(p2);
    ledgerBar.appendChild(makePill('PUA Punct/Symbols: ' + punct, 'm-pill-pua', 'pua_punct'));
    const p3 = document.createElement('span');
    p3.textContent = '+';
    ledgerBar.appendChild(p3);
    ledgerBar.appendChild(makePill('Todo/Sibe/Manchu/AliGali PUA: ' + ext, 'm-pill-pua', 'pua_ext'));
    const p4 = document.createElement('span');
    p4.textContent = '+';
    ledgerBar.appendChild(p4);
    ledgerBar.appendChild(makePill('Non-PUA/Other: ' + other, '', 'excluded_other'));
    return;
  }}

  let mapped = 0, reviewMapped = 0, unmapped = 0, pua = 0, other = 0;
  const mappedCards = [];
  for (let i = 0; i < CARDS.length; i++) {{
    const c = CARDS[i];
    const b = effectiveBucket(c);
    if (b === 'mapped_hudum') {{
      mapped++;
      mappedCards.push(c);
      if (c.review) reviewMapped++;
    }} else if (b === 'unmapped_hudum') {{
      unmapped++;
    }} else if (b === 'pua_only') {{
      pua++;
    }} else {{
      other++;
    }}
  }}
  const grpStats = countGroupedStats(mappedCards);
  ledgerBar.replaceChildren();
  ledgerBar.appendChild(makePill('Total GIDs: ' + CARDS.length, '', 'all_gids'));
  const eq = document.createElement('span');
  eq.textContent = '=';
  ledgerBar.appendChild(eq);
  ledgerBar.appendChild(makePill('Hudum Mapped: ' + mapped, 'm-pill-mapped', 'mapped_only'));
  ledgerBar.appendChild(makePill('🔗 Groups: ' + grpStats.totalGroups + ' (← ' + mapped + ' GIDs)', 'm-pill-group', 'mapped_only'));
  ledgerBar.appendChild(makePill('Review: ' + reviewMapped + ' GIDs / ' + grpStats.reviewGroups + ' groups (+' + unmapped + ' unmapped)', 'm-pill-review', 'review_unmapped'));
  const p1 = document.createElement('span');
  p1.textContent = '+';
  ledgerBar.appendChild(p1);
  ledgerBar.appendChild(makePill('🚨 Unmapped Hudum: ' + unmapped, 'm-pill-unmapped', 'unmapped_only'));
  const p2 = document.createElement('span');
  p2.textContent = '+';
  ledgerBar.appendChild(p2);
  ledgerBar.appendChild(makePill('PUA-only: ' + pua, 'm-pill-pua', 'pua_only'));
  const p3 = document.createElement('span');
  p3.textContent = '+';
  ledgerBar.appendChild(p3);
  ledgerBar.appendChild(makePill('Non-Hudum/Other: ' + other, '', 'excluded_other'));
}}

function matchesFilter(c, mode) {{
  if (IS_PUA_PROFILE) {{
    const cat = puaLedgerCategory(c);
    if (mode === 'hudum_all') return cat === 'pua_hudum' || cat === 'pua_unmapped';
    if (mode === 'review_unmapped') return cat === 'pua_unmapped' || (c.kind && c.kind !== 'ignore' && !!c.review);
    if (mode === 'unmapped_only') return cat === 'pua_unmapped';
    if (mode === 'mapped_only') return cat === 'pua_hudum';
    if (mode === 'pua_punct') return cat === 'pua_punct';
    if (mode === 'pua_ext') return cat === 'pua_ext';
    if (mode === 'excluded_other') return cat === 'excluded_other';
    return true;
  }}
  const b = effectiveBucket(c);
  if (mode === 'hudum_all') return b === 'mapped_hudum' || b === 'unmapped_hudum';
  if (mode === 'review_unmapped') return b === 'unmapped_hudum' || (b === 'mapped_hudum' && c.review);
  if (mode === 'unmapped_only') return b === 'unmapped_hudum';
  if (mode === 'mapped_only') return b === 'mapped_hudum';
  if (mode === 'pua_only') return b === 'pua_only';
  if (mode === 'excluded_other') return b === 'excluded_other';
  return true;
}}

function matchesQuery(c, q) {{
  if (!q) return true;
  const gidTag = '#' + c.gid;
  if (gidTag === q || String(c.gid) === q) return true;
  const f = c.forms || {{ isol: '', init: '', medi: '', fina: '' }};
  const hay = [
    gidTag,
    c.gname || '',
    ...(c.rnames || []),
    ...(c.cps || []),
    c.kind || '',
    c.control || '',
    f.isol || '',
    f.init || '',
    f.medi || '',
    f.fina || '',
    c.note || '',
    ...(c.probes || []).map(p => p.text)
  ].join(' ').toLowerCase();
  return hay.includes(q);
}}

// Deterministic UTN #57 bowl-consonant & crownless-stem visual-equivalence 4-slot helper.
const STEM_EQUIV_LEADING_UNITS = new Set([
  'B', 'P', 'G', 'Gx', 'F', 'K2', 'K',
  'O', 'I', 'Y', 'W', 'S', 'Sh', 'T', 'D', 'Ch', 'R', 'C', 'Z', 'Rh'
]);

function derivePositionalFormsJs(spec) {{
  const tokens = spec.trim().split(/[\s,]+/).filter(Boolean);
  if (tokens.length === 0) return {{ isol: '', init: '', medi: '', fina: '' }};
  const firstParts = tokens[0].split(':');
  const u0 = firstParts[0];
  const p0 = firstParts[1] || '';

  if (tokens.length === 1) {{
    if (((u0 === 'Aa' || u0 === 'I' || u0 === 'U') && (p0 === 'isol' || p0 === 'fina')) || (u0 === 'O' && p0 === 'isol')) {{
      return {{ isol: u0 + ':isol', init: u0 + ':isol', medi: u0 + ':fina', fina: u0 + ':fina' }};
    }}
    if ((u0 === 'Zr' && p0 === 'init') || (u0 === 'Hr' && p0 === 'medi')) {{
      return {{ isol: 'Zr:init', init: 'Zr:init', medi: 'Hr:medi', fina: 'Hr:medi' }};
    }}
    if (STEM_EQUIV_LEADING_UNITS.has(u0) && (p0 === 'init' || p0 === 'medi')) {{
      return {{ isol: u0 + ':init', init: u0 + ':init', medi: u0 + ':medi', fina: u0 + ':medi' }};
    }}
    const s = tokens.join(' ');
    return {{ isol: s, init: s, medi: s, fina: s }};
  }}

  let firstInit = tokens[0];
  let firstMedi = tokens[0];
  if (STEM_EQUIV_LEADING_UNITS.has(u0) && (p0 === 'init' || p0 === 'medi')) {{
    firstInit = u0 + ':init';
    firstMedi = u0 + ':medi';
  }} else if ((u0 === 'Zr' && p0 === 'init') || (u0 === 'Hr' && p0 === 'medi')) {{
    firstInit = 'Zr:init';
    firstMedi = 'Hr:medi';
  }}

  const mid = tokens.slice(1, tokens.length - 1);
  const lastTok = tokens[tokens.length - 1];
  const lastParts = lastTok.split(':');
  const uLast = lastParts[0];
  const pLast = lastParts[1] || '';
  let lastFina = lastTok;
  let lastMedi = lastTok;
  if (uLast === 'O' && (pLast === 'medi' || pLast === 'fina')) {{
    lastFina = 'O:fina';
    lastMedi = 'O:medi';
  }}

  const joinParts = (f, l) => [f, ...mid, l].join(' ');
  return {{
    isol: joinParts(firstInit, lastFina),
    init: joinParts(firstInit, lastMedi),
    medi: joinParts(firstMedi, lastMedi),
    fina: joinParts(firstMedi, lastFina)
  }};
}}

function syncCardAppearance(cardEl, badgeWrap, c) {{
  badgeWrap.replaceChildren();
  const puaCps = cardPuaCodepoints(c);
  if (IS_PUA_PROFILE) {{
    const cat = puaLedgerCategory(c);
    cardEl.className = 'm-card'
      + (cat === 'pua_unmapped' ? ' is-unmapped' : (c.review ? ' is-review' : ''));
    if (puaCps.length > 0) {{
      const cpSpan = document.createElement('span');
      cpSpan.className = 'm-badge b-pua';
      cpSpan.textContent = 'PUA ' + puaCps.join(', ');
      badgeWrap.appendChild(cpSpan);
    }}
    const bSpan = document.createElement('span');
    if (cat === 'pua_hudum') {{
      bSpan.className = 'm-badge b-mapped';
      bSpan.textContent = c.kind === 'control' ? 'Control' : 'Hudum';
    }} else if (cat === 'pua_unmapped') {{
      bSpan.className = 'm-badge b-unmapped';
      bSpan.textContent = '🚨 Unmapped PUA';
    }} else if (cat === 'pua_punct') {{
      bSpan.className = 'm-badge b-mapped';
      bSpan.textContent = 'Punct / Symbol';
    }} else if (cat === 'pua_ext') {{
      bSpan.className = 'm-badge b-pua';
      bSpan.textContent = 'Ext Mongolian';
    }} else {{
      bSpan.className = 'm-badge';
      bSpan.textContent = 'Non-PUA';
    }}
    badgeWrap.appendChild(bSpan);
    if (c.review) {{
      const rSpan = document.createElement('span');
      rSpan.className = 'm-badge b-review';
      rSpan.textContent = 'Review';
      badgeWrap.appendChild(rSpan);
    }}
  }} else {{
    const b = effectiveBucket(c);
    cardEl.className = 'm-card'
      + (b === 'unmapped_hudum' ? ' is-unmapped' : (c.review ? ' is-review' : ''));

    const bSpan = document.createElement('span');
    if (b === 'mapped_hudum') {{
      bSpan.className = 'm-badge b-mapped';
      bSpan.textContent = 'Mapped';
    }} else if (b === 'unmapped_hudum') {{
      bSpan.className = 'm-badge b-unmapped';
      bSpan.textContent = '🚨 Unmapped Hudum';
    }} else if (b === 'pua_only') {{
      bSpan.className = 'm-badge b-pua';
      bSpan.textContent = 'PUA-only';
    }} else {{
      bSpan.className = 'm-badge';
      bSpan.textContent = 'Excluded';
    }}
    badgeWrap.appendChild(bSpan);

    if (c.gsub) {{
      const gSpan = document.createElement('span');
      gSpan.className = 'm-badge b-gsub';
      gSpan.textContent = 'GSUB';
      badgeWrap.appendChild(gSpan);
    }}
    if (c.review) {{
      const rSpan = document.createElement('span');
      rSpan.className = 'm-badge b-review';
      rSpan.textContent = 'Review';
      badgeWrap.appendChild(rSpan);
    }}
  }}
  if (detachedGids.has(c.gid)) {{
    const rejoinBtn = document.createElement('button');
    rejoinBtn.type = 'button';
    rejoinBtn.className = 'm-rejoin-btn';
    rejoinBtn.textContent = '🔗 并入同映射组';
    rejoinBtn.addEventListener('click', () => {{
      detachedGids.delete(c.gid);
      persistToLocalStorage();
      recomputeAndRender();
      showBanner(statusMsg, '🔗 GID #' + c.gid + ' 已重新并入同映射聚合组。 / Rejoined matching mapping group.', 'info', 3500);
    }});
    badgeWrap.appendChild(rejoinBtn);
  }}
}}

function buildCardElement(c) {{
  if (!c.forms) c.forms = {{ isol: '', init: '', medi: '', fina: '' }};
  const card = document.createElement('div');
  card.id = 'gid-card-' + c.gid;

  const head = document.createElement('div');
  head.className = 'm-card-head';
  const gidSpan = document.createElement('span');
  gidSpan.className = 'm-gid-tag';
  gidSpan.textContent = 'GID #' + c.gid;
  const badgeWrap = document.createElement('div');
  badgeWrap.className = 'm-badges';
  head.appendChild(gidSpan);
  head.appendChild(badgeWrap);
  card.appendChild(head);

  syncCardAppearance(card, badgeWrap, c);

  const svgBox = document.createElement('div');
  svgBox.className = 'm-svg-box';
  if (c.svg) {{
    const svgEl = document.createElementNS(SVG_NS, 'svg');
    svgEl.setAttribute('class', 'm-glyph-svg');
    svgEl.setAttribute('viewBox', c.bbox.join(' '));
    const pathEl = document.createElementNS(SVG_NS, 'path');
    pathEl.setAttribute('d', c.svg);
    svgEl.appendChild(pathEl);
    svgBox.appendChild(svgEl);
  }} else {{
    const zero = document.createElement('span');
    zero.className = 'm-zero-ink';
    zero.textContent = '(Zero-ink / 无可见轮廓)';
    svgBox.appendChild(zero);
  }}
  card.appendChild(svgBox);

  const meta = document.createElement('div');
  meta.className = 'm-meta-line';
  const namePart = c.gname ? c.gname : '(nameless)';
  const puaPart = cardPuaCodepoints(c);
  if (IS_PUA_PROFILE && puaPart.length > 0) {{
    const nonPua = (c.cps || []).filter(s => !isPuaCodepointStr(s));
    const aliasPart = nonPua.length > 0 ? (' · non-PUA cmap: ' + nonPua.join(', ')) : '';
    meta.textContent = 'PUA ' + puaPart.join(', ') + ' · ' + namePart + aliasPart;
  }} else {{
    const cpPart = (c.cps && c.cps.length) ? (' · cmap: ' + c.cps.join(', ')) : '';
    meta.textContent = namePart + cpPart;
  }}
  card.appendChild(meta);

  if (c.probes && c.probes.length > 0) {{
    const pDiv = document.createElement('div');
    pDiv.className = 'm-probe-line';
    pDiv.textContent = 'Probes: ' + c.probes.map(p => p.text + '[' + p.glyph_index + ']').join('  ·  ');
    card.appendChild(pDiv);
  }}

  if (c.note) {{
    const nDiv = document.createElement('div');
    nDiv.className = 'm-note-box';
    nDiv.textContent = c.note;
    card.appendChild(nDiv);
  }}

  // Kind / Status selector
  const kindRow = document.createElement('div');
  kindRow.className = 'm-field';
  const kindLbl = document.createElement('label');
  kindLbl.textContent = 'Kind/状态';
  const kindSel = document.createElement('select');
  const kindOptions = [
    ['ignore', 'ignore / unmapped (不导出)'],
    ['units', 'units (四槽位字形单元)'],
    ['control', 'control (控制符 Mvs/Nirugu)'],
    ['silent', 'silent (静默零宽)'],
    ['passthrough', 'passthrough (原样透传)'],
    ['visible_fvs', 'visible_fvs (未消化FVS报错)'],
    ['not_def', 'not_def (缺字报错)']
  ];
  for (const [val, text] of kindOptions) {{
    const opt = document.createElement('option');
    opt.value = val;
    opt.textContent = text;
    if (c.kind === val) opt.selected = true;
    kindSel.appendChild(opt);
  }}
  kindRow.appendChild(kindLbl);
  kindRow.appendChild(kindSel);
  card.appendChild(kindRow);

  // 4-slot PositionalForms 2x2 grid (`isol`, `init`, `medi`, `fina`)
  const slotsGrid = document.createElement('div');
  slotsGrid.className = 'm-slots-grid';
  const slotDefs = [
    ['isol', 'isol (孤立)'],
    ['init', 'init (词首)'],
    ['medi', 'medi (词中)'],
    ['fina', 'fina (词尾)']
  ];
  const slotInputs = {{}};
  for (const [sKey, sLabel] of slotDefs) {{
    const cell = document.createElement('div');
    cell.className = 'm-slot-cell';
    const lbl = document.createElement('span');
    lbl.className = 'm-slot-lbl';
    lbl.textContent = sLabel;
    const inp = document.createElement('input');
    inp.type = 'text';
    inp.className = 'm-slot-inp';
    inp.setAttribute('data-slot', sKey);
    inp.value = c.forms[sKey] || '';
    inp.placeholder = 'e.g. O:' + (sKey === 'isol' ? 'init' : (sKey === 'fina' ? 'medi' : sKey));
    slotInputs[sKey] = inp;
    cell.appendChild(lbl);
    cell.appendChild(inp);
    slotsGrid.appendChild(cell);
  }}
  card.appendChild(slotsGrid);

  // Control unit selector (`Mvs`, `Nirugu`)
  const ctrlRow = document.createElement('div');
  ctrlRow.className = 'm-field';
  const ctrlLbl = document.createElement('label');
  ctrlLbl.textContent = 'Control';
  const ctrlSel = document.createElement('select');
  for (const cu of ['Mvs', 'Nirugu']) {{
    const opt = document.createElement('option');
    opt.value = cu;
    opt.textContent = cu;
    if ((c.control || 'Mvs') === cu) opt.selected = true;
    ctrlSel.appendChild(opt);
  }}
  ctrlRow.appendChild(ctrlLbl);
  ctrlRow.appendChild(ctrlSel);
  card.appendChild(ctrlRow);

  function syncModeVisibility() {{
    const showSlots = (c.kind === 'units' || c.kind === 'ignore');
    slotsGrid.className = showSlots ? 'm-slots-grid' : 'm-slots-grid m-hidden';
    ctrlRow.className = (c.kind === 'control') ? 'm-field' : 'm-field m-hidden';
    for (const sKey of ['isol', 'init', 'medi', 'fina']) {{
      const isEmpty = !(c.forms[sKey] && c.forms[sKey].trim());
      slotInputs[sKey].className = 'm-slot-inp' + ((c.kind === 'units' && isEmpty) ? ' is-empty-slot' : '');
    }}
  }}
  syncModeVisibility();

  // Note input
  const noteRow = document.createElement('div');
  noteRow.className = 'm-field';
  const noteLbl = document.createElement('label');
  noteLbl.textContent = 'Note/备注';
  const noteInp = document.createElement('input');
  noteInp.type = 'text';
  noteInp.value = c.note || '';
  noteInp.placeholder = 'Optional note / 人工标定备注';
  noteRow.appendChild(noteLbl);
  noteRow.appendChild(noteInp);
  card.appendChild(noteRow);

  // Review checkbox
  const chkRow = document.createElement('label');
  chkRow.className = 'm-check-row';
  const chkLeft = document.createElement('span');
  chkLeft.className = 'm-chk-left';
  const chk = document.createElement('input');
  chk.type = 'checkbox';
  chk.checked = !!c.review;
  const chkTxt = document.createElement('span');
  chkTxt.textContent = 'Needs Review / 待复核';
  chkLeft.appendChild(chk);
  chkLeft.appendChild(chkTxt);
  chkRow.appendChild(chkLeft);
  card.appendChild(chkRow);

  kindSel.addEventListener('change', () => {{
    c.kind = kindSel.value;
    if (c.kind === 'control' && !c.control) {{
      c.control = ctrlSel.value || 'Mvs';
    }}
    setStatusError('');
    syncModeVisibility();
    syncCardAppearance(card, badgeWrap, c);
    updateLedger();
    persistToLocalStorage();
  }});

  for (const sKey of ['isol', 'init', 'medi', 'fina']) {{
    slotInputs[sKey].addEventListener('input', () => {{
      c.forms[sKey] = slotInputs[sKey].value.trim();
      syncModeVisibility();
      persistToLocalStorage();
    }});
    slotInputs[sKey].addEventListener('change', () => {{
      const v = slotInputs[sKey].value.trim();
      const othersEmpty = ['isol', 'init', 'medi', 'fina']
        .filter(k => k !== sKey)
        .every(k => !(c.forms[k] && c.forms[k].trim()));
      c.forms[sKey] = v;
      if (v && othersEmpty) {{
        const autoForms = derivePositionalFormsJs(v);
        for (const k of ['isol', 'init', 'medi', 'fina']) {{
          if (!c.forms[k]) {{
            c.forms[k] = autoForms[k];
            slotInputs[k].value = autoForms[k];
          }}
        }}
      }}
      if (v && c.kind === 'ignore') {{
        c.kind = 'units';
        kindSel.value = 'units';
      }}
      setStatusError('');
      syncModeVisibility();
      syncCardAppearance(card, badgeWrap, c);
      updateLedger();
      persistToLocalStorage();
    }});
  }}

  ctrlSel.addEventListener('change', () => {{
    c.control = ctrlSel.value;
    persistToLocalStorage();
  }});

  noteInp.addEventListener('input', () => {{
    c.note = noteInp.value.trim();
    persistToLocalStorage();
  }});
  noteInp.addEventListener('change', () => {{
    c.note = noteInp.value.trim();
    persistToLocalStorage();
  }});

  chk.addEventListener('change', () => {{
    c.review = chk.checked;
    syncCardAppearance(card, badgeWrap, c);
    updateLedger();
    persistToLocalStorage();
  }});

  return card;
}}

function syncGroupCardAppearance(cardEl, badgeWrap, members) {{
  badgeWrap.replaceChildren();
  const anyReview = members.some(m => !!m.review);
  const revCount = members.filter(m => !!m.review).length;
  const anyUnmapped = members.some(m => IS_PUA_PROFILE ? puaLedgerCategory(m) === 'pua_unmapped' : effectiveBucket(m) === 'unmapped_hudum');
  const anyGsub = members.some(m => !!m.gsub);
  cardEl.className = 'm-card is-group'
    + (members.length >= 4 ? ' is-group-wide' : '')
    + (anyUnmapped ? ' is-unmapped' : (anyReview ? ' is-review' : ''));

  const gBadge = document.createElement('span');
  gBadge.className = 'm-badge b-group';
  gBadge.textContent = '🔗 聚合组 · ' + members.length + ' 个字形';
  badgeWrap.appendChild(gBadge);

  const firstKind = members[0].kind || 'ignore';
  if (firstKind !== 'ignore') {{
    const mBadge = document.createElement('span');
    mBadge.className = 'm-badge b-mapped';
    mBadge.textContent = firstKind === 'control' ? 'Control' : (firstKind === 'units' ? 'Mapped' : firstKind);
    badgeWrap.appendChild(mBadge);
  }} else if (anyUnmapped) {{
    const uBadge = document.createElement('span');
    uBadge.className = 'm-badge b-unmapped';
    uBadge.textContent = '🚨 Unmapped';
    badgeWrap.appendChild(uBadge);
  }}

  if (anyGsub) {{
    const gsBadge = document.createElement('span');
    gsBadge.className = 'm-badge b-gsub';
    gsBadge.textContent = 'GSUB';
    badgeWrap.appendChild(gsBadge);
  }}
  if (anyReview) {{
    const rBadge = document.createElement('span');
    rBadge.className = 'm-badge b-review';
    rBadge.textContent = revCount === members.length ? 'Needs Review' : ('Review ' + revCount + '/' + members.length);
    badgeWrap.appendChild(rBadge);
  }}
}}

function buildGroupCardElement(group) {{
  const members = group.members;
  const lead = members[0];
  if (!lead.forms) lead.forms = {{ isol: '', init: '', medi: '', fina: '' }};
  const card = document.createElement('div');
  card.id = 'gid-group-' + group.minGid;

  const head = document.createElement('div');
  head.className = 'm-card-head';
  const gidSummary = document.createElement('span');
  gidSummary.className = 'm-gid-tag';
  const gidList = members.slice(0, 4).map(m => '#' + m.gid).join(', ');
  const gidMore = members.length > 4 ? (' +' + (members.length - 4)) : '';
  gidSummary.textContent = gidList + gidMore;
  const badgeWrap = document.createElement('div');
  badgeWrap.className = 'm-badges';
  head.appendChild(gidSummary);
  head.appendChild(badgeWrap);
  card.appendChild(head);

  syncGroupCardAppearance(card, badgeWrap, members);

  // Side-by-side Tiled SVG Thumbnail Strip/Grid — every member GID outline is 100% visible!
  const tileGrid = document.createElement('div');
  tileGrid.className = 'm-tile-grid';
  const seenSvgs = new Set();
  const tileReviewRefs = [];

  for (let i = 0; i < members.length; i++) {{
    const m = members[i];
    if (!m.forms) m.forms = {{ isol: '', init: '', medi: '', fina: '' }};
    const svgSig = m.svg ? (m.svg + '|' + (m.bbox || []).join(',')) : '';
    const isSameSvg = Boolean(svgSig && seenSvgs.has(svgSig));
    if (svgSig) seenSvgs.add(svgSig);

    const tile = document.createElement('div');
    tile.className = 'm-member-tile' + (m.review ? ' is-tile-review' : '');

    const tTop = document.createElement('div');
    tTop.className = 'm-tile-top';
    const tGid = document.createElement('span');
    tGid.className = 'm-tile-gid';
    tGid.textContent = '#' + m.gid;
    const tTags = document.createElement('span');
    tTags.className = 'm-tile-tags';
    if (isSameSvg) {{
      const sameTag = document.createElement('span');
      sameTag.className = 'm-mini-tag t-same-svg';
      sameTag.textContent = '≡同形';
      sameTag.title = '100% identical SVG outline to an earlier member / 与前序成员 SVG 轮廓完全一致';
      tTags.appendChild(sameTag);
    }}
    const revDot = document.createElement('span');
    revDot.className = m.review ? 'm-review-dot' : 'm-review-dot m-hidden';
    revDot.title = 'Needs Review / 待复核';
    tTags.appendChild(revDot);
    tileReviewRefs.push({{ tile, revDot, member: m }});
    tTop.appendChild(tGid);
    tTop.appendChild(tTags);
    tile.appendChild(tTop);

    const tSvgBox = document.createElement('div');
    tSvgBox.className = 'm-tile-svg-box';
    if (m.svg) {{
      const svgEl = document.createElementNS(SVG_NS, 'svg');
      svgEl.setAttribute('class', 'm-glyph-svg m-tile-svg');
      svgEl.setAttribute('viewBox', m.bbox.join(' '));
      const pathEl = document.createElementNS(SVG_NS, 'path');
      pathEl.setAttribute('d', m.svg);
      svgEl.appendChild(pathEl);
      tSvgBox.appendChild(svgEl);
    }} else {{
      const zero = document.createElement('span');
      zero.className = 'm-zero-ink';
      zero.textContent = '(Zero-ink)';
      tSvgBox.appendChild(zero);
    }}
    tile.appendChild(tSvgBox);

    const tName = document.createElement('div');
    tName.className = 'm-tile-name';
    const puaList = cardPuaCodepoints(m);
    const labelText = (IS_PUA_PROFILE && puaList.length > 0)
      ? (puaList[0] + (m.gname ? (' ' + m.gname) : ''))
      : (m.gname || ((m.cps && m.cps.length > 0) ? m.cps.join(',') : '(nameless)'));
    tName.textContent = labelText;
    tName.title = labelText + ((m.cps && m.cps.length > 0) ? (' · cmap: ' + m.cps.join(', ')) : '');
    tile.appendChild(tName);

    if (m.probes && m.probes.length > 0) {{
      const tProbe = document.createElement('div');
      tProbe.className = 'm-tile-probe';
      const pText = m.probes[0].text + '[' + m.probes[0].glyph_index + ']';
      tProbe.textContent = pText;
      tProbe.title = m.probes.map(p => p.text + '[' + p.glyph_index + ']').join(' · ');
      tile.appendChild(tProbe);
    }}

    if (members.length > 1) {{
      const splitBtn = document.createElement('button');
      splitBtn.type = 'button';
      splitBtn.className = 'm-split-btn';
      splitBtn.textContent = '✂️ 拆出';
      splitBtn.title = 'Detach GID #' + m.gid + ' into its own standalone card / 将此字形拆出独立编辑';
      splitBtn.addEventListener('click', () => {{
        detachedGids.add(m.gid);
        persistToLocalStorage();
        recomputeAndRender();
        showBanner(statusMsg, '✂️ 已将 GID #' + m.gid + ' 拆出为独立卡片（可随时点击「🔗 并入同映射组」恢复）。', 'info', 4000);
      }});
      tile.appendChild(splitBtn);
    }}

    tileGrid.appendChild(tile);
  }}
  card.appendChild(tileGrid);

  // Compact deduplicated review notes preview across members
  const uniqueNotes = [];
  const noteSeen = new Set();
  for (const m of members) {{
    const nt = (m.note || '').trim();
    if (nt && !noteSeen.has(nt)) {{
      noteSeen.add(nt);
      uniqueNotes.push(nt);
    }}
  }}
  if (uniqueNotes.length > 0) {{
    const nDiv = document.createElement('div');
    nDiv.className = 'm-note-box';
    const preview = uniqueNotes.slice(0, 2).join('  |  ');
    nDiv.textContent = preview + (uniqueNotes.length > 2 ? ('  (+ ' + (uniqueNotes.length - 2) + ' more notes)') : '');
    card.appendChild(nDiv);
  }}

  // Master Shared Editor — updates ALL member GIDs simultaneously
  const kindRow = document.createElement('div');
  kindRow.className = 'm-field';
  const kindLbl = document.createElement('label');
  kindLbl.textContent = 'Kind/状态';
  const kindSel = document.createElement('select');
  const kindOptions = [
    ['ignore', 'ignore / unmapped (不导出)'],
    ['units', 'units (四槽位字形单元)'],
    ['control', 'control (控制符 Mvs/Nirugu)'],
    ['silent', 'silent (静默零宽)'],
    ['passthrough', 'passthrough (原样透传)'],
    ['visible_fvs', 'visible_fvs (未消化FVS报错)'],
    ['not_def', 'not_def (缺字报错)']
  ];
  for (const [val, text] of kindOptions) {{
    const opt = document.createElement('option');
    opt.value = val;
    opt.textContent = text;
    if (lead.kind === val) opt.selected = true;
    kindSel.appendChild(opt);
  }}
  kindRow.appendChild(kindLbl);
  kindRow.appendChild(kindSel);
  card.appendChild(kindRow);

  const slotsGrid = document.createElement('div');
  slotsGrid.className = 'm-slots-grid';
  const slotDefs = [
    ['isol', 'isol (孤立)'],
    ['init', 'init (词首)'],
    ['medi', 'medi (词中)'],
    ['fina', 'fina (词尾)']
  ];
  const slotInputs = {{}};
  for (const [sKey, sLabel] of slotDefs) {{
    const cell = document.createElement('div');
    cell.className = 'm-slot-cell';
    const lbl = document.createElement('span');
    lbl.className = 'm-slot-lbl';
    lbl.textContent = sLabel;
    const inp = document.createElement('input');
    inp.type = 'text';
    inp.className = 'm-slot-inp';
    inp.setAttribute('data-slot', sKey);
    inp.value = lead.forms[sKey] || '';
    inp.placeholder = 'e.g. O:' + (sKey === 'isol' ? 'init' : (sKey === 'fina' ? 'medi' : sKey));
    slotInputs[sKey] = inp;
    cell.appendChild(lbl);
    cell.appendChild(inp);
    slotsGrid.appendChild(cell);
  }}
  card.appendChild(slotsGrid);

  const ctrlRow = document.createElement('div');
  ctrlRow.className = 'm-field';
  const ctrlLbl = document.createElement('label');
  ctrlLbl.textContent = 'Control';
  const ctrlSel = document.createElement('select');
  for (const cu of ['Mvs', 'Nirugu']) {{
    const opt = document.createElement('option');
    opt.value = cu;
    opt.textContent = cu;
    if ((lead.control || 'Mvs') === cu) opt.selected = true;
    ctrlSel.appendChild(opt);
  }}
  ctrlRow.appendChild(ctrlLbl);
  ctrlRow.appendChild(ctrlSel);
  card.appendChild(ctrlRow);

  function syncGroupModeVisibility() {{
    const k = lead.kind || 'ignore';
    const showSlots = (k === 'units' || k === 'ignore');
    slotsGrid.className = showSlots ? 'm-slots-grid' : 'm-slots-grid m-hidden';
    ctrlRow.className = (k === 'control') ? 'm-field' : 'm-field m-hidden';
    for (const sKey of ['isol', 'init', 'medi', 'fina']) {{
      const isEmpty = !(lead.forms[sKey] && lead.forms[sKey].trim());
      slotInputs[sKey].className = 'm-slot-inp' + ((k === 'units' && isEmpty) ? ' is-empty-slot' : '');
    }}
  }}
  syncGroupModeVisibility();

  const noteRow = document.createElement('div');
  noteRow.className = 'm-field';
  const noteLbl = document.createElement('label');
  noteLbl.textContent = 'Note/备注';
  const noteInp = document.createElement('input');
  noteInp.type = 'text';
  const allSameNote = members.every(m => (m.note || '') === (lead.note || ''));
  noteInp.value = allSameNote ? (lead.note || '') : '';
  noteInp.placeholder = allSameNote
    ? 'Batch note for all ' + members.length + ' GIDs / 同步写入组内全部 ' + members.length + ' 个字形备注'
    : 'Members have distinct notes — type to overwrite all ' + members.length + ' / 组内备注各异，输入将统一覆盖';
  noteRow.appendChild(noteLbl);
  noteRow.appendChild(noteInp);
  card.appendChild(noteRow);

  const chkRow = document.createElement('label');
  chkRow.className = 'm-check-row';
  const chkLeft = document.createElement('span');
  chkLeft.className = 'm-chk-left';
  const chk = document.createElement('input');
  chk.type = 'checkbox';
  const revCntInit = members.filter(m => !!m.review).length;
  chk.checked = revCntInit > 0;
  chk.indeterminate = revCntInit > 0 && revCntInit < members.length;
  const chkTxt = document.createElement('span');
  chkTxt.textContent = 'Needs Review / 待复核 (整组 ' + members.length + ' 个字形)';
  chkLeft.appendChild(chk);
  chkLeft.appendChild(chkTxt);
  chkRow.appendChild(chkLeft);
  card.appendChild(chkRow);

  kindSel.addEventListener('change', () => {{
    const nextKind = kindSel.value;
    for (const m of members) {{
      m.kind = nextKind;
      if (nextKind === 'control' && !m.control) {{
        m.control = ctrlSel.value || 'Mvs';
      }}
    }}
    setStatusError('');
    syncGroupModeVisibility();
    syncGroupCardAppearance(card, badgeWrap, members);
    updateLedger();
    persistToLocalStorage();
  }});

  for (const sKey of ['isol', 'init', 'medi', 'fina']) {{
    slotInputs[sKey].addEventListener('input', () => {{
      const v = slotInputs[sKey].value.trim();
      for (const m of members) {{
        m.forms[sKey] = v;
      }}
      syncGroupModeVisibility();
      persistToLocalStorage();
    }});
    slotInputs[sKey].addEventListener('change', () => {{
      const v = slotInputs[sKey].value.trim();
      const othersEmpty = ['isol', 'init', 'medi', 'fina']
        .filter(k => k !== sKey)
        .every(k => !(lead.forms[k] && lead.forms[k].trim()));
      let autoForms = null;
      if (v && othersEmpty) {{
        autoForms = derivePositionalFormsJs(v);
      }}
      for (const m of members) {{
        m.forms[sKey] = v;
        if (autoForms) {{
          for (const k of ['isol', 'init', 'medi', 'fina']) {{
            if (!m.forms[k]) m.forms[k] = autoForms[k];
          }}
        }}
        if (v && m.kind === 'ignore') {{
          m.kind = 'units';
        }}
      }}
      if (autoForms) {{
        for (const k of ['isol', 'init', 'medi', 'fina']) {{
          if (!slotInputs[k].value.trim() && autoForms[k]) {{
            slotInputs[k].value = autoForms[k];
          }}
        }}
      }}
      if (v && kindSel.value === 'ignore') {{
        kindSel.value = 'units';
      }}
      setStatusError('');
      syncGroupModeVisibility();
      syncGroupCardAppearance(card, badgeWrap, members);
      updateLedger();
      persistToLocalStorage();
    }});
  }}

  ctrlSel.addEventListener('change', () => {{
    const val = ctrlSel.value;
    for (const m of members) {{
      m.control = val;
    }}
    persistToLocalStorage();
  }});

  function syncBatchNote() {{
    const val = noteInp.value.trim();
    for (const m of members) {{
      m.note = val;
    }}
    persistToLocalStorage();
  }}
  noteInp.addEventListener('input', syncBatchNote);
  noteInp.addEventListener('change', syncBatchNote);

  chk.addEventListener('change', () => {{
    chk.indeterminate = false;
    const nextRev = chk.checked;
    for (const ref of tileReviewRefs) {{
      ref.member.review = nextRev;
      ref.tile.className = 'm-member-tile' + (nextRev ? ' is-tile-review' : '');
      ref.revDot.className = nextRev ? 'm-review-dot' : 'm-review-dot m-hidden';
    }}
    syncGroupCardAppearance(card, badgeWrap, members);
    updateLedger();
    persistToLocalStorage();
  }});

  return card;
}}

function renderPage() {{
  const pageSize = Number(pageSizeSel.value) || 120;
  const totalItems = displayItems.length;
  const totalGids = filteredList.length;
  const totalPages = Math.max(1, Math.ceil(totalItems / pageSize));
  if (currentPage >= totalPages) currentPage = totalPages - 1;
  if (currentPage < 0) currentPage = 0;

  const start = currentPage * pageSize;
  const end = Math.min(totalItems, start + pageSize);

  grid.replaceChildren();
  const frag = document.createDocumentFragment();
  for (let i = start; i < end; i++) {{
    const item = displayItems[i];
    if (item.type === 'group') {{
      frag.appendChild(buildGroupCardElement(item));
    }} else {{
      frag.appendChild(buildCardElement(item.card));
    }}
  }}
  grid.appendChild(frag);

  if (totalItems === 0) {{
    pagerInfo.textContent = 'Showing 0 matching GIDs / 无匹配字形';
  }} else if (viewMode === 'grouped') {{
    pagerInfo.textContent = 'Showing ' + (start + 1) + '–' + end + ' of ' + totalItems + ' grouped cards (covering ' + totalGids + ' GIDs · 方式 A 导出展开为逐 GID 规则)';
  }} else {{
    pagerInfo.textContent = 'Showing ' + (start + 1) + '–' + end + ' of ' + totalGids + ' matching GIDs (Strict per-GID cards)';
  }}
  pageIndicator.textContent = 'Page ' + (currentPage + 1) + ' / ' + totalPages;
  prevPageBtn.disabled = currentPage <= 0;
  nextPageBtn.disabled = currentPage + 1 >= totalPages;
}}

function syncViewButtons() {{
  viewGroupedBtn.className = 'm-view-btn' + (viewMode === 'grouped' ? ' is-active' : '');
  viewPerGidBtn.className = 'm-view-btn' + (viewMode === 'per_gid' ? ' is-active' : '');
}}

function recomputeAndRender() {{
  const mode = filterMode.value;
  const sort = sortMode.value;
  const q = searchBox.value.trim().toLowerCase();

  filteredList = CARDS.filter(c => matchesFilter(c, mode) && matchesQuery(c, q));
  displayItems = buildDisplayItems(filteredList, viewMode);

  if (sort === 'by_unit') {{
    displayItems.sort((a, b) => {{
      if (a.sortUnit < b.sortUnit) return -1;
      if (a.sortUnit > b.sortUnit) return 1;
      return a.minGid - b.minGid;
    }});
  }} else {{
    displayItems.sort((a, b) => a.minGid - b.minGid);
  }}

  syncViewButtons();
  updateLedger();
  renderPage();
}}

function isPuaCodepointStr(s) {{
  const hex = s.replace(/^U\+/i, '').replace(/^0x/i, '');
  const cp = parseInt(hex, 16);
  return !Number.isNaN(cp) && cp >= 0xE000 && cp <= 0xF8FF;
}}

function isHudumControlCpStr(s) {{
  const hex = s.replace(/^U\+/i, '').replace(/^0x/i, '');
  const cp = parseInt(hex, 16);
  return !Number.isNaN(cp) && (
    (cp >= 0x180A && cp <= 0x180F) || cp === 0x200C || cp === 0x200D || cp === 0x202F || cp === 0x25CC
  );
}}

function buildExportProfileResult() {{
  const exportedRules = [];
  let pendingReviews = 0;
  const ordered = [...CARDS].sort((a, b) => a.gid - b.gid);
  for (const c of ordered) {{
    if (!c.kind || c.kind === 'ignore') continue;
    const f = c.forms || {{ isol: '', init: '', medi: '', fina: '' }};
    if (c.kind === 'units') {{
      for (const sKey of ['isol', 'init', 'medi', 'fina']) {{
        if (!(f[sKey] && f[sKey].trim())) {{
          return {{
            ok: false,
            gid: c.gid,
            gname: c.gname || 'nameless',
            slot: sKey,
            error: 'GID #' + c.gid + ' (' + (c.gname || 'nameless') + ') has Kind="units" but empty "' + sKey + '" slot! All 4 slots (isol/init/medi/fina) must be filled. / GID #' + c.gid + ' 的 "' + sKey + '" 槽位为空，四槽位均须填写！'
          }};
        }}
      }}
    }}

    let rnames = Array.isArray(c.rnames) ? [...c.rnames] : [];
    let probes = Array.isArray(c.probes) ? [...c.probes] : [];
    let codepoints = [];
    if (PROFILE_META.encoding_class === 'pua') {{
      // Strictly export ONLY Private Use Area codepoints (`U+E000..=U+F8FF`) for `encoding_class: "pua"`,
      // stripping non-PUA cmap aliases, font-specific glyph names, probes, and raw GID matchers so a single
      // PUA profile works identically across pure PUA, subset, and dual-encoded fonts!
      rnames = [];
      probes = [];
      codepoints = cardPuaCodepoints(c);
      if (codepoints.length === 0) {{
        return {{
          ok: false,
          gid: c.gid,
          gname: c.gname || 'nameless',
          slot: 'codepoints',
          error: 'GID #' + c.gid + ' (' + (c.gname || 'nameless') + ') has no PUA codepoint (U+E000..U+F8FF) and cannot be exported in an encoding_class="pua" profile (set Kind to "ignore"). / GID #' + c.gid + ' 无私用区码位，不可导出至 PUA 配置（请设为 ignore）！'
        }};
      }}
    }} else if (PROFILE_META.encoding_class === 'unicode') {{
      if (rnames.length === 0 && probes.length === 0 && Array.isArray(c.cps)) {{
        codepoints = c.cps.filter(cp => !isPuaCodepointStr(cp) && isHudumControlCpStr(cp));
      }}
    }} else if (Array.isArray(c.cps)) {{
      codepoints = [...c.cps];
    }}

    const rule = {{ kind: c.kind }};
    if (c.kind === 'units') {{
      rule.forms = {{
        isol: f.isol.trim(),
        init: f.init.trim(),
        medi: f.medi.trim(),
        fina: f.fina.trim()
      }};
    }} else if (c.kind === 'control') {{
      rule.control = (c.control && c.control.trim()) ? c.control.trim() : 'Mvs';
    }}
    if (rnames.length > 0) rule.glyph_names = rnames;
    if (codepoints.length > 0) rule.codepoints = codepoints;
    if (probes.length > 0) rule.probes = probes;
    if (rnames.length === 0 && codepoints.length === 0 && probes.length === 0) {{
      rule.gid = c.gid;
    }}
    if (c.review) {{
      rule.review = true;
      pendingReviews++;
    }}
    if (c.note && c.note.trim()) {{
      rule.note = c.note.trim();
    }}
    exportedRules.push(rule);
  }}

  const outProfile = {{
    schema: PROFILE_META.schema || 'mongol-font-shaper-profile-v1',
    id: PROFILE_META.id || 'draft',
    description: PROFILE_META.description || '',
    encoding_class: PROFILE_META.encoding_class || 'unicode',
    language: PROFILE_META.language || 'mn',
    rules: exportedRules
  }};
  if (Array.isArray(PROFILE_META.overrides) && PROFILE_META.overrides.length > 0) {{
    outProfile.overrides = PROFILE_META.overrides;
  }}
  return {{
    ok: true,
    profile: outProfile,
    jsonText: JSON.stringify(outProfile, null, 2) + '\n',
    ruleCount: exportedRules.length,
    pendingReviews
  }};
}}

function focusBrokenGid(gid) {{
  filterMode.value = 'all_gids';
  searchBox.value = '#' + gid;
  currentPage = 0;
  recomputeAndRender();
}}

function openIoDrawer() {{
  const snap = persistToLocalStorage();
  const built = buildExportProfileResult();
  showBanner(modalStatusMsg, '', 'info', 0);
  if (!built.ok) {{
    exportSummaryLine.textContent = '⚠️ 存在未填满的四槽位规则，补全后可生成完整 JSON';
    exportJsonArea.value = '// ' + built.error;
    showBanner(modalStatusMsg, built.error, 'error', 0);
  }} else {{
    exportSummaryLine.textContent = '导出当前完整 FontProfile JSON（共 ' + built.ruleCount + ' 条规则 · ' + built.pendingReviews + ' 条待复核 · ' + snap.edit_count + ' 项本地修改）';
    exportJsonArea.value = built.jsonText;
  }}
  ioDrawer.className = 'm-modal-backdrop';
}}

function closeIoDrawer() {{
  ioDrawer.className = 'm-modal-backdrop m-hidden';
}}

async function copyExportJson() {{
  const built = buildExportProfileResult();
  if (!built.ok) {{
    showBanner(modalStatusMsg, built.error, 'error', 0);
    focusBrokenGid(built.gid);
    return;
  }}
  exportJsonArea.value = built.jsonText;
  let copied = false;
  if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {{
    try {{
      await navigator.clipboard.writeText(built.jsonText);
      copied = true;
    }} catch (_e) {{
      copied = false;
    }}
  }}
  if (!copied) {{
    exportJsonArea.focus();
    exportJsonArea.select();
    try {{
      copied = document.execCommand('copy');
    }} catch (_e) {{
      copied = false;
    }}
  }}
  if (copied) {{
    showBanner(modalStatusMsg, '✅ 已一键复制完整 JSON 到剪贴板！（共 ' + built.ruleCount + ' 条规则，' + built.jsonText.length + ' 字符）', 'ok', 0);
    showBanner(statusMsg, '✅ 已复制完整 JSON 到剪贴板！可直接粘贴保存至 *.profile.json', 'ok', 5000);
  }} else {{
    exportJsonArea.focus();
    exportJsonArea.select();
    showBanner(modalStatusMsg, '已全选下方文本框，请按 ⌘C / Ctrl+C 复制完整 JSON。', 'info', 0);
  }}
}}

async function safeDownloadExportJson() {{
  persistToLocalStorage();
  const built = buildExportProfileResult();
  if (!built.ok) {{
    showBanner(modalStatusMsg, built.error, 'error', 0);
    focusBrokenGid(built.gid);
    return;
  }}
  const fileName = (built.profile.id || 'draft') + '.profile.json';
  if (typeof window.showSaveFilePicker === 'function') {{
    try {{
      const handle = await window.showSaveFilePicker({{
        suggestedName: fileName,
        types: [{{ description: 'FontProfile JSON', accept: {{ 'application/json': ['.json'] }} }}]
      }});
      const writable = await handle.createWritable();
      await writable.write(built.jsonText);
      await writable.close();
      showBanner(modalStatusMsg, '💾 已通过系统文件选择器直接写入磁盘：' + fileName, 'ok', 0);
      showBanner(statusMsg, '💾 已写入磁盘文件：' + fileName, 'ok', 5000);
      return;
    }} catch (err) {{
      if (err && err.name === 'AbortError') return;
    }}
  }}

  // macOS WKWebView `file://` safe download: `blob:` object URLs produce `blob:null/...`
  // which WebKit's out-of-process downloader writes as a 0-byte file! Embedding the UTF-8 payload
  // directly inside a `data:application/json;charset=utf-8,` URI writes full bytes even on `file://`.
  const dataUri = 'data:application/json;charset=utf-8,' + encodeURIComponent(built.jsonText);
  const a = document.createElement('a');
  a.href = dataUri;
  a.download = fileName;
  a.rel = 'noopener';
  downloadSandbox.replaceChildren(a);
  a.click();
  setTimeout(() => {{
    if (a.parentNode === downloadSandbox) downloadSandbox.replaceChildren();
  }}, 1000);
  showBanner(modalStatusMsg, '⬇️ 已通过内联 UTF-8 Data URI 触发下载 ' + fileName + '（若内嵌视图限制下载，请点击左侧「📋 一键复制完整 JSON」）。', 'info', 0);
}}

async function handleExplicitSave() {{
  // Flush any active focused element value first.
  const active = document.activeElement;
  if (active && (active.tagName === 'INPUT' || active.tagName === 'SELECT' || active.tagName === 'TEXTAREA') && active !== searchBox && active !== importJsonArea && active !== exportJsonArea) {{
    active.dispatchEvent(new Event('change'));
  }}
  const snap = persistToLocalStorage();
  recomputeAndRender();
  const built = buildExportProfileResult();

  if (SAVE_TOKEN) {{
    if (!built.ok) {{
      showBanner(statusMsg, '✅ 草稿已保存至浏览器本地缓存 (' + snap.edit_count + ' 项修改)，但暂无法直写磁盘 JSON：' + built.error, 'error', 0);
      focusBrokenGid(built.gid);
      return;
    }}
    try {{
      const resp = await fetch('/api/save', {{
        method: 'POST',
        headers: {{
          'Content-Type': 'application/json',
          'X-Calibration-Token': SAVE_TOKEN
        }},
        body: JSON.stringify({{ profile: built.profile, state: snap }})
      }});
      const data = await resp.json().catch(() => ({{}}));
      if (!resp.ok || !data.ok) {{
        showBanner(statusMsg, '⚠️ 本地浏览器缓存已保存 (' + snap.edit_count + ' 项修改)，但写入磁盘失败：' + (data.error || resp.statusText), 'error', 0);
        return;
      }}
      updateSavePill(snap.edit_count, snap.time_hms, '💾 已写入磁盘与本地缓存');
      showBanner(statusMsg, '💾 已直接写入磁盘 JSON 文件与 .state.json 快照！(' + snap.edit_count + ' 项修改 · ' + snap.time_hms + ')', 'ok', 6000);
      return;
    }} catch (_netErr) {{
      showBanner(statusMsg, '✅ 已保存至浏览器本地缓存 (' + snap.edit_count + ' 项修改 · ' + snap.time_hms + ')；本地服务连接已断开，请使用「📄 导出 / 复制 JSON」落盘。', 'info', 6000);
      openIoDrawer();
      return;
    }}
  }}

  if (!built.ok) {{
    showBanner(statusMsg, '✅ 已保存本地草稿进度！刷新不会丢失 (' + snap.edit_count + ' 项修改 · ' + snap.time_hms + ')；注意：' + built.error, 'error', 0);
    focusBrokenGid(built.gid);
    return;
  }}

  if (typeof window.showSaveFilePicker === 'function' && window.location.protocol !== 'file:') {{
    await safeDownloadExportJson();
    return;
  }}

  showBanner(statusMsg, '✅ 已保存！刷新或重开页面不会丢失 (' + snap.edit_count + ' 项修改 · ' + snap.time_hms + ')', 'ok', 6000);
  openIoDrawer();
}}

function findMatchingCardsForImportedRule(rule) {{
  const out = [];
  const seen = new Set();
  function addCard(c) {{
    if (c && !seen.has(c.gid)) {{
      seen.add(c.gid);
      out.push(c);
    }}
  }}
  if (IS_PUA_PROFILE && Array.isArray(rule.codepoints) && rule.codepoints.some(isPuaCodepointStr)) {{
    for (const cpStr of rule.codepoints) {{
      if (isPuaCodepointStr(cpStr)) {{
        const list = CP_TO_CARDS.get(String(cpStr).toUpperCase()) || [];
        for (const c of list) addCard(c);
      }}
    }}
    return out;
  }}
  if (typeof rule.gid === 'number' && GID_TO_CARD.has(rule.gid)) {{
    addCard(GID_TO_CARD.get(rule.gid));
  }}
  if (Array.isArray(rule.glyph_names)) {{
    for (const gn of rule.glyph_names) {{
      const gids = GNAME_TO_GIDS.get(gn);
      if (gids) {{
        for (const g of gids) addCard(GID_TO_CARD.get(g));
      }}
    }}
  }}
  if (out.length === 0 && Array.isArray(rule.probes) && rule.probes.length > 0) {{
    for (const p of rule.probes) {{
      for (let i = 0; i < CARDS.length; i++) {{
        const c = CARDS[i];
        if (Array.isArray(c.probes) && c.probes.some(cp => cp.text === p.text && cp.glyph_index === p.glyph_index)) {{
          addCard(c);
        }}
      }}
    }}
  }}
  if (out.length === 0 && Array.isArray(rule.codepoints) && rule.codepoints.length > 0) {{
    for (const cpStr of rule.codepoints) {{
      const list = CP_TO_CARDS.get(String(cpStr).toUpperCase()) || [];
      for (const c of list) addCard(c);
    }}
  }}
  return out;
}}

function applyImportedJsonText(rawText) {{
  const trimmed = (rawText || '').trim();
  if (!trimmed) {{
    showBanner(modalStatusMsg, '请先选择 JSON 文件或粘贴 JSON 内容。 / Please select a JSON file or paste JSON text first.', 'error', 0);
    return;
  }}
  let parsed;
  try {{
    parsed = JSON.parse(trimmed);
  }} catch (e) {{
    showBanner(modalStatusMsg, 'JSON 解析失败 / Invalid JSON: ' + e.message, 'error', 0);
    return;
  }}

  // Case 1: Full FontProfile JSON (contains `rules` array)
  if (parsed && Array.isArray(parsed.rules)) {{
    for (let i = 0; i < parsed.rules.length; i++) {{
      const r = parsed.rules[i];
      if (r && r.kind === 'units') {{
        const f = r.forms || {{}};
        for (const sKey of ['isol', 'init', 'medi', 'fina']) {{
          if (!(typeof f[sKey] === 'string' && f[sKey].trim())) {{
            showBanner(modalStatusMsg, '导入失败：第 ' + (i + 1) + ' 条 units 规则缺少非空 "' + sKey + '" 槽位！', 'error', 0);
            return;
          }}
        }}
      }}
    }}
    // Reset Hudum cards to ignore first so deleted rules in a full profile import are respected,
    // then overlay every imported rule.
    for (let i = 0; i < CARDS.length; i++) {{
      CARDS[i].kind = 'ignore';
      CARDS[i].review = false;
    }}
    let matched = 0;
    for (const r of parsed.rules) {{
      const cards = findMatchingCardsForImportedRule(r);
      for (const card of cards) {{
        card.kind = r.kind || 'units';
        if (card.kind === 'units' && r.forms) {{
          card.forms = {{
            isol: r.forms.isol.trim(),
            init: r.forms.init.trim(),
            medi: r.forms.medi.trim(),
            fina: r.forms.fina.trim()
          }};
        }} else if (card.kind === 'control') {{
          card.control = (r.control || 'Mvs').trim();
        }}
        card.review = !!r.review;
        card.note = typeof r.note === 'string' ? r.note : '';
        matched++;
      }}
    }}
    const snap = persistToLocalStorage();
    recomputeAndRender();
    openIoDrawer();
    showBanner(modalStatusMsg, '✅ 成功导入 FontProfile：匹配更新 ' + matched + ' 条字形规则（当前共 ' + snap.edit_count + ' 项修改已存入本地缓存）！', 'ok', 0);
    showBanner(statusMsg, '✅ 已导入并保存 ' + matched + ' 条规则映射！', 'ok', 5000);
    return;
  }}

  // Case 2: State diff snapshot (contains `edits` map or direct GID map)
  const editsMap = (parsed && typeof parsed === 'object' && parsed.edits && typeof parsed.edits === 'object')
    ? parsed.edits
    : (parsed && typeof parsed === 'object' ? parsed : null);
  if (editsMap) {{
    let count = 0;
    const fpMismatch = Boolean(
      parsed && typeof parsed === 'object' && parsed.font_fingerprint && PROFILE_META.font_fingerprint
      && parsed.font_fingerprint !== PROFILE_META.font_fingerprint
    );
    for (const [gidStr, ed] of Object.entries(editsMap)) {{
      const gidNum = Number(gidStr);
      let card = (!fpMismatch && Number.isInteger(gidNum)) ? GID_TO_CARD.get(gidNum) : null;
      if (ed && ed.pua_cp) {{
        const normPua = String(ed.pua_cp).toUpperCase();
        const cardPuas = card ? cardPuaCodepoints(card).map(s => s.toUpperCase()) : [];
        if (!card || !cardPuas.includes(normPua)) {{
          card = CP_TO_CARD.get(normPua) || null;
        }}
      }} else if (card && ed && ed.gname && card.gname && ed.gname !== card.gname) {{
        const g = GNAME_TO_GID.get(ed.gname);
        card = g !== undefined ? GID_TO_CARD.get(g) : null;
      }} else if (!card && ed && ed.gname) {{
        const g = GNAME_TO_GID.get(ed.gname);
        if (g !== undefined) card = GID_TO_CARD.get(g);
      }}
      if (card && applyCardEditObject(card, ed)) count++;
    }}
    if (parsed && Array.isArray(parsed.detached_gids)) {{
      detachedGids.clear();
      for (const dg of parsed.detached_gids) {{
        const n = Number(dg);
        if (Number.isInteger(n) && GID_TO_CARD.has(n)) detachedGids.add(n);
      }}
    }}
    const snap = persistToLocalStorage();
    recomputeAndRender();
    openIoDrawer();
    showBanner(modalStatusMsg, '✅ 成功导入进度快照：恢复 ' + count + ' 项字形修改（共 ' + snap.edit_count + ' 项修改已存入本地缓存）！', 'ok', 0);
    showBanner(statusMsg, '✅ 已导入并恢复 ' + count + ' 项本地进度修改！', 'ok', 5000);
    return;
  }}

  showBanner(modalStatusMsg, '未识别的 JSON 结构（需要包含 rules 数组或 edits 字典）。', 'error', 0);
}}

viewGroupedBtn.addEventListener('click', () => {{
  if (viewMode === 'grouped') return;
  viewMode = 'grouped';
  currentPage = 0;
  recomputeAndRender();
}});
viewPerGidBtn.addEventListener('click', () => {{
  if (viewMode === 'per_gid') return;
  viewMode = 'per_gid';
  currentPage = 0;
  recomputeAndRender();
}});

document.getElementById('regroupBtn').addEventListener('click', () => {{
  const active = document.activeElement;
  if (active && (active.tagName === 'INPUT' || active.tagName === 'SELECT' || active.tagName === 'TEXTAREA') && active !== searchBox && active !== importJsonArea && active !== exportJsonArea) {{
    active.dispatchEvent(new Event('change'));
  }}
  persistToLocalStorage();
  recomputeAndRender();
  showBanner(statusMsg, '🔄 已按当前四槽位映射重新归组。 / Regrouped by current 4-slot mappings.', 'info', 3000);
}});

document.getElementById('toggleOrient').addEventListener('click', (e) => {{
  document.body.classList.toggle('vertical');
  const isV = document.body.classList.contains('vertical');
  e.currentTarget.textContent = isV
    ? 'Orientation: Vertical (90° CW) / 方向：竖排蒙文'
    : 'Orientation: Horizontal / 方向：横排原始坐标';
}});

document.getElementById('saveBtn').addEventListener('click', () => {{ handleExplicitSave(); }});
document.getElementById('exportBtn').addEventListener('click', () => {{ openIoDrawer(); }});
document.getElementById('closeIoBtn').addEventListener('click', () => {{ closeIoDrawer(); }});
ioDrawer.addEventListener('click', (e) => {{
  if (e.target === ioDrawer) closeIoDrawer();
}});
document.getElementById('copyJsonBtn').addEventListener('click', () => {{ copyExportJson(); }});
document.getElementById('downloadJsonBtn').addEventListener('click', () => {{ safeDownloadExportJson(); }});

importFileInput.addEventListener('change', () => {{
  const f = importFileInput.files && importFileInput.files[0];
  if (!f) return;
  const reader = new FileReader();
  reader.onload = () => {{
    importJsonArea.value = typeof reader.result === 'string' ? reader.result : '';
    showBanner(modalStatusMsg, '已读取文件 ' + f.name + '，请点击「📥 应用导入的 JSON」生效。', 'info', 0);
  }};
  reader.readAsText(f);
}});
document.getElementById('applyImportBtn').addEventListener('click', () => {{
  applyImportedJsonText(importJsonArea.value);
}});

document.getElementById('resetDraftBtn').addEventListener('click', () => {{
  const snap = buildDiffSnapshot();
  if (snap.edit_count === 0 && snap.detached_gids.length === 0) {{
    showBanner(statusMsg, '当前没有任何未重置的本地草稿修改。 / No local draft edits to reset.', 'info', 3500);
    return;
  }}
  resetConfirmBar.className = 'm-confirm-bar';
}});
document.getElementById('confirmResetNoBtn').addEventListener('click', () => {{
  resetConfirmBar.className = 'm-confirm-bar m-hidden';
}});
document.getElementById('confirmResetYesBtn').addEventListener('click', () => {{
  for (let i = 0; i < CARDS.length; i++) {{
    const c = CARDS[i];
    const base = INITIAL_MAP.get(c.gid);
    if (base) {{
      c.kind = base.kind;
      c.forms = {{ ...base.forms }};
      c.control = base.control;
      c.note = base.note;
      c.review = base.review;
    }}
  }}
  detachedGids.clear();
  try {{ localStorage.removeItem(STORAGE_KEY); }} catch (_e) {{}}
  resetConfirmBar.className = 'm-confirm-bar m-hidden';
  updateSavePill(0, '', '');
  recomputeAndRender();
  showBanner(statusMsg, '🗑️ 已清空本地草稿缓存并恢复初始状态。 / Local draft cleared and restored to initial state.', 'info', 4000);
}});

// Intercept Cmd+S / Ctrl+S globally so browser "Save Webpage" never corrupts or discards JS state!
document.addEventListener('keydown', (e) => {{
  if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key && e.key.toLowerCase() === 's') {{
    e.preventDefault();
    e.stopPropagation();
    handleExplicitSave();
    return;
  }}
  if (e.key === 'Escape' && !ioDrawer.classList.contains('m-hidden')) {{
    e.preventDefault();
    closeIoDrawer();
  }}
}});

filterMode.addEventListener('change', () => {{ currentPage = 0; recomputeAndRender(); }});
sortMode.addEventListener('change', () => {{ currentPage = 0; recomputeAndRender(); }});
pageSizeSel.addEventListener('change', () => {{ currentPage = 0; renderPage(); }});
searchBox.addEventListener('input', () => {{ currentPage = 0; recomputeAndRender(); }});

prevPageBtn.addEventListener('click', () => {{
  if (currentPage > 0) {{
    currentPage--;
    renderPage();
    window.scrollTo({{ top: 0, behavior: 'smooth' }});
  }}
}});

nextPageBtn.addEventListener('click', () => {{
  currentPage++;
  renderPage();
  window.scrollTo({{ top: 0, behavior: 'smooth' }});
}});

restoreFromLocalStorage();
recomputeAndRender();
</script>
</body>
</html>
"#
    ))
}

/// Zero-dependency localhost (`127.0.0.1`) HTTP calibration server for `init-map --serve`.
///
/// Serves the interactive calibration studio at `GET /` and writes validated [`FontProfile`]
/// updates + `.state.json` snapshots (plus optional static `--html` updates) directly to disk
/// on `POST /api/save`.
///
/// 零外部依赖的本地回环（`127.0.0.1`）HTTP 标定直写服务（`init-map --serve`）。
pub struct CalibrationServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    font_bytes: Vec<u8>,
    face_index: u32,
    font: Font,
    current_profile: FontProfile,
    output_json_path: PathBuf,
    state_json_path: PathBuf,
    html_out_path: Option<PathBuf>,
    save_token: String,
}

impl CalibrationServer {
    const MAX_HEADER_BYTES: usize = 16 * 1024;
    const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

    /// Bind strictly to `127.0.0.1:<port>` (`port = 0` selects an OS-assigned ephemeral port).
    /// 严格绑定至本地回环地址 `127.0.0.1:<port>`（传入 `0` 则由操作系统分配临时空闲端口）。
    pub fn bind(
        port: u16,
        font_bytes: Vec<u8>,
        face_index: u32,
        initial_profile: FontProfile,
        output_json_path: PathBuf,
        html_out_path: Option<PathBuf>,
    ) -> Result<Self, Error> {
        let font = Font::new(font_bytes.clone(), face_index).ok_or_else(|| {
            Error::InvalidFont(format!(
                "failed to parse font for CalibrationServer at face index {face_index}"
            ))
        })?;
        // Validate initial profile before serving.
        compile_profile_for_font(&font, &initial_profile)?;

        // Security: strictly bind ONLY to IPv4 loopback `127.0.0.1`, never `0.0.0.0`.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let local_addr = listener.local_addr()?;
        let state_json_path = derive_state_json_path(&output_json_path);
        let save_token = generate_ephemeral_hex_token();

        Ok(Self {
            listener,
            local_addr,
            font_bytes,
            face_index,
            font,
            current_profile: initial_profile,
            output_json_path,
            state_json_path,
            html_out_path,
            save_token,
        })
    }

    /// Bound `127.0.0.1:<port>` address.
    /// 返回实际监听的 `127.0.0.1:<port>` 地址。
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Ephemeral CSRF/session token required in `X-Calibration-Token` on `POST /api/save`.
    /// `POST /api/save` 所需的进程级临时随机防伪令牌。
    pub fn save_token(&self) -> &str {
        &self.save_token
    }

    /// Derived `.state.json` snapshot path written alongside `output_json_path`.
    /// 与输出配置同目录伴生保存的 `.state.json` 草稿快照路径。
    pub fn state_json_path(&self) -> &Path {
        &self.state_json_path
    }

    /// Serve incoming HTTP connections until `stop` becomes `true` (or indefinitely when `None`).
    /// 持续处理本地 HTTP 请求，直至 `stop` 置为 `true`（若为 `None` 则常驻运行直至进程终止）。
    pub fn serve_until(&mut self, stop: Option<&AtomicBool>) -> Result<(), Error> {
        self.listener.set_nonblocking(stop.is_some())?;
        loop {
            if stop.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
                break;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if stop.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
                        break;
                    }
                    let _ = stream.set_nonblocking(false);
                    let _ = self.handle_connection(stream);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(Error::Io(err)),
            }
        }
        Ok(())
    }

    fn handle_connection(&mut self, mut stream: TcpStream) -> Result<(), Error> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

        let Some(req) =
            read_http_request(&mut stream, Self::MAX_HEADER_BYTES, Self::MAX_BODY_BYTES)
        else {
            return write_http_json(
                &mut stream,
                "400 Bad Request",
                r#"{"ok":false,"error":"malformed or oversized HTTP request"}"#,
            );
        };

        let port = self.local_addr.port();
        if !is_allowed_loopback_host(req.headers.get("host").map(String::as_str), port) {
            return write_http_json(
                &mut stream,
                "403 Forbidden",
                r#"{"ok":false,"error":"forbidden Host header"}"#,
            );
        }

        // Strict HTTP method allow-list: only GET and POST are permitted.
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/" | "/index.html") => {
                let nonce = generate_ephemeral_hex_token();
                let html = render_calibration_html_with_options(
                    &self.font_bytes,
                    self.face_index,
                    &self.current_profile,
                    Some(&self.save_token),
                    Some(&nonce),
                )?;
                write_http_html(&mut stream, &html, &nonce)
            }
            ("GET", "/api/status") => {
                #[derive(Serialize)]
                struct StatusResp<'a> {
                    ok: bool,
                    profile_id: &'a str,
                    rules: usize,
                    pending_review: usize,
                }
                let body = serde_json::to_string(&StatusResp {
                    ok: true,
                    profile_id: &self.current_profile.id,
                    rules: self.current_profile.rules.len(),
                    pending_review: self.current_profile.pending_review_count(),
                })?;
                write_http_json(&mut stream, "200 OK", &body)
            }
            ("POST", "/api/save") => self.handle_post_save(&mut stream, &req),
            ("GET" | "POST", _) => write_http_json(
                &mut stream,
                "404 Not Found",
                r#"{"ok":false,"error":"not found"}"#,
            ),
            _ => write_http_json(
                &mut stream,
                "405 Method Not Allowed",
                r#"{"ok":false,"error":"method not allowed"}"#,
            ),
        }
    }

    fn handle_post_save(
        &mut self,
        stream: &mut TcpStream,
        req: &ParsedHttpRequest,
    ) -> Result<(), Error> {
        let port = self.local_addr.port();
        if let Some(origin) = req.headers.get("origin") {
            if !is_allowed_loopback_origin(origin, port) {
                return write_http_json(
                    stream,
                    "403 Forbidden",
                    r#"{"ok":false,"error":"forbidden Origin header"}"#,
                );
            }
        }

        let provided_tok = req
            .headers
            .get("x-calibration-token")
            .map(String::as_str)
            .unwrap_or("");
        if !constant_time_eq(provided_tok, &self.save_token) {
            return write_http_json(
                stream,
                "403 Forbidden",
                r#"{"ok":false,"error":"missing or invalid X-Calibration-Token"}"#,
            );
        }

        let ctype = req
            .headers
            .get("content-type")
            .map(String::as_str)
            .unwrap_or("");
        if !ctype.to_ascii_lowercase().starts_with("application/json") {
            return write_http_json(
                stream,
                "400 Bad Request",
                r#"{"ok":false,"error":"Content-Type must be application/json"}"#,
            );
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum SavePayload {
            Wrapped {
                profile: FontProfile,
                #[serde(default)]
                state: Option<serde_json::Value>,
            },
            Direct(FontProfile),
        }

        let parsed: SavePayload = match serde_json::from_slice(&req.body) {
            Ok(p) => p,
            Err(err) => {
                let resp = serde_json::json!({
                    "ok": false,
                    "error": format!("invalid JSON payload: {err}")
                });
                return write_http_json(stream, "400 Bad Request", &resp.to_string());
            }
        };

        let (new_profile, state_val) = match parsed {
            SavePayload::Wrapped { profile, state } => (profile, state),
            SavePayload::Direct(profile) => (profile, None),
        };

        if let Err(err) = compile_profile_for_font(&self.font, &new_profile) {
            let resp = serde_json::json!({
                "ok": false,
                "error": format!("profile validation failed: {err}")
            });
            return write_http_json(stream, "400 Bad Request", &resp.to_string());
        }

        let profile_json = format!("{}\n", new_profile.to_json_pretty()?);
        atomic_write_bytes(&self.output_json_path, profile_json.as_bytes())?;

        let snapshot_json = match state_val {
            Some(v) => format!("{}\n", serde_json::to_string_pretty(&v)?),
            None => {
                let fallback = serde_json::json!({
                    "version": 2,
                    "profile_id": new_profile.id,
                    "rules": new_profile.rules.len(),
                    "pending_review": new_profile.pending_review_count(),
                });
                format!("{}\n", serde_json::to_string_pretty(&fallback)?)
            }
        };
        atomic_write_bytes(&self.state_json_path, snapshot_json.as_bytes())?;

        self.current_profile = new_profile;

        let mut html_updated = false;
        if let Some(html_path) = &self.html_out_path {
            let updated_html =
                render_calibration_html(&self.font_bytes, self.face_index, &self.current_profile)?;
            atomic_write_bytes(html_path, updated_html.as_bytes())?;
            html_updated = true;
        }

        let resp = serde_json::json!({
            "ok": true,
            "rules": self.current_profile.rules.len(),
            "pending_review": self.current_profile.pending_review_count(),
            "html_updated": html_updated,
        });
        write_http_json(stream, "200 OK", &resp.to_string())
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request(
    stream: &mut TcpStream,
    max_header_bytes: usize,
    max_body_bytes: usize,
) -> Option<ParsedHttpRequest> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_crlf_crlf(&buf) {
            break pos;
        }
        if buf.len() >= max_header_bytes {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let header_str = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = header_str.split("\r\n");
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let raw_target = parts.next()?;
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_owned();

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once(':')?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
    }

    let content_len: usize = match headers.get("content-length") {
        Some(v) => v.parse().ok()?,
        None => 0,
    };
    if content_len > max_body_bytes {
        return None;
    }

    let body_start = header_end + 4;
    let mut body = Vec::with_capacity(content_len);
    if buf.len() > body_start {
        let already = (buf.len() - body_start).min(content_len);
        body.extend_from_slice(&buf[body_start..body_start + already]);
    }
    while body.len() < content_len {
        let want = (content_len - body.len()).min(chunk.len());
        let n = stream.read(&mut chunk[..want]).ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }

    Some(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_crlf_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn is_allowed_loopback_host(host: Option<&str>, port: u16) -> bool {
    let Some(h) = host else {
        return false;
    };
    let lower = h.trim().to_ascii_lowercase();
    lower == format!("127.0.0.1:{port}")
        || lower == format!("localhost:{port}")
        || lower == "127.0.0.1"
        || lower == "localhost"
}

fn is_allowed_loopback_origin(origin: &str, port: u16) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    lower == format!("http://127.0.0.1:{port}") || lower == format!("http://localhost:{port}")
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() || ab.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn generate_ephemeral_hex_token() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let mut bytes = [0u8; 16];
    let mut filled = false;
    #[cfg(unix)]
    {
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut bytes).is_ok() {
                filled = true;
            }
        }
    }
    if !filled {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let h1 = RandomState::new()
            .build_hasher()
            .finish()
            .wrapping_add(nanos);
        let mut hasher2 = RandomState::new().build_hasher();
        hasher2.write_u64(SEQ.fetch_add(1, Ordering::Relaxed));
        hasher2.write_u32(std::process::id());
        let h2 = hasher2.finish();
        bytes[..8].copy_from_slice(&h1.to_le_bytes());
        bytes[8..].copy_from_slice(&h2.to_le_bytes());
    }
    let mut hex = String::with_capacity(32);
    for b in bytes {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn derive_state_json_path(output_json: &Path) -> PathBuf {
    let s = output_json.to_string_lossy();
    if let Some(stem) = s.strip_suffix(".profile.json") {
        PathBuf::from(format!("{stem}.state.json"))
    } else if let Some(stem) = s.strip_suffix(".json") {
        PathBuf::from(format!("{stem}.state.json"))
    } else {
        PathBuf::from(format!("{s}.state.json"))
    }
}

fn atomic_write_bytes(path: &Path, content: &[u8]) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("calib.out");
    let tmp_name = format!(".{file_name}.{}.tmp", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(content)?;
        f.flush()?;
    }
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

fn write_http_html(stream: &mut TcpStream, html: &str, nonce: &str) -> Result<(), Error> {
    let body = html.as_bytes();
    let header = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'self'\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: SAMEORIGIN\r\n\
         Permissions-Policy: camera=(), microphone=(), geolocation=()\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn write_http_json(stream: &mut TcpStream, status: &str, json_body: &str) -> Result<(), Error> {
    let body = json_body.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Permissions-Policy: camera=(), microphone=(), geolocation=()\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_hudum_glyph_name_filtering() {
        assert!(is_pure_hudum_glyph_name("U1820"));
        assert!(is_pure_hudum_glyph_name("U1828_MED1"));
        assert!(is_pure_hudum_glyph_name("uni1820.medivar2"));
        assert!(is_pure_hudum_glyph_name("uni18241824"));
        assert!(is_pure_hudum_glyph_name("U180A_FINA_EX"));
        assert!(is_pure_hudum_glyph_name("UFVS1"));
        assert!(is_pure_hudum_glyph_name("UMVS"));

        // Must reject synthetic glyph numbers, component sub-glyphs, Todo LVS, and Extended Mongolian.
        assert!(!is_pure_hudum_glyph_name(".notdef"));
        assert!(!is_pure_hudum_glyph_name("_uni182D.Hx.init"));
        assert!(!is_pure_hudum_glyph_name("glyph01820"));
        assert!(!is_pure_hudum_glyph_name("U1820_ISOL_LVS"));
        assert!(!is_pure_hudum_glyph_name("uni18201843.medi"));
        assert!(!is_pure_hudum_glyph_name("uni1880.fvs1"));
        assert!(!is_pure_hudum_glyph_name("U1800_1"));
        assert!(!is_pure_hudum_glyph_name("U1810"));
    }

    #[test]
    fn script_json_escapes_closing_tags_and_comments() {
        let s = safe_script_json(&"</script><!-- test -->").unwrap();
        assert!(!s.contains("</script>"));
        assert!(!s.contains("<!--"));
        assert!(s.contains("<\\/script>"));
    }

    #[test]
    fn four_slot_visual_equivalence_propagation() {
        // Crownless open-bottom O (`U1824_MEDI`) -> `isol: O:init, init: O:init, medi: O:medi, fina: O:medi`
        assert_eq!(
            derive_positional_forms_from_str("O:medi"),
            PositionalForms::new("O:init", "O:init", "O:medi", "O:medi")
        );
        // Crownless tail U / I / Aa -> `isol/init: :isol, medi/fina: :fina`
        assert_eq!(
            derive_positional_forms_from_str("U:fina"),
            PositionalForms::new("U:isol", "U:isol", "U:fina", "U:fina")
        );
        assert_eq!(
            derive_positional_forms_from_str("I:fina"),
            PositionalForms::new("I:isol", "I:isol", "I:fina", "I:fina")
        );
        assert_eq!(
            derive_positional_forms_from_str("Aa:isol"),
            PositionalForms::new("Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina")
        );
        // Crownless shin I -> `isol/init: I:init, medi/fina: I:medi`
        assert_eq!(
            derive_positional_forms_from_str("I:medi"),
            PositionalForms::new("I:init", "I:init", "I:medi", "I:medi")
        );
        // Crowned `A:init` must NOT cross-map to crownless `A:medi`!
        assert_eq!(
            derive_positional_forms_from_str("A:init"),
            PositionalForms::uniform("A:init")
        );
        assert_eq!(
            derive_positional_forms_from_str("A:medi"),
            PositionalForms::uniform("A:medi")
        );
        // Bowed ligature `B:init A:fina` adapts stem-equivalent leading `B` (`init`/`medi`) while preserving `A:fina`.
        assert_eq!(
            derive_positional_forms_from_str("B:init A:fina"),
            PositionalForms::new(
                "B:init A:fina",
                "B:init A:fina",
                "B:medi A:fina",
                "B:medi A:fina"
            )
        );
        // Multi-unit crownless `O:medi I:medi` (`OI.medi`) adapts leading `O` at `isol/init`.
        assert_eq!(
            derive_positional_forms_from_str("O:medi I:medi"),
            PositionalForms::new(
                "O:init I:medi",
                "O:init I:medi",
                "O:medi I:medi",
                "O:medi I:medi"
            )
        );
    }

    #[test]
    fn bowl_consonant_and_stem_four_slot_projection() {
        // All 7 bowl consonants (`B, P, G, Gx, F, K2, K`) must unify all 4 visual shapes:
        for c in ["B", "P", "G", "Gx", "F", "K2", "K"] {
            // 1. Round plain bowl (`C + O`): all 4 observed slots merge into 1 identical 4-slot form.
            let expected_bo = PositionalForms::new(
                format!("{c}:init O:fina"),
                format!("{c}:init O:medi"),
                format!("{c}:medi O:medi"),
                format!("{c}:medi O:fina"),
            );
            for seed in [
                format!("{c}:init O:fina"),
                format!("{c}:init O:medi"),
                format!("{c}:medi O:medi"),
                format!("{c}:medi O:fina"),
            ] {
                assert_eq!(
                    derive_positional_forms_from_str(&seed),
                    expected_bo,
                    "round bowl {seed}"
                );
            }

            // 2. Closed long-tail bowl (`C + Ue:fina`): top-stem variants merge into 1 form.
            let expected_bue = PositionalForms::new(
                format!("{c}:init Ue:fina"),
                format!("{c}:init Ue:fina"),
                format!("{c}:medi Ue:fina"),
                format!("{c}:medi Ue:fina"),
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:init Ue:fina")),
                expected_bue
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:medi Ue:fina")),
                expected_bue
            );

            // 3. Belly-tooth bowl (`C + O:medi + I:medi`): top-stem variants merge into 1 form.
            let expected_boi = PositionalForms::new(
                format!("{c}:init O:medi I:medi"),
                format!("{c}:init O:medi I:medi"),
                format!("{c}:medi O:medi I:medi"),
                format!("{c}:medi O:medi I:medi"),
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:init O:medi I:medi")),
                expected_boi
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:medi O:medi I:medi")),
                expected_boi
            );

            // 4. Medial-hook (`C + W:medi`) and closed-tail hook (`C + W:fina`):
            let expected_bw_med = PositionalForms::new(
                format!("{c}:init W:medi"),
                format!("{c}:init W:medi"),
                format!("{c}:medi W:medi"),
                format!("{c}:medi W:medi"),
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:init W:medi")),
                expected_bw_med
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:medi W:medi")),
                expected_bw_med
            );
            let expected_bw_fin = PositionalForms::new(
                format!("{c}:init W:fina"),
                format!("{c}:init W:fina"),
                format!("{c}:medi W:fina"),
                format!("{c}:medi W:fina"),
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:init W:fina")),
                expected_bw_fin
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:medi W:fina")),
                expected_bw_fin
            );

            // Single bowl at Init/Medi projects to init/medi, while closed `:fina` stays uniform.
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:init")),
                PositionalForms::new(
                    format!("{c}:init"),
                    format!("{c}:init"),
                    format!("{c}:medi"),
                    format!("{c}:medi"),
                )
            );
            assert_eq!(
                derive_positional_forms_from_str(&format!("{c}:fina")),
                PositionalForms::uniform(format!("{c}:fina"))
            );
        }

        // `Zr:init <-> Hr:medi` pair and `O:isol`:
        assert_eq!(
            derive_positional_forms_from_str("Zr:init"),
            PositionalForms::new("Zr:init", "Zr:init", "Hr:medi", "Hr:medi")
        );
        assert_eq!(
            derive_positional_forms_from_str("Hr:medi"),
            PositionalForms::new("Zr:init", "Zr:init", "Hr:medi", "Hr:medi")
        );
        assert_eq!(
            derive_positional_forms_from_str("O:isol"),
            PositionalForms::new("O:isol", "O:isol", "O:fina", "O:fina")
        );

        // Crowned & masculine horned-head units (`A, N, H, Hx, M, L`) must NOT drop their crown/horn!
        for crowned in ["A:init", "N:init", "H:init", "Hx:init", "M:init", "L:init"] {
            assert_eq!(
                derive_positional_forms_from_str(crowned),
                PositionalForms::uniform(crowned),
                "crowned/horned {crowned} must remain uniform"
            );
        }
        assert_eq!(
            derive_positional_forms_from_str("M:init Aa:fina"),
            PositionalForms::uniform("M:init Aa:fina")
        );
        assert_eq!(
            derive_positional_forms_from_str("A:init O:fina"),
            PositionalForms::new(
                "A:init O:fina",
                "A:init O:medi",
                "A:init O:medi",
                "A:init O:fina"
            )
        );
        assert_eq!(
            derive_positional_forms_from_str("A:medi O:medi"),
            PositionalForms::new(
                "A:medi O:fina",
                "A:medi O:medi",
                "A:medi O:medi",
                "A:medi O:fina"
            )
        );
    }

    #[test]
    fn nameless_inference_flags_collisions_and_fvs_only_for_review() {
        let font_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/NotoSansMongolian-Regular.ttf"
        );
        let bytes = std::fs::read(font_path).unwrap();
        let font = Font::new(bytes.clone(), 0).unwrap();
        let font_ref = FontRef::from_index(&bytes, 0).unwrap();
        let num_glyphs = font.num_glyphs() as usize;

        let mut gid_to_cps: HashMap<u16, Vec<u32>> = HashMap::new();
        for (cp, gid) in font.charmap().iter_unicodes() {
            if let Ok(id16) = u16::try_from(gid.to_u32()) {
                if id16 != 0 {
                    gid_to_cps.entry(id16).or_default().push(cp);
                }
            }
        }
        // Empty `gid_to_name` simulates vendor/nameless fonts where Pass 1 has no UTN #57 `.Unit.pos` names.
        let empty_names: HashMap<u16, String> = HashMap::new();
        let rules = generate_unicode_rules(&font, &font_ref, num_glyphs, &empty_names, &gid_to_cps)
            .unwrap();
        assert!(!rules.is_empty());
        assert!(
            rules.iter().any(|r| r.review && r.note.contains("FVS")),
            "FVS-only inferred variants must be flagged review=true"
        );
        // On the UTN #57 reference font, siblings sharing identical 4-slot PositionalForms must NOT
        // trigger false `same-letter slot collision` flags.
        assert!(
            !rules
                .iter()
                .any(|r| r.review && r.note.contains("same-letter slot collision")),
            "identical-4-slot siblings must not be falsely flagged as same-letter slot collisions"
        );
    }

    #[test]
    fn slot_collision_suppresses_identical_forms_and_svg_but_flags_competing_forms() {
        let forms_same = PositionalForms::uniform("B:init O:fina");
        let forms_i = PositionalForms::new("I:init", "I:init", "I:medi", "I:fina");
        let forms_w = PositionalForms::new("I:init", "I:init", "I:medi", "W:fina");

        let mut base_slot_groups: HashMap<(u32, usize, String), Vec<u16>> = HashMap::new();
        // Siblings #10 & #11 share identical 4-slot forms (different SVGs) and #12 shares exact SVG with #10.
        base_slot_groups.insert((0x182A, 0, "B:init O:fina".to_owned()), vec![10, 11, 12]);
        // Competing #20 & #21 collide on observed `medi="I:medi"` with distinct SVGs and DIFFERENT 4-slot forms (`I:fina` vs `W:fina`).
        base_slot_groups.insert((0x1822, 2, "I:medi".to_owned()), vec![20, 21]);
        // #22 shares exact SVG with #20 even if forms differed: identical SVG is never flagged.
        base_slot_groups.insert((0x1822, 0, "I:init".to_owned()), vec![20, 22]);

        let inferred_gids: HashSet<u16> = [10, 11, 12, 20, 21, 22].into_iter().collect();
        let mut resolved_forms_by_gid = HashMap::new();
        resolved_forms_by_gid.insert(10, forms_same.clone());
        resolved_forms_by_gid.insert(11, forms_same.clone());
        resolved_forms_by_gid.insert(12, forms_same.clone());
        resolved_forms_by_gid.insert(20, forms_i.clone());
        resolved_forms_by_gid.insert(21, forms_w.clone());
        resolved_forms_by_gid.insert(22, forms_w.clone());

        let mut gid_to_svg = HashMap::new();
        gid_to_svg.insert(10, ("M0 0L10 10Z".to_owned(), [0, 0, 10, 10]));
        gid_to_svg.insert(11, ("M0 0L12 10Z".to_owned(), [0, 0, 12, 10]));
        gid_to_svg.insert(12, ("M0 0L10 10Z".to_owned(), [0, 0, 10, 10]));
        gid_to_svg.insert(20, ("M1 1L20 20Z".to_owned(), [1, 1, 20, 20]));
        gid_to_svg.insert(21, ("M1 1L30 20Z".to_owned(), [1, 1, 30, 20]));
        gid_to_svg.insert(22, ("M1 1L20 20Z".to_owned(), [1, 1, 20, 20]));

        let ctx = SlotCollisionCtx {
            base_slot_groups: &base_slot_groups,
            inferred_gids: &inferred_gids,
            resolved_forms_by_gid: &resolved_forms_by_gid,
            gid_to_svg: &gid_to_svg,
        };

        // Identical 4-slot forms (whether SVG matches or differs) -> 0 collisions.
        let (sibs_10, _) = find_competing_slot_collisions(
            10,
            0x182A,
            &forms_same,
            &[true, false, false, false],
            &ctx,
        );
        assert!(sibs_10.is_empty());

        // Distinct SVGs + colliding observed slot + DIFFERENT 4-slot forms -> flagged!
        let (sibs_20, slots_20) =
            find_competing_slot_collisions(20, 0x1822, &forms_i, &[true, false, true, false], &ctx);
        assert_eq!(sibs_20, vec![21]);
        assert_eq!(slots_20, vec!["medi=I:medi".to_owned()]);
    }

    #[test]
    fn u180a_nirugu_glyph_names_resolve_to_control_without_review() {
        let font_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/NotoSansMongolian-Regular.ttf"
        );
        let bytes = std::fs::read(font_path).unwrap();
        let font = Font::new(bytes, 0).unwrap();
        let vocab = build_hudum_unit_vocab();
        let hud_inv: HashSet<(WrittenUnit, Position)> = HashSet::new();

        for gname in [
            "U180A",
            "U180A_ISOL",
            "U180A_INIT",
            "U180A_MEDI",
            "U180A_FINA",
            "U180A_FINA_EX",
            "nirugu",
            "NIRUGU",
            "nirugu0",
            "nirugu1",
            "nirugu2",
            "nirugu3",
            "nirugu4",
            "NIRUGU.isol",
            "NIRUGU_1.init",
            "NIRUGU_1.medi",
            "NIRUGU_1.fina",
            "uni180A.nirugu",
            "uni180A.nirugu_00",
            "uni180A.nirugu_10",
            "uni180A.nirugu_20",
            "uni180A.nirugu_30",
            "uni180A.nirugu_31",
            "u180A.nirugu_20",
            "uni180A.E80A_nirugu",
            "uni180A.EA2B_nirugu2",
        ] {
            assert_eq!(
                parse_known_glyph_name(&font, 1, gname, &vocab, &hud_inv),
                Some(ExactTarget::Control(WrittenUnit::Nirugu)),
                "{gname} must resolve to ExactTarget::Control(Nirugu)"
            );
            assert!(
                is_pure_hudum_glyph_name(gname),
                "{gname} must be recognized as a pure Hudum glyph name"
            );
        }
        for mvs_gname in [
            "mvs",
            "MVS",
            "UMVS",
            "MSC",
            "uni180E.mvs",
            "uni180E.mvs_00",
            "uni180E.E80E_mvs",
            "uni202F.msc",
            "uni202F.nobreak",
            "U202F",
        ] {
            assert_eq!(
                parse_known_glyph_name(&font, 1, mvs_gname, &vocab, &hud_inv),
                Some(ExactTarget::Control(WrittenUnit::Mvs)),
                "{mvs_gname} must resolve to ExactTarget::Control(Mvs)"
            );
        }
        for silent_gname in [
            "zwnj",
            "zwnj.ignored",
            "ZWNJ",
            "zwj",
            "zero_width_joiner",
            "zero_width_non_joiner",
            "nirugu.extend",
            "nirugu.ignored",
        ] {
            assert_eq!(
                parse_known_glyph_name(&font, 1, silent_gname, &vocab, &hud_inv),
                Some(ExactTarget::NonUnit(RuleKind::Silent)),
                "{silent_gname} must resolve to Silent in mongol-norm 0.5.0"
            );
        }
    }

    #[test]
    fn oyun_hudum_glyph_naming_and_base_cp_extraction() {
        // Positional Oyun GB2010 & GB2023 pure Hudum letter glyphs.
        let cases = [
            ("a0.isol", 0x1820),
            ("a2.fina", 0x1820),
            ("a_1.isol", 0x1820),
            ("oe2.medi", 0x1825),
            ("ue3.isol", 0x1826),
            ("ee0.fina", 0x1827),
            ("na3.medi", 0x1828),
            ("ng0.medi", 0x1829),
            ("ba1.fina", 0x182A),
            ("ha3.isol", 0x182C),
            ("ga3.medi", 0x182D),
            ("ga_de_3.medi", 0x182D),
            ("sha2.medi", 0x1831),
            ("cha0.init", 0x1834),
            ("ja1.init", 0x1835),
            ("kha0.fina", 0x183B),
            ("tsa0.isol", 0x183C),
            ("haa0.medi", 0x183E),
            ("zra0.fina", 0x183F),
            ("lha0.init", 0x1840),
            ("lh_1.isol", 0x1840),
            ("zhi0.medi", 0x1841),
            ("chi0.fina", 0x1842),
            // Oyun `ht_*` bowed & consonant-cluster Hudum ligatures (including unreferenced orphans).
            ("ht_ba0", 0x182A),
            ("ht_boe7", 0x182A),
            ("ht_bue1", 0x182A),
            ("ht_poe4", 0x182B),
            ("ht_hhe0", 0x182C),
            ("ht_hhoe7", 0x182C),
            ("ht_gge0", 0x182D),
            ("ht_ggoe7", 0x182D),
            ("ht_gt", 0x182D),
            ("ht_ggw", 0x182D),
            ("ht_foe3", 0x1839),
            ("ht_koe1", 0x183A),
            ("ht_khoe4", 0x183B),
            ("ht_khl", 0x183B),
            ("ht_ml", 0x182E),
            ("ht_mm", 0x182E),
            ("ht_ll", 0x182F),
            ("ht_ngg", 0x1829),
            ("ht_ngha", 0x1829),
            ("ht_ngga", 0x1829),
        ];
        for (gname, expected_cp) in cases {
            assert_eq!(
                extract_oyun_hudum_base_cp(gname),
                Some(expected_cp),
                "{gname} should extract base codepoint U+{expected_cp:04X}"
            );
            assert!(
                is_pure_hudum_glyph_name(gname),
                "{gname} should be classified as a pure Hudum glyph name"
            );
        }

        // Must strictly reject Extended Mongolian (Todo/Manchu/AliGali/LVS), Mongolian punctuation/digits,
        // synthetic glyph numbers, and Latin/symbol glyph names.
        for non_hudum in [
            "a",
            "e",
            "birga",
            "birga0",
            "birga4",
            "mnum0",
            "mnum9",
            "one.nalt",
            "uniFF01.vert",
            "circled_18",
            "bracket_18",
            "g514",
            "a_lvs_1.fina",
            "lvs_1.fina",
            "ee_T_1.isol",
            "i_T_1.medi",
            "T.ba_1.isol",
            "M.cha_1.isol",
            "Ali.a_1.isol",
            "ht_unknown9",
            "_ht_ba0",
        ] {
            assert_eq!(
                extract_oyun_hudum_base_cp(non_hudum),
                None,
                "{non_hudum} must not extract a Hudum base codepoint"
            );
            assert!(
                !is_pure_hudum_glyph_name(non_hudum),
                "{non_hudum} must not be classified as a pure Hudum glyph name"
            );
        }
    }

    #[test]
    fn noto_1x_glyph_names_and_divergences_parse_cleanly() {
        // Underscore-separated Extended Mongolian ligatures in Noto 1.x must NOT leak into pure Hudum.
        assert_eq!(
            extract_18xx_codepoints_from_name("u182A_1848.fin"),
            vec![0x182A, 0x1848]
        );
        assert_eq!(
            extract_18xx_codepoints_from_name("u182Cv1_1820_1.finV1"),
            vec![0x182C, 0x1820]
        );
        assert!(!is_pure_hudum_glyph_name("u182A_1848.fin"));
        assert!(!is_pure_hudum_glyph_name("u183A_1873.ini"));
        assert!(!is_pure_hudum_glyph_name("u182D_1888"));
        assert!(is_pure_hudum_glyph_name("u182A_1825.finV1"));
        assert!(is_pure_hudum_glyph_name("u182Cv1_1820_1.finV1"));

        // `is_noto_1x_glyph_naming` distinguishes pre-UTN #57 Noto 1.x from Noto 3.x UTN #57.
        let mut noto1x_map = HashMap::new();
        noto1x_map.insert(1, "u1820.ini".to_owned());
        noto1x_map.insert(2, "u1820.fin".to_owned());
        assert!(is_noto_1x_glyph_naming(&noto1x_map));

        noto1x_map.insert(3, "uni1820.A.isol".to_owned());
        assert!(!is_noto_1x_glyph_naming(&noto1x_map));

        // Verify 4-slot non-empty compliance and Noto 1.x specific visual shapes.
        assert_eq!(
            parse_noto_1x_glyph_name("u1820.finV1"),
            Some(ExactTarget::Units(PositionalForms::new(
                "Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina"
            )))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u1822.medV1"),
            Some(ExactTarget::Units(PositionalForms::uniform(
                "A:medi I:medi"
            )))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u1825.med"),
            Some(ExactTarget::Units(PositionalForms::new(
                "O:init", "O:init", "O:medi", "O:medi"
            )))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u182C.iniV1"),
            Some(ExactTarget::Units(PositionalForms::new(
                "G:init", "G:init", "G:medi", "G:medi"
            )))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u1828.medV1"),
            Some(ExactTarget::Units(PositionalForms::uniform("A:medi")))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u182D_1822.fin"),
            Some(ExactTarget::Units(PositionalForms::new(
                "G:init W:fina",
                "G:init W:fina",
                "G:medi W:fina",
                "G:medi W:fina"
            )))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u182C_1825"),
            Some(ExactTarget::Units(PositionalForms::new(
                "G:init Ue:fina",
                "G:init Ue:fina",
                "G:medi Ue:fina",
                "G:medi Ue:fina"
            )))
        );
        assert_eq!(
            parse_noto_1x_glyph_name("u182C_1826"),
            Some(ExactTarget::Units(PositionalForms::new(
                "G:init O:fina",
                "G:init O:medi",
                "G:medi O:medi",
                "G:medi O:fina"
            )))
        );

        // Verify UTN #57 divergence notes flag divergent/unprobed glyphs and skip standard probed ones.
        let dummy_probe = vec![ShapingProbe {
            text: "\u{1820}\u{182F}".to_owned(),
            glyph_index: 0,
            cluster: Some(0),
            end_cluster: Some(1),
        }];
        assert!(noto_1x_utn57_divergence_note("u1820.ini", &dummy_probe).is_none());
        assert!(noto_1x_utn57_divergence_note("MVS", &dummy_probe).is_some());
        assert!(noto_1x_utn57_divergence_note("NNBSP", &dummy_probe).is_some());
        assert!(noto_1x_utn57_divergence_note("u182C.iniV1", &dummy_probe).is_some());
        assert!(noto_1x_utn57_divergence_note("u182D_1822.fin", &dummy_probe).is_some());
        assert!(noto_1x_utn57_divergence_note("u183A_1825.V1", &[]).is_some());
    }

    #[test]
    fn delehi_hudum_glyph_name_and_multicodepoint_extraction() {
        assert_eq!(
            extract_18xx_codepoints_from_name("uni1829182D.ngg_20"),
            vec![0x1829, 0x182D]
        );
        assert_eq!(
            extract_18xx_codepoints_from_name("uni182A18261826.bueue_00"),
            vec![0x182A, 0x1826, 0x1826]
        );
        assert!(is_pure_hudum_glyph_name("uni180A.nirugu_31"));
        assert!(is_pure_hudum_glyph_name("uni180B.fvs1_00"));
        assert!(is_pure_hudum_glyph_name("uni180E.mvs_00"));
        assert!(is_pure_hudum_glyph_name("uni202F.msc"));
        assert!(is_pure_hudum_glyph_name("uni202F.nobreak"));
        assert!(is_pure_hudum_glyph_name("zero_width_joiner"));
        assert!(is_pure_hudum_glyph_name("zero_width_non_joiner"));
        assert!(is_pure_hudum_glyph_name("uni182A18261826.bueue_00"));
        assert!(!is_pure_hudum_glyph_name("uni1800.birga_00"));
        assert!(!is_pure_hudum_glyph_name("uni1810.zero_00"));
        assert!(!is_pure_hudum_glyph_name("uni3001.vert"));
    }

    #[test]
    fn straddled_visible_fvs_ligature_is_skipped_and_baiti_probes_present() {
        let font_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/NotoSansMongolian-Regular.ttf"
        );
        let bytes = std::fs::read(font_path).unwrap();
        let font = Font::new(bytes, 0).unwrap();
        let hud_inventory: HashSet<(WrittenUnit, Position)> = utn57_shaper()
            .positioned_written_units()
            .unwrap()
            .into_iter()
            .collect();

        // Pick an ink-bearing GID from the fixture font to simulate a visible FVS2 glyph.
        let ink_gid = font
            .charmap()
            .iter_unicodes()
            .find(|&(cp, _)| cp == 0x1820)
            .and_then(|(_, g)| u16::try_from(g.to_u32()).ok())
            .expect("U+1820 glyph should exist with ink");
        assert!(glyph_has_ink(&font, GlyphId::new(u32::from(ink_gid))));

        // Simulate `B + OE + FVS2` where the font ligated `B + OE` into `lig_gid` at cluster 0
        // and emitted an unconsumed visible FVS2 glyph (`ink_gid`) at cluster 2.
        let probe_str = "\u{182A}\u{1825}\u{180C}";
        let tokens = utn57_shaper().shape_detailed_raw(probe_str).unwrap();
        let lig_gid = 999u16;
        let glyphs = vec![(lig_gid, 0usize), (ink_gid, 2usize)];
        let mut per_gid: HashMap<u16, GidInference> = HashMap::new();

        align_probe_tokens_and_glyphs(
            &font,
            probe_str,
            &tokens,
            &glyphs,
            &hud_inventory,
            &mut per_gid,
        );
        assert!(
            !per_gid.contains_key(&lig_gid),
            "straddled (letter, visible-FVS) span must not emit a truncated B:init vote on ligature"
        );

        // Verify Baiti reachable-variant probes are present in the canonical probe corpus.
        let probes = build_canonical_probe_words();
        for expected in [
            "\u{1830}\u{182D}\u{180E}\u{1820}", // sg-a (Baiti G.finavar2)
            "\u{1833}\u{182D}\u{180E}\u{1820}", // dg-a (Baiti G.finavar2)
            "\u{1820}\u{1829}\u{1828}\u{180B}\u{1820}", // a + NG + N(FVS1) + a
            "\u{1820}\u{1829}\u{182C}\u{180B}", // a + NG + Q(FVS1)
            "\u{1820}\u{1829}\u{182C}\u{180C}\u{1820}", // a + NG + Q(FVS2) + a
            "\u{1820}\u{1829}\u{182D}\u{180C}\u{1820}", // a + NG + G(FVS2) + a
            "\u{1820}\u{182D}\u{180C}\u{182A}\u{1820}", // a + G(FVS2) + B + a
            "\u{1821}\u{182D}\u{180D}\u{182F}\u{1821}", // e + G(FVS3) + L + e
        ] {
            assert!(
                probes.iter().any(|p| p == expected),
                "missing expected Baiti probe: {expected:?}"
            );
        }
    }
}
