//! External-font backend: `harfrust` output + compiled [`FontProfile`](crate::profile::FontProfile)
//! rules become tokens.
//!
//! 外部字体后端：把 `harfrust` 的输出与编译后的 profile 规则变成 token。
//!
//! Per input text: shape with `harfrust`, group glyphs by cluster, then for every group decide
//! three separate things — what each glyph *is* ([`glyph_token`]), whether it deserves a
//! diagnostic ([`glyph_issue`]), and whether the group belongs to the current Mongolian run
//! ([`shape_group`]).
//!
//! 每段输入：先用 `harfrust` 塑形，再按 cluster 分组；对每一组分别判断三件事——字形是什么
//! （[`glyph_token`]）、要不要报错（[`glyph_issue`]）、这一组归不归当前蒙文 run（[`shape_group`]）。

use harfrust::{
    shape, Buffer, BufferFlags, ClusterLevel, Direction, Font, Script, ShapeOptions, ShapePlan,
    ShaperFont,
};
use mongol_norm::{Position, PositionedWrittenUnit, UnitPosition, WrittenUnit};

use super::run::{Control, Letter, RunBuilder, Slots, TextAnalysis, Token};
use super::ShapedGlyphRecord;
use crate::error::{DiagnosticIssue, Error};
use crate::profile::{CompiledGlyph, EncodingClass};

pub(super) struct FontBackedShaper {
    pub font: Font,
    pub plan: ShapePlan,
    pub table: Vec<CompiledGlyph>,
}

static NOT_DEF: CompiledGlyph = CompiledGlyph::NotDef;

/// A `harfrust` buffer holding `chars` (cluster = char index) set up for Mongolian shaping.
/// 装入 `chars`（cluster 即字符下标）并按蒙文塑形配置好的 `harfrust` 缓冲区。
pub(crate) fn mongolian_buffer(chars: impl IntoIterator<Item = char>) -> Buffer {
    let mut buffer = Buffer::new();
    buffer.set_cluster_level(ClusterLevel::MonotoneCharacters);
    buffer.set_flags(
        BufferFlags::BEGINNING_OF_TEXT
            | BufferFlags::END_OF_TEXT
            | BufferFlags::PRESERVE_DEFAULT_IGNORABLES,
    );
    for (idx, ch) in chars.into_iter().enumerate() {
        buffer.push(ch as u32, idx as u32);
    }
    buffer.set_direction(Direction::LeftToRight);
    buffer.set_script(Some(Script::MONGOLIAN));
    buffer
}

/// `(glyph id, cluster)` pairs `harfrust` produces for `chars`.
fn run_harfrust(fb: &FontBackedShaper, chars: &[char]) -> Result<Vec<(u16, u32)>, Error> {
    let mut buffer = mongolian_buffer(chars.iter().copied());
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

pub(super) fn glyph_records(
    fb: &FontBackedShaper,
    chars: &[char],
) -> Result<Vec<ShapedGlyphRecord>, Error> {
    Ok(run_harfrust(fb, chars)?
        .into_iter()
        .map(|(gid, cluster)| {
            let idx = (cluster as usize).min(chars.len() - 1);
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
                entry: fb
                    .table
                    .get(gid as usize)
                    .cloned()
                    .unwrap_or(CompiledGlyph::NotDef),
            }
        })
        .collect())
}

pub(super) fn analyze(
    fb: &FontBackedShaper,
    encoding: EncodingClass,
    text: &str,
    keep_detail: bool,
) -> Result<TextAnalysis, Error> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Ok(TextAnalysis {
            chars,
            segments: Vec::new(),
            diagnostics: Default::default(),
            keep_detail,
        });
    }

    let glyphs = run_harfrust(fb, &chars)?;
    let groups = group_by_cluster(&glyphs, chars.len());
    let mut builder = RunBuilder::new(&chars, keep_detail);

    if let Some(first) = groups.first().filter(|g| g.start > 0) {
        builder.passthrough(0..first.start);
    }
    for (i, group) in groups.iter().enumerate() {
        shape_group(&mut builder, fb, encoding, &chars, group, groups.get(i + 1));
    }

    let (segments, diagnostics) = builder.finish();
    Ok(TextAnalysis {
        chars,
        segments,
        diagnostics,
        keep_detail,
    })
}

// ----------------------------------------------------------------------------
// Grouping / 分组
// ----------------------------------------------------------------------------

/// Glyphs sharing one cluster, covering `chars[start..end]`.
/// 共用同一 cluster 的一组字形，覆盖 `chars[start..end]`。
struct ClusterGroup<'a> {
    start: usize,
    end: usize,
    glyphs: &'a [(u16, u32)],
}

fn group_by_cluster(glyphs: &[(u16, u32)], char_len: usize) -> Vec<ClusterGroup<'_>> {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < glyphs.len() {
        let start = (glyphs[i].1 as usize).min(char_len - 1);
        let mut j = i + 1;
        while j < glyphs.len() && (glyphs[j].1 as usize) <= start {
            j += 1;
        }
        let end = if j < glyphs.len() {
            (glyphs[j].1 as usize).min(char_len).max(start + 1)
        } else {
            char_len
        };
        groups.push(ClusterGroup {
            start,
            end,
            glyphs: &glyphs[i..j],
        });
        i = j;
    }
    groups
}

// ----------------------------------------------------------------------------
// One group / 单个分组
// ----------------------------------------------------------------------------

/// Facts about a group that the three decisions share.
/// 三项判断共用的分组信息。
struct GroupInfo<'g> {
    text: &'g [char],
    first: char,
    encoding: EncodingClass,
    /// PUA fonts map `U+180E` / `U+202F` to nothing; between Mongolian letters they are an `Mvs`.
    /// PUA 字体不映射 `U+180E` / `U+202F`；位于蒙文字母之间时，它们就是 `Mvs`。
    mvs_bridge: bool,
    /// Non-Unicode fonts have no cmap entries for `ZWNJ` / `ZWJ` / `BOM`; that is expected.
    /// 非 Unicode 字体的 cmap 里没有 `ZWNJ` / `ZWJ` / `BOM`，缺失属预期。
    joiner_gap: bool,
}

impl GroupInfo<'_> {
    /// Every char is plain text outside this encoding's code space, so a missing glyph is fine.
    /// 所有字符都在该编码码位之外，属于普通文本，缺字形无需报错。
    fn all_external_passthrough(&self) -> bool {
        self.text
            .iter()
            .all(|&c| is_safe_external_passthrough(c, self.encoding))
    }
}

fn shape_group<'a>(
    builder: &mut RunBuilder<'a>,
    fb: &'a FontBackedShaper,
    encoding: EncodingClass,
    chars: &[char],
    group: &ClusterGroup<'_>,
    next: Option<&ClusterGroup<'_>>,
) {
    let text = &chars[group.start..group.end];
    let was_in_run = builder.in_run();
    let info = GroupInfo {
        text,
        first: text[0],
        encoding,
        mvs_bridge: is_mvs_bridge(fb, encoding, text, was_in_run, next),
        joiner_gap: encoding != EncodingClass::Unicode
            && text.len() == 1
            && matches!(text[0], '\u{200C}' | '\u{200D}' | '\u{FEFF}'),
    };
    let range = group.start..group.end;

    // Inside a run, `U+180E` / `U+202F` / `ZWNJ` are controls even if the font drew nothing for
    // them. Duplicates of a control the glyphs also produce are merged when the run is finished.
    let mut has_token = false;
    if let Some(control) = forced_control(&info, was_in_run) {
        builder.tokens(range.clone()).push(Token::Control {
            cluster: group.start,
            control,
        });
        has_token = true;
    }

    let mut all_silent = true;
    for &(gid, _) in group.glyphs {
        let entry = fb.table.get(gid as usize).unwrap_or(&NOT_DEF);
        if let Some(issue) = glyph_issue(entry, gid, group.start, &info) {
            builder.report().push(issue);
        }
        all_silent &= is_silent(entry, &info);
        if let Some(token) = glyph_token(entry, group.start, builder.last_token(), encoding) {
            builder.tokens(range.clone()).push(token);
            has_token = true;
        }
    }

    // Does the group belong to the current run?
    if has_token {
        // Already added to the run above.
    } else if all_silent && (was_in_run || info.first == '\u{200D}') {
        // Only invisible glyphs: keep the chars in the run so a `ZWJ` still joins its neighbours.
        builder.extend_silently(range);
    } else {
        builder.passthrough(range);
    }
}

fn is_mvs_bridge(
    fb: &FontBackedShaper,
    encoding: EncodingClass,
    text: &[char],
    was_in_run: bool,
    next: Option<&ClusterGroup<'_>>,
) -> bool {
    if encoding != EncodingClass::Pua
        || text.len() != 1
        || !matches!(text[0], '\u{180E}' | '\u{202F}')
    {
        return false;
    }
    was_in_run
        || next.is_some_and(|next| {
            next.glyphs.iter().any(|&(gid, _)| {
                matches!(
                    fb.table.get(gid as usize),
                    Some(CompiledGlyph::Units { .. } | CompiledGlyph::Control(_))
                )
            })
        })
}

fn forced_control(info: &GroupInfo<'_>, was_in_run: bool) -> Option<Control> {
    if matches!(info.first, '\u{180E}' | '\u{202F}') && (was_in_run || info.mvs_bridge) {
        Some(Control::Mvs)
    } else if info.first == '\u{200C}' && was_in_run {
        Some(Control::Zwnj)
    } else {
        None
    }
}

// ----------------------------------------------------------------------------
// What a glyph is / 字形是什么
// ----------------------------------------------------------------------------

fn glyph_token<'a>(
    entry: &'a CompiledGlyph,
    cluster: usize,
    prev: Option<&Token<'_>>,
    encoding: EncodingClass,
) -> Option<Token<'a>> {
    match entry {
        CompiledGlyph::Units {
            isol,
            init,
            medi,
            fina,
        } => {
            let slots = Slots::Compiled {
                isol,
                init,
                medi,
                fina,
            };
            Some(Token::Letter(Letter {
                cluster,
                starts_subchain: starts_subchain(prev, &slots, encoding),
                slots,
                defect: None,
            }))
        }
        CompiledGlyph::Control(unit) => {
            Control::from_unit(*unit).map(|control| Token::Control { cluster, control })
        }
        _ => None,
    }
}

/// Glyphs that draw nothing and must not end a run.
/// 不绘制任何内容、也不应打断 run 的字形。
fn is_silent(entry: &CompiledGlyph, info: &GroupInfo<'_>) -> bool {
    match entry {
        CompiledGlyph::Silent => true,
        CompiledGlyph::NotDef => info.joiner_gap && matches!(info.first, '\u{200D}' | '\u{FEFF}'),
        _ => false,
    }
}

// ----------------------------------------------------------------------------
// Whether to report / 要不要报错
// ----------------------------------------------------------------------------

fn glyph_issue(
    entry: &CompiledGlyph,
    gid: u16,
    cluster: usize,
    info: &GroupInfo<'_>,
) -> Option<DiagnosticIssue> {
    match entry {
        CompiledGlyph::VisibleFvs => Some(DiagnosticIssue::VisibleFvs {
            cluster,
            glyph_id: gid,
        }),
        CompiledGlyph::NotDef => {
            let expected = info.mvs_bridge || info.joiner_gap || info.all_external_passthrough();
            (!expected).then_some(DiagnosticIssue::NotDef {
                cluster,
                codepoint: info.first as u32,
            })
        }
        CompiledGlyph::Unmapped { has_ink } => {
            let expected = info.mvs_bridge
                || (!has_ink && is_ignorable_mongolian_control(info.first))
                || info.all_external_passthrough();
            (!expected).then_some(DiagnosticIssue::UnmappedGlyph {
                cluster,
                glyph_id: gid,
                codepoint: info.first as u32,
            })
        }
        _ => None,
    }
}

fn is_ignorable_mongolian_control(ch: char) -> bool {
    matches!(ch as u32, 0x180B..=0x180F | 0x200C | 0x200D | 0xFEFF)
}

/// Returns `true` when `ch` is clearly outside the active Mongolian encoding's code space.
/// 判断字符 `ch` 是否明确属于当前蒙文编码字形空间之外的常规透传字符。
pub(super) fn is_safe_external_passthrough(ch: char, encoding: EncodingClass) -> bool {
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

// ----------------------------------------------------------------------------
// Which letters share a sub-chain / 哪些字母同属一条子链
// ----------------------------------------------------------------------------

/// A letter starts a new sub-chain when it follows a non-letter, or — only in PUA fonts, whose
/// glyphs are pre-joined shapes — when the pair cannot join (see [`pua_pair_cannot_join`]).
/// Other encodings keep a whole stretch of letters in one chain.
///
/// 字母跟在非字母之后，或（仅 PUA 字体，其字形是预先连好的形状）两字形无法相连时，开始新子链；
/// 其他编码把整段连续字母放在同一条子链里。
fn starts_subchain(prev: Option<&Token<'_>>, slots: &Slots<'_>, encoding: EncodingClass) -> bool {
    match prev {
        Some(Token::Letter(prev)) => {
            encoding == EncodingClass::Pua && pua_pair_cannot_join(prev, slots)
        }
        _ => true,
    }
}

fn pua_pair_cannot_join(prev: &Letter<'_>, curr: &Slots<'_>) -> bool {
    // The previous glyph only has a closed right side (`only_fina`): nothing can follow it.
    if prev
        .slots
        .select(Position::Medi)
        .last()
        .is_some_and(|u| matches!(u.position, UnitPosition::Fina | UnitPosition::Isol))
    {
        return true;
    }

    // The current glyph only has a closed left side (`only_init`, except `Zr`/`Cr`).
    if curr.select(Position::Medi).first().is_some_and(|u| {
        matches!(u.position, UnitPosition::Init | UnitPosition::Isol)
            && !matches!(u.unit, WrittenUnit::Zr | WrittenUnit::Cr)
    }) {
        return true;
    }

    // A lone `Aa` tail joins only an open `A` / `I` / `O`; otherwise it detaches as `Aa:isol`.
    let is_single_aa = curr.select(Position::Isol)
        == [PositionedWrittenUnit::new(
            WrittenUnit::Aa,
            UnitPosition::Isol,
        )]
        && curr.select(Position::Fina)
            == [PositionedWrittenUnit::new(
                WrittenUnit::Aa,
                UnitPosition::Fina,
            )];
    if is_single_aa {
        // The previous glyph is seen as the chain's first letter or a later one.
        let prev_form = if prev.starts_subchain {
            prev.slots.select(Position::Init)
        } else {
            prev.slots.select(Position::Medi)
        };
        let joins_aa = prev_form.last().is_some_and(|u| {
            matches!(u.unit, WrittenUnit::A | WrittenUnit::I | WrittenUnit::O)
                && matches!(u.position, UnitPosition::Init | UnitPosition::Medi)
        });
        return !joins_aa;
    }

    false
}
