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

use super::run::{Letter, RunBuilder, Slots, Token};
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

    let tokens_before = builder.token_len();
    let mut has_token = false;
    if needs_mvs_fallback && !has_leading_mvs {
        builder.tokens(range.clone()).push(Token::Mvs(group.start));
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

    // Does the group belong to the current Mongolian run?
    let keep_zwnj = was_in_mongolian && encoding == EncodingClass::Unicode && first == '\u{200C}';
    let in_run =
        has_token || keep_zwnj || (all_silent && (was_in_mongolian || first == '\u{200D}'));
    if in_run {
        if !has_token {
            // Keep `ZWNJ` inside an open Unicode Mongolian run (even if its glyph is legacy
            // `Control(Zwnj)`, `NotDef`, `Unmapped`, or `Passthrough`) and keep silent glyphs in
            // the run without flushing into passthrough; `mark_zwnj_breaks` inspects `chars` when
            // subsequent letters are added.
            builder.extend_silently(range.clone());
        }
        if encoding == EncodingClass::Unicode {
            if text.contains(&'\u{200D}') {
                insert_zwj_tokens(
                    builder.tokens(range.clone()),
                    tokens_before,
                    group.start,
                    text,
                );
            }
            if builder.token_len() > tokens_before {
                mark_zwnj_breaks(builder.tokens(range), tokens_before, chars);
            }
        }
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
// Which letters share a sub-chain / 哪些字母同属一条子链
// ----------------------------------------------------------------------------

/// A letter starts a new sub-chain when it follows a non-letter (other than `Nirugu`, which is
/// itself a joinable letter), or — only in PUA fonts, whose glyphs are pre-joined shapes — when
/// the pair cannot join (see [`pua_pair_cannot_join`]). In Unicode fonts, [`mark_zwnj_breaks`]
/// also sets `starts_subchain` when `ZWNJ` (`U+200C`) separates two letters in `chars`.
///
/// 字母跟在非字母之后（`Nirugu` 除外，它本身就是可连写的 `Letter`），或（仅 PUA 字体，其字形是
/// 预先连好的形状）两字形无法相连时，开始新子链；在 Unicode 字体中，若两个字母在 `chars` 中被
/// `ZWNJ`（`U+200C`）隔开，[`mark_zwnj_breaks`] 也会置位 `starts_subchain`。
fn starts_subchain(prev: Option<&Token<'_>>, slots: &Slots<'_>, encoding: EncodingClass) -> bool {
    match prev {
        Some(token) if token.is_nirugu() => false,
        Some(Token::Letter(prev)) => {
            encoding == EncodingClass::Pua && pua_pair_cannot_join(prev, slots)
        }
        _ => true,
    }
}

/// Insert silent `ZWJ` placeholder letters for `'\u{200D}'` chars in a cluster group: leading
/// `ZWJ`s go before the group's tokens (clearing `starts_subchain` on the first following letter
/// so it stays joined to them), and any later `ZWJ`s go after the group's tokens.
fn insert_zwj_tokens(
    tokens: &mut Vec<Token<'_>>,
    tokens_before: usize,
    cluster_start: usize,
    text: &[char],
) {
    let leading = text.iter().take_while(|&&c| c == '\u{200D}').count();
    for offset in 0..leading {
        tokens.insert(
            tokens_before + offset,
            Token::Letter(Letter::zwj(cluster_start + offset)),
        );
    }
    if leading > 0 {
        if let Some(Token::Letter(first)) = tokens.get_mut(tokens_before + leading) {
            first.starts_subchain = false;
        }
    }
    for (offset, &ch) in text.iter().enumerate().skip(leading) {
        if ch == '\u{200D}' {
            tokens.push(Token::Letter(Letter::zwj(cluster_start + offset)));
        }
    }
}

/// Mark `starts_subchain` on any newly added `Token::Letter` separated from its immediately
/// preceding `Token::Letter` by `ZWNJ` (`U+200C`) in `chars`.
///
/// 对新加入的 `Token::Letter`，若在 `chars` 中与前一个 `Token::Letter` 之间存在 `ZWNJ`
/// （`U+200C`），则标记 `starts_subchain = true`。
fn mark_zwnj_breaks(tokens: &mut [Token<'_>], from: usize, chars: &[char]) {
    for i in from.max(1)..tokens.len() {
        let Token::Letter(prev) = tokens[i - 1] else {
            continue;
        };
        let Token::Letter(next) = &mut tokens[i] else {
            continue;
        };
        if chars
            .get(prev.cluster + 1..=next.cluster)
            .is_some_and(|s| s.contains(&'\u{200C}'))
        {
            next.starts_subchain = true;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_letter(cluster: usize, starts_subchain: bool) -> Token<'static> {
        Token::Letter(Letter {
            cluster,
            slots: Slots::Single(
                [PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol); 4],
            ),
            starts_subchain,
            defect: None,
        })
    }

    fn is_zwj(token: &Token<'_>) -> bool {
        matches!(
            token,
            Token::Letter(Letter {
                slots: Slots::Compiled {
                    isol: [],
                    init: [],
                    medi: [],
                    fina: [],
                },
                ..
            })
        )
    }

    #[test]
    fn insert_zwj_tokens_handles_merged_leading_and_trailing_zwj() {
        // Merged `['\u{200D}', 'a']` at cluster 2: inserts ZWJ before `a` and clears `starts_subchain`.
        let mut tokens = vec![dummy_letter(2, true)];
        insert_zwj_tokens(&mut tokens, 0, 2, &['\u{200D}', 'ᠠ']);
        assert_eq!(tokens.len(), 2);
        assert!(is_zwj(&tokens[0]));
        assert!(matches!(
            tokens[1],
            Token::Letter(Letter {
                cluster: 2,
                starts_subchain: false,
                ..
            })
        ));

        // Merged `['\u{200D}', '\u{200D}', 'a', '\u{200D}']` at cluster 0:
        // two leading ZWJs before `a`, one trailing ZWJ after `a`.
        let mut tokens = vec![Token::Mvs(0), dummy_letter(1, true)];
        insert_zwj_tokens(
            &mut tokens,
            1,
            1,
            &['\u{200D}', '\u{200D}', 'ᠠ', '\u{200D}'],
        );
        assert_eq!(tokens.len(), 5);
        assert!(is_zwj(&tokens[1]));
        assert!(is_zwj(&tokens[2]));
        assert!(matches!(
            tokens[3],
            Token::Letter(Letter {
                starts_subchain: false,
                ..
            })
        ));
        assert!(is_zwj(&tokens[4]));
    }

    #[test]
    fn mark_zwnj_breaks_sets_starts_subchain_across_zwnj() {
        let starts = |t: &Token<'_>| matches!(t, Token::Letter(l) if l.starts_subchain);

        // `a + ZWNJ + b`: `b` starts a new sub-chain.
        let chars = ['ᠠ', '\u{200C}', 'ᠪ'];
        let mut tokens = vec![dummy_letter(0, true), dummy_letter(2, false)];
        mark_zwnj_breaks(&mut tokens, 1, &chars);
        assert!(starts(&tokens[1]));

        // `a + ZWJ + ZWNJ + b`: `b` breaks from `ZWJ`, while `ZWJ` stays joined to `a`.
        let chars = ['ᠠ', '\u{200D}', '\u{200C}', 'ᠪ'];
        let mut tokens = vec![
            dummy_letter(0, true),
            Token::Letter(Letter::zwj(1)),
            dummy_letter(3, false),
        ];
        mark_zwnj_breaks(&mut tokens, 2, &chars);
        assert!(!starts(&tokens[1]));
        assert!(starts(&tokens[2]));

        // `a + ZWNJ + ZWJ + b` (including merged `[ZWJ, b]`): `ZWJ` breaks from `a`, `b` joins `ZWJ`.
        let chars = ['ᠠ', '\u{200C}', '\u{200D}', 'ᠪ'];
        let mut tokens = vec![dummy_letter(0, true), dummy_letter(2, false)];
        insert_zwj_tokens(&mut tokens, 1, 2, &chars[2..4]);
        mark_zwnj_breaks(&mut tokens, 1, &chars);
        assert!(is_zwj(&tokens[1]));
        assert!(starts(&tokens[1]));
        assert!(!starts(&tokens[2]));

        // `a + ZWNJ + Nirugu`: `Nirugu` breaks from `a`.
        let chars = ['ᠠ', '\u{200C}', '\u{180A}'];
        let mut tokens = vec![dummy_letter(0, true), Token::Letter(Letter::nirugu(2))];
        mark_zwnj_breaks(&mut tokens, 1, &chars);
        assert!(starts(&tokens[1]));

        // Intra-cluster `[a, ZWNJ, ZWJ]`: trailing `ZWJ` breaks from `a`.
        let chars = ['ᠠ', '\u{200C}', '\u{200D}'];
        let mut tokens = vec![dummy_letter(0, true)];
        insert_zwj_tokens(&mut tokens, 0, 0, &chars);
        mark_zwnj_breaks(&mut tokens, 0, &chars);
        assert!(is_zwj(&tokens[1]));
        assert!(starts(&tokens[1]));
    }
}
