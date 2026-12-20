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

use super::run::{push_letter, Letter, RunBuilder, Slots, Token};
use super::zcode::{is_zcode_punctuation, ZCodeShape};
use super::{is_safe_external_passthrough, mapped_punctuation, ShapedGlyphRecord};
use crate::error::{DiagnosticIssue, Error};
use crate::profile::{CompiledGlyph, EncodingClass};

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
    chars: &[char],
) -> Result<Vec<ShapedGlyphRecord>, Error> {
    Ok(run_harfrust(cf, chars)?
        .into_iter()
        .map(|(gid, cluster)| {
            let idx = (cluster as usize).min(chars.len() - 1);
            let glyph_name = cf
                .font
                .glyph_name(read_fonts::types::GlyphId::new(u32::from(gid)))
                .filter(|n| !n.is_synthesized())
                .map(|n| n.as_str().to_owned());
            ShapedGlyphRecord {
                glyph_id: gid,
                glyph_name,
                cluster: idx,
                ch: chars[idx],
                entry: cf
                    .table
                    .get(gid as usize)
                    .cloned()
                    .unwrap_or(CompiledGlyph::NotDef),
            }
        })
        .collect())
}

pub(super) fn tokenize<'a>(
    cf: &'a CompiledFont,
    encoding: EncodingClass,
    chars: &[char],
    builder: &mut RunBuilder<'a>,
) -> Result<(), Error> {
    let glyphs = run_harfrust(cf, chars)?;
    let groups = group_by_cluster(&glyphs, chars.len());

    let mut gap = JoinGap::default();
    if let Some(first) = groups.first().filter(|g| g.start > 0) {
        builder.passthrough(0..first.start);
    }
    for group in &groups {
        shape_group(builder, cf, encoding, chars, group, &mut gap);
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
    gap: &mut JoinGap,
) {
    let text = &chars[group.start..group.end];
    let range = group.start..group.end;

    if text
        .iter()
        .any(|&ch| char_scope(ch, encoding) == CharScope::OutOfScope)
    {
        gap.reset();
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
        gap.reset();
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

    let was_in_mongolian = builder.in_mongolian();
    let first = text[0];

    // On Z52 (`U+202F`) and Menk PUA (`U+E263`, unless explicitly mapped to `Units`), unconditionally
    // emit `Token::Mvs` without `.notdef` / `UnmappedGlyph`; `RunBuilder::flush` detaches any
    // trailing `Mvs` not followed by a Mongolian letter as `U+202F`.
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
        builder.tokens(range).push(Token::Mvs(group.start));
        gap.reset();
        return;
    }

    // On Unicode, `U+180E` / `U+202F` (when in a Mongolian run or mapped in `cmap`) still emit
    // `Token::Mvs` even if the font produced a silent/passthrough glyph or merged `MVS + A`
    // into one letter glyph. Only emit the fallback when `group.glyphs` did not already emit a
    // leading `Mvs`.
    let has_notdef = group.glyphs.iter().any(|&(gid, _)| {
        matches!(
            cf.table.get(gid as usize).unwrap_or(&NOT_DEF),
            CompiledGlyph::NotDef
        )
    });
    let needs_mvs_fallback = encoding == EncodingClass::Unicode
        && matches!(first, '\u{180E}' | '\u{202F}')
        && (was_in_mongolian || !has_notdef);
    let has_leading_mvs = needs_mvs_fallback
        && group
            .glyphs
            .iter()
            .find_map(
                |&(gid, _)| match cf.table.get(gid as usize).unwrap_or(&NOT_DEF) {
                    CompiledGlyph::Control(u) => Some(*u == WrittenUnit::Mvs),
                    CompiledGlyph::Units { .. } => Some(false),
                    _ => None,
                },
            )
            .unwrap_or(false);

    let (leading, trailing) = if encoding == EncodingClass::Unicode {
        split_cluster_format(text)
    } else {
        (&[][..], &[][..])
    };
    let mut has_token = false;
    let mut emit_token = |token: Token<'a>, builder: &mut RunBuilder<'a>, gap: &mut JoinGap| {
        if !has_token {
            has_token = true;
            gap.feed_slice(leading, builder.last_token_mut());
        }
        gap.push_token(builder.tokens(range.clone()), token, encoding);
    };

    if needs_mvs_fallback && !has_leading_mvs {
        emit_token(Token::Mvs(group.start), builder, gap);
    }

    let mut all_silent = true;
    for &(gid, _) in group.glyphs {
        let entry = cf.table.get(gid as usize).unwrap_or(&NOT_DEF);
        if let Some(issue) = glyph_issue(entry, gid, group.start, first) {
            builder.report().push(issue);
        }
        all_silent &= matches!(entry, CompiledGlyph::Silent);
        if let Some(token) = glyph_token(entry, group.start) {
            emit_token(token, builder, gap);
        }
    }

    // Does the group belong to the current Mongolian run?
    let keep_zwnj = was_in_mongolian && encoding == EncodingClass::Unicode && first == '\u{200C}';
    let in_run =
        has_token || keep_zwnj || (all_silent && (was_in_mongolian || first == '\u{200D}'));
    if in_run {
        if !has_token {
            // Keep `FVS`/`ZWNJ`/`ZWJ` and silent glyphs inside the open Mongolian run without
            // emitting tokens (including legacy `Control(Zwnj)`, `NotDef`, `Unmapped`, or
            // `Passthrough` glyphs for `ZWNJ`).
            builder.extend_silently(range);
            gap.feed_slice(leading, builder.last_token_mut());
        }
        gap.feed_slice(trailing, builder.last_token_mut());
    } else {
        gap.reset();
        if let Some(mapped) = (!has_notdef && text.len() == 1)
            .then(|| mapped_punctuation(first, encoding))
            .flatten()
        {
            builder.passthrough_char(mapped);
        } else {
            builder.passthrough(range);
        }
    }
}

// ----------------------------------------------------------------------------
// What a glyph is / 字形是什么
// ----------------------------------------------------------------------------

fn glyph_token<'a>(entry: &'a CompiledGlyph, cluster: usize) -> Option<Token<'a>> {
    match entry {
        CompiledGlyph::Units {
            isol,
            init,
            medi,
            fina,
        } => Some(Token::Letter(Letter {
            cluster,
            slots: Slots::Compiled {
                isol,
                init,
                medi,
                fina,
            },
            joins_left: false,
            joins_right: false,
            defect: None,
        })),
        CompiledGlyph::Control(WrittenUnit::Mvs) => Some(Token::Mvs(cluster)),
        CompiledGlyph::Control(WrittenUnit::Nirugu) => Some(Token::Letter(Letter::nirugu(cluster))),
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

// ----------------------------------------------------------------------------
// Joining (`joins_left` / `joins_right`) / 左右连写状态
// ----------------------------------------------------------------------------

/// Tracks zero-width joiners (`ZWNJ` / `ZWJ`) between emitted tokens inside the current Unicode
/// Mongolian run so none of `FVS`, `ZWNJ`, or `ZWJ` ever enters [`Token`].
///
/// 跟踪当前 Unicode 蒙文 run 内相邻 token 之间的零宽连接符（`ZWNJ` / `ZWJ`），
/// 使 `FVS`、`ZWNJ`、`ZWJ` 均不进入 [`Token`] 而直接折算到字母的 `joins_left` / `joins_right`。
#[derive(Clone, Copy, Default)]
struct JoinGap {
    /// A `ZWNJ` (`U+200C`) appeared since the last token: blocks joining the preceding letter and
    /// prevents any subsequent `ZWJ` from setting `prev.joins_right`.
    broken: bool,
    /// The most recent `{ZWNJ, ZWJ}` since the last token was `ZWJ` (`U+200D`), pulling the next
    /// letter's `joins_left = true`.
    pending_zwj: bool,
}

impl JoinGap {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn feed_slice(&mut self, chars: &[char], mut prev: Option<&mut Token<'_>>) {
        for &ch in chars {
            match ch {
                '\u{200C}' => {
                    self.broken = true;
                    self.pending_zwj = false;
                }
                '\u{200D}' => {
                    if !self.broken {
                        if let Some(Token::Letter(letter)) = prev.as_deref_mut() {
                            letter.joins_right = true;
                        }
                    }
                    self.pending_zwj = true;
                }
                _ => {}
            }
        }
    }

    fn push_token<'a>(
        &mut self,
        tokens: &mut Vec<Token<'a>>,
        token: Token<'a>,
        encoding: EncodingClass,
    ) {
        match token {
            Token::Mvs(cluster) => {
                tokens.push(Token::Mvs(cluster));
                self.reset();
            }
            Token::Letter(mut letter) => {
                let join_prev = !self.broken
                    && matches!(
                        tokens.last(),
                        Some(Token::Letter(prev))
                            if letter.is_nirugu()
                                || prev.is_nirugu()
                                || encoding != EncodingClass::Pua
                                || !pua_pair_cannot_join(prev, &letter.slots)
                    );
                if !join_prev {
                    letter.joins_left = self.pending_zwj;
                }
                push_letter(tokens, letter, join_prev);
                self.reset();
            }
        }
    }
}

/// Leading and trailing format-character slices (`FVS1–FVS4`, `ZWNJ`, `ZWJ`) of a cluster.
/// When `text` consists solely of format characters, returns `(text, &[])`.
fn split_cluster_format(text: &[char]) -> (&[char], &[char]) {
    let lead_end = text
        .iter()
        .position(|&c| !is_format_char(c))
        .unwrap_or(text.len());
    let trail_start = text
        .iter()
        .rposition(|&c| !is_format_char(c))
        .map_or(text.len(), |i| i + 1);
    (&text[..lead_end], &text[trail_start..])
}

fn is_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{200C}' | '\u{200D}'
    )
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
        let prev_form = if !prev.joins_left {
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

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::super::run::Run;
    use super::*;

    fn letter_token(cluster: usize, unit: WrittenUnit) -> Token<'static> {
        Token::Letter(Letter {
            cluster,
            slots: Slots::Single([
                PositionedWrittenUnit::new(unit, UnitPosition::Isol),
                PositionedWrittenUnit::new(unit, UnitPosition::Init),
                PositionedWrittenUnit::new(unit, UnitPosition::Medi),
                PositionedWrittenUnit::new(unit, UnitPosition::Fina),
            ]),
            joins_left: false,
            joins_right: false,
            defect: None,
        })
    }

    /// Feed one Unicode cluster into `builder` + `gap` with the given emitted tokens.
    fn feed_cluster(
        builder: &mut RunBuilder<'_>,
        gap: &mut JoinGap,
        chars: &[char],
        range: Range<usize>,
        emitted: &[Token<'static>],
    ) {
        let (leading, trailing) = split_cluster_format(&chars[range.clone()]);
        if emitted.is_empty() {
            builder.extend_silently(range);
            gap.feed_slice(leading, builder.last_token_mut());
        } else {
            gap.feed_slice(leading, builder.last_token_mut());
            for &tok in emitted {
                gap.push_token(builder.tokens(range.clone()), tok, EncodingClass::Unicode);
            }
        }
        gap.feed_slice(trailing, builder.last_token_mut());
    }

    /// Run a sequence of `(cluster_range, emitted_tokens)` and return the resulting `(joins_left, joins_right)`
    /// pairs for every `Token::Letter` before flushing.
    fn letter_joins(
        chars: &[char],
        clusters: &[(Range<usize>, Vec<Token<'static>>)],
    ) -> Vec<(bool, bool)> {
        let mut builder = RunBuilder::new(chars, true);
        let mut gap = JoinGap::default();
        for (range, emitted) in clusters {
            feed_cluster(&mut builder, &mut gap, chars, range.clone(), emitted);
        }
        builder
            .tokens(chars.len()..chars.len())
            .iter()
            .filter_map(|t| match t {
                Token::Letter(l) => Some((l.joins_left, l.joins_right)),
                Token::Mvs(_) => None,
            })
            .collect()
    }

    #[test]
    fn joins_left_right_for_zwj_and_zwnj_combinations() {
        let a = |c| letter_token(c, WrittenUnit::A);
        let b = |c| letter_token(c, WrittenUnit::B);

        // `a + b`
        let chars = ['ᠠ', 'ᠪ'];
        assert_eq!(
            letter_joins(&chars, &[(0..1, vec![a(0)]), (1..2, vec![b(1)])]),
            vec![(false, true), (true, false)]
        );

        // `a + ZWNJ + b`
        let chars = ['ᠠ', '\u{200C}', 'ᠪ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[(0..1, vec![a(0)]), (1..2, vec![]), (2..3, vec![b(2)])]
            ),
            vec![(false, false), (false, false)]
        );

        // `ZWJ + a` (separate and merged clusters)
        let chars = ['\u{200D}', 'ᠠ'];
        assert_eq!(
            letter_joins(&chars, &[(0..1, vec![]), (1..2, vec![a(1)])]),
            vec![(true, false)]
        );
        assert_eq!(
            letter_joins(&chars, &[(0..2, vec![a(0)])]),
            vec![(true, false)]
        );

        // `a + ZWJ` (separate and merged clusters)
        let chars = ['ᠠ', '\u{200D}'];
        assert_eq!(
            letter_joins(&chars, &[(0..1, vec![a(0)]), (1..2, vec![])]),
            vec![(false, true)]
        );
        assert_eq!(
            letter_joins(&chars, &[(0..2, vec![a(0)])]),
            vec![(false, true)]
        );

        // `ZWJ + a + ZWJ` (separate and merged clusters)
        let chars = ['\u{200D}', 'ᠠ', '\u{200D}'];
        assert_eq!(
            letter_joins(
                &chars,
                &[(0..1, vec![]), (1..2, vec![a(1)]), (2..3, vec![])]
            ),
            vec![(true, true)]
        );
        assert_eq!(
            letter_joins(&chars, &[(0..3, vec![a(0)])]),
            vec![(true, true)]
        );

        // `a + ZWJ + ZWNJ + b`
        let chars = ['ᠠ', '\u{200D}', '\u{200C}', 'ᠪ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![]),
                    (2..3, vec![]),
                    (3..4, vec![b(3)]),
                ]
            ),
            vec![(false, true), (false, false)]
        );

        // `a + ZWNJ + ZWJ + b` (separate and merged `[ZWJ, b]`)
        let chars = ['ᠠ', '\u{200C}', '\u{200D}', 'ᠪ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![]),
                    (2..3, vec![]),
                    (3..4, vec![b(3)]),
                ]
            ),
            vec![(false, false), (true, false)]
        );
        assert_eq!(
            letter_joins(
                &chars,
                &[(0..1, vec![a(0)]), (1..2, vec![]), (2..4, vec![b(2)])]
            ),
            vec![(false, false), (true, false)]
        );

        // `a + ZWJ + ZWNJ + ZWJ + b`
        let chars = ['ᠠ', '\u{200D}', '\u{200C}', '\u{200D}', 'ᠪ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![]),
                    (2..3, vec![]),
                    (3..4, vec![]),
                    (4..5, vec![b(4)]),
                ]
            ),
            vec![(false, true), (true, false)]
        );

        // Merged `[a, ZWNJ, ZWJ]` standalone and followed by `b`
        let chars = ['ᠠ', '\u{200C}', '\u{200D}'];
        assert_eq!(
            letter_joins(&chars, &[(0..3, vec![a(0)])]),
            vec![(false, false)]
        );
        let chars = ['ᠠ', '\u{200C}', '\u{200D}', 'ᠪ'];
        assert_eq!(
            letter_joins(&chars, &[(0..3, vec![a(0)]), (3..4, vec![b(3)])]),
            vec![(false, false), (true, false)]
        );
    }

    #[test]
    fn multi_glyph_and_nirugu_join_flags() {
        let a = |c| letter_token(c, WrittenUnit::A);
        let b = |c| letter_token(c, WrittenUnit::B);

        // Multi-glyph cluster `[ZWJ, a, b, ZWJ]` -> internal pair joins, leading ZWJ on first,
        // trailing ZWJ on last.
        let chars = ['\u{200D}', 'ᠠ', 'ᠪ', '\u{200D}'];
        assert_eq!(
            letter_joins(&chars, &[(0..4, vec![a(0), b(0)])]),
            vec![(true, true), (true, true)]
        );

        // Merged ligature cluster `[a, ZWJ, b]` -> interior ZWJ does not become a trailing join.
        let chars = ['ᠠ', '\u{200D}', 'ᠪ'];
        assert_eq!(
            letter_joins(&chars, &[(0..3, vec![a(0)])]),
            vec![(false, false)]
        );

        // `a + ZWNJ + [g1, g2]` -> ZWNJ breaks before g1, internal pair `(g1, g2)` still joins.
        let chars = ['ᠠ', '\u{200C}', 'ᠪ', 'ᠠ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[(0..1, vec![a(0)]), (1..2, vec![]), (2..4, vec![b(2), a(2)])]
            ),
            vec![(false, false), (false, true), (true, false)]
        );

        // `a + ZWNJ + Nirugu` and `Nirugu + ZWNJ + a`
        let chars = ['ᠠ', '\u{200C}', '\u{180A}'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![]),
                    (2..3, vec![Token::Letter(Letter::nirugu(2))]),
                ]
            ),
            vec![(false, false), (false, false)]
        );
        let chars = ['\u{180A}', '\u{200C}', 'ᠠ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![Token::Letter(Letter::nirugu(0))]),
                    (1..2, vec![]),
                    (2..3, vec![a(2)]),
                ]
            ),
            vec![(false, false), (false, false)]
        );
    }

    fn finish_runs(chars: &[char], clusters: &[(Range<usize>, Vec<Token<'static>>)]) -> Vec<Run> {
        let mut builder = RunBuilder::new(chars, true);
        let mut gap = JoinGap::default();
        for (range, emitted) in clusters {
            feed_cluster(&mut builder, &mut gap, chars, range.clone(), emitted);
        }
        let (runs, diag) = builder.finish();
        assert!(diag.is_clean(), "{diag:?}");
        runs
    }

    #[test]
    fn mvs_with_zwj_and_zwnj_flush_behavior() {
        let a = |c| letter_token(c, WrittenUnit::A);
        let b = |c| letter_token(c, WrittenUnit::B);

        // `a + MVS + ZWJ + b`: `a` is Isol, `b` joins left (`Fina`).
        let chars = ['ᠠ', '\u{180E}', '\u{200D}', 'ᠪ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![Token::Mvs(1)]),
                    (2..3, vec![]),
                    (3..4, vec![b(3)]),
                ]
            ),
            vec![(false, false), (true, false)]
        );

        // `a + MVS + ZWJ + Nirugu`: `Nirugu` after `MVS + ZWJ` still picks up `joins_left`.
        let chars = ['ᠠ', '\u{180E}', '\u{200D}', '\u{180A}'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![Token::Mvs(1)]),
                    (2..3, vec![]),
                    (3..4, vec![Token::Letter(Letter::nirugu(3))]),
                ]
            ),
            vec![(false, false), (true, false)]
        );

        // `a + ZWJ + MVS`: `a` keeps `Init`, trailing MVS detaches as `\u{202F}`.
        let runs = finish_runs(
            &['ᠠ', '\u{200D}', '\u{180E}'],
            &[
                (0..1, vec![a(0)]),
                (1..2, vec![]),
                (2..3, vec![Token::Mvs(2)]),
            ],
        );
        assert_eq!(runs.len(), 2);
        assert!(matches!(
            &runs[0],
            Run::Mongolian { units, .. }
                if units == &[PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init)]
        ));
        assert!(matches!(&runs[1], Run::Passthrough(s) if s == "\u{202F}"));

        // `a + MVS + ZWJ`: `a` stays `Isol`, trailing MVS detaches as `\u{202F}`.
        let runs = finish_runs(
            &['ᠠ', '\u{180E}', '\u{200D}'],
            &[
                (0..1, vec![a(0)]),
                (1..2, vec![Token::Mvs(1)]),
                (2..3, vec![]),
            ],
        );
        assert_eq!(runs.len(), 2);
        assert!(matches!(
            &runs[0],
            Run::Mongolian { units, .. }
                if units == &[PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol)]
        ));
        assert!(matches!(&runs[1], Run::Passthrough(s) if s == "\u{202F}"));

        // `ZWJ + MVS` -> passthrough `"\u{200D}\u{202F}"`
        let runs = finish_runs(
            &['\u{200D}', '\u{180E}'],
            &[(0..1, vec![]), (1..2, vec![Token::Mvs(1)])],
        );
        assert_eq!(runs.len(), 1);
        assert!(matches!(&runs[0], Run::Passthrough(s) if s == "\u{200D}\u{202F}"));

        // `ZWJ + ZWNJ + MVS` -> passthrough `"\u{200D}\u{200C}\u{202F}"`
        let runs = finish_runs(
            &['\u{200D}', '\u{200C}', '\u{180E}'],
            &[(0..1, vec![]), (1..2, vec![]), (2..3, vec![Token::Mvs(2)])],
        );
        assert_eq!(runs.len(), 1);
        assert!(matches!(
            &runs[0],
            Run::Passthrough(s) if s == "\u{200D}\u{200C}\u{202F}"
        ));
    }
}
