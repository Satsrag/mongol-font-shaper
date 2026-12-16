//! External-font engine: `harfrust` output + compiled [`FontProfile`](crate::profile::FontProfile)
//! rules become tokens.
//!
//! 外部字体引擎：把 `harfrust` 的输出与编译后的 profile 规则变成 token。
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

use super::builtin::{is_punctuation_gap, mapped_punctuation};
use super::run::{Control, Letter, RunBuilder, Slots, Token};
use super::ShapedGlyphRecord;
use crate::error::{DiagnosticIssue, Error};
use crate::profile::{CompiledGlyph, EncodingClass};
use crate::zcode::{is_zcode_punctuation, ZCodeShape};

pub(super) struct CompiledFont {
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
fn run_harfrust(cf: &CompiledFont, chars: &[char]) -> Result<Vec<(u16, u32)>, Error> {
    let mut buffer = mongolian_buffer(chars.iter().copied());
    let shaper_font = ShaperFont::new(&cf.font);
    shape(
        &shaper_font,
        &mut buffer,
        ShapeOptions::new().plan(Some(&cf.plan)),
    )
    .map_err(|e| Error::ShapeFailure(format!("{e:?}")))?;

    Ok(buffer
        .glyph_infos()
        .iter()
        .map(|info| (info.glyph_id as u16, info.cluster))
        .collect())
}

pub(super) fn glyph_records(
    cf: &CompiledFont,
    encoding: EncodingClass,
    chars: &[char],
) -> Result<Vec<ShapedGlyphRecord>, Error> {
    let glyphs = run_harfrust(cf, chars)?;
    let groups = group_by_cluster(&glyphs, chars.len());
    let mut out = Vec::with_capacity(glyphs.len());
    for group in groups {
        let single_char_gap =
            group.end == group.start + 1 && is_punctuation_gap(chars, group.start, encoding);
        for &(gid, _) in group.glyphs {
            let idx = group.start;
            let glyph_name = cf
                .font
                .glyph_name(read_fonts::types::GlyphId::new(u32::from(gid)))
                .filter(|n| !n.is_synthesized())
                .map(|n| n.as_str().to_owned());
            let mut entry = cf
                .table
                .get(gid as usize)
                .cloned()
                .unwrap_or(CompiledGlyph::NotDef);
            if single_char_gap && !matches!(entry, CompiledGlyph::Units { .. }) {
                entry = CompiledGlyph::Passthrough;
            }
            out.push(ShapedGlyphRecord {
                glyph_id: gid,
                glyph_name,
                cluster: idx,
                ch: chars[idx],
                entry,
            });
        }
    }
    Ok(out)
}

pub(super) fn tokenize<'a>(
    cf: &'a CompiledFont,
    encoding: EncodingClass,
    chars: &[char],
    builder: &mut RunBuilder<'a>,
) -> Result<(), Error> {
    let glyphs = run_harfrust(cf, chars)?;
    let groups = group_by_cluster(&glyphs, chars.len());

    if let Some(first) = groups.first().filter(|g| g.start > 0) {
        builder.passthrough(0..first.start);
    }
    for group in &groups {
        shape_group(builder, cf, encoding, chars, group);
    }

    Ok(())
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharScope {
    InScope,
    ExternalPassthrough,
    OutOfScope,
}

fn char_scope(ch: char, encoding: EncodingClass) -> CharScope {
    if is_safe_external_passthrough(ch, encoding) {
        return CharScope::ExternalPassthrough;
    }
    let cp = ch as u32;
    let in_scope = match encoding {
        EncodingClass::Unicode => !matches!(cp, 0xE000..=0xF8FF),
        EncodingClass::Pua => matches!(cp, 0xE000..=0xF8FF),
        EncodingClass::Z52 => {
            ZCodeShape::from_char(ch).is_some() || is_zcode_punctuation(ch) || cp == 0x202F
        }
    };
    if in_scope {
        CharScope::InScope
    } else {
        CharScope::OutOfScope
    }
}

fn shape_group<'a>(
    builder: &mut RunBuilder<'a>,
    cf: &'a CompiledFont,
    encoding: EncodingClass,
    chars: &[char],
    group: &ClusterGroup<'_>,
) {
    let text = &chars[group.start..group.end];
    let range = group.start..group.end;

    if text
        .iter()
        .any(|&ch| char_scope(ch, encoding) == CharScope::OutOfScope)
    {
        for (offset, &ch) in text.iter().enumerate() {
            let idx = group.start + offset;
            if char_scope(ch, encoding) == CharScope::OutOfScope {
                builder.not_def(idx, ch);
            } else {
                builder.passthrough(idx..idx + 1);
            }
        }
        return;
    }
    if char_scope(text[0], encoding) == CharScope::ExternalPassthrough {
        if encoding == EncodingClass::Unicode {
            for &(gid, _) in group.glyphs {
                if matches!(cf.table.get(gid as usize), Some(CompiledGlyph::VisibleFvs)) {
                    builder.report().push(DiagnosticIssue::VisibleFvs {
                        cluster: group.start,
                        glyph_id: gid,
                    });
                }
            }
        }
        builder.passthrough(range);
        return;
    }

    let was_in_run = builder.in_run();
    let first = text[0];

    // On Z52 (`U+202F`) and Menk PUA (`U+E263`, unless explicitly mapped to `Units`), strip
    // punctuation side-bearing gaps via `builder.flush()` and otherwise emit `Control::Mvs`
    // without `.notdef` / `UnmappedGlyph`; `RunBuilder::flush` detaches any trailing `Mvs` not
    // followed by a Mongolian letter as `U+202F`.
    let is_narrow_space_mvs = (encoding == EncodingClass::Z52 && text == ['\u{202F}'])
        || (encoding == EncodingClass::Pua
            && text == ['\u{E263}']
            && !group.glyphs.iter().any(|&(gid, _)| {
                matches!(
                    cf.table.get(gid as usize),
                    Some(CompiledGlyph::Units { .. })
                )
            }));
    if is_narrow_space_mvs {
        if is_punctuation_gap(chars, group.start, encoding) {
            builder.flush();
        } else {
            builder.tokens(range).push(Token::Control {
                cluster: group.start,
                control: Control::Mvs,
            });
        }
        return;
    }

    // On Unicode, `U+180E` / `U+202F` (when in a run or mapped in `cmap`) and `ZWNJ` (in a run)
    // still emit their control even if the font produced a silent/passthrough glyph or merged
    // `MVS + A` into one letter glyph. Only emit the fallback control when `group.glyphs` did not
    // already emit a leading `Mvs` / `Zwnj`.
    let has_notdef = group.glyphs.iter().any(|&(gid, _)| {
        matches!(
            cf.table.get(gid as usize).unwrap_or(&NOT_DEF),
            CompiledGlyph::NotDef
        )
    });
    let fallback_control = (encoding == EncodingClass::Unicode)
        .then_some(match first {
            '\u{180E}' | '\u{202F}' if was_in_run || !has_notdef => Some(Control::Mvs),
            '\u{200C}' if was_in_run => Some(Control::Zwnj),
            _ => None,
        })
        .flatten();
    let has_leading_control = fallback_control.is_some()
        && group
            .glyphs
            .iter()
            .find_map(
                |&(gid, _)| match cf.table.get(gid as usize).unwrap_or(&NOT_DEF) {
                    CompiledGlyph::Control(u) => Some(Control::from_unit(*u) == fallback_control),
                    CompiledGlyph::Units { .. } => Some(false),
                    _ => None,
                },
            )
            .unwrap_or(false);

    let mut has_token = false;
    if let Some(control) = fallback_control.filter(|_| !has_leading_control) {
        builder.tokens(range.clone()).push(Token::Control {
            cluster: group.start,
            control,
        });
        has_token = true;
    }

    let mut all_silent = true;
    for &(gid, _) in group.glyphs {
        let entry = cf.table.get(gid as usize).unwrap_or(&NOT_DEF);
        if let Some(issue) = glyph_issue(entry, gid, group.start, first) {
            builder.report().push(issue);
        }
        all_silent &= matches!(entry, CompiledGlyph::Silent);
        if let Some(token) = glyph_token(entry, group.start, builder.last_token(), encoding) {
            builder.tokens(range.clone()).push(token);
            has_token = true;
        }
    }

    // Does the group belong to the current run?
    if has_token {
        // Already added to the run above.
    } else if all_silent && (was_in_run || first == '\u{200D}') {
        // Only invisible glyphs: keep the chars in the run so a `ZWJ` still joins its neighbours.
        builder.extend_silently(range);
    } else if let Some(mapped) = (!has_notdef && text.len() == 1)
        .then(|| mapped_punctuation(first, encoding))
        .flatten()
    {
        builder.passthrough_char(mapped);
    } else {
        builder.passthrough(range);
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

// ----------------------------------------------------------------------------
// Whether to report / 要不要报错
// ----------------------------------------------------------------------------

fn glyph_issue(
    entry: &CompiledGlyph,
    gid: u16,
    cluster: usize,
    first: char,
) -> Option<DiagnosticIssue> {
    match entry {
        CompiledGlyph::VisibleFvs => Some(DiagnosticIssue::VisibleFvs {
            cluster,
            glyph_id: gid,
        }),
        CompiledGlyph::NotDef => Some(DiagnosticIssue::NotDef {
            cluster,
            codepoint: first as u32,
        }),
        CompiledGlyph::Unmapped { has_ink } => (*has_ink || !is_ignorable_mongolian_control(first))
            .then_some(DiagnosticIssue::UnmappedGlyph {
                cluster,
                glyph_id: gid,
                codepoint: first as u32,
            }),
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
