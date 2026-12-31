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

use super::run::{push_letter, Letter, RunBuilder, Slots, Token};
use super::{ShapedGlyphRecord, BIRGA, FVS1, FVS2, FVS3, FVS4, MVS, NIRUGU, NNBSP, ZWJ, ZWNJ};
use crate::error::{DiagnosticIssue, Error};
use crate::profile::CompiledGlyph;

pub(super) struct CompiledFont {
    pub font: Font,
    pub plan: ShapePlan,
    pub table: Vec<CompiledGlyph>,
    /// Glyph IDs explicitly marking a valid/effective variation selector (e.g. `hudum.otf`'s
    /// `fvs1.valid`..`fvs4.valid`), resolved dynamically from non-synthesized glyph names.
    ///
    /// 显式标记合法生效变体选择符的字形 ID（如 `hudum.otf` 的 `fvs1.valid`..`fvs4.valid`），
    /// 在字体加载时按真实字形名动态解析。
    pub valid_fvs_gids: Vec<u16>,
}

/// Per-FVS observations collected during a single `font::tokenize` pass for [`crate::ShaperPool`].
/// 供 [`crate::ShaperPool`] 在单次 `font::tokenize` 中收集的逐 FVS 观测信息。
#[derive(Default)]
pub(crate) struct FvsObservations {
    /// Input char indices of `FVS1–FVS4` whose cluster emitted `InvalidGlyph` or `NotDef`.
    pub bad_indices: Vec<usize>,
    /// Cluster start indices (`group.start`) of clusters containing a bad FVS, used to separate
    /// FVS defects from non-FVS defects without double-counting.
    pub bad_clusters: Vec<usize>,
    /// Input char indices of `FVS1–FVS4` explicitly marked effective via `fvs1.valid`..`fvs4.valid`.
    pub valid_marker_indices: Vec<usize>,
    /// Input char indices of `FVS1–FVS4` that stayed in their own cluster as an unconsumed
    /// `Silent` glyph rather than being ligated into the base letter.
    pub leftover_silent_indices: Vec<usize>,
}

pub(super) fn find_valid_fvs_gids(font: &Font, profile: &crate::profile::FontProfile) -> Vec<u16> {
    let is_valid_fvs_name = |name: &str| {
        matches!(
            name,
            "fvs1.valid" | "fvs2.valid" | "fvs3.valid" | "fvs4.valid"
        )
    };
    let mut gids: Vec<u16> = font
        .glyph_names()
        .filter_map(|(gid, name)| {
            if !name.is_synthesized() && is_valid_fvs_name(name.as_str()) {
                u16::try_from(gid.to_u32()).ok()
            } else {
                None
            }
        })
        .collect();
    // Also honor pinned/nameless profiles (such as outline-stripped `hudum.otf` in `utn57`)
    // where `fvs1.valid`..`fvs4.valid` are bound by explicit GID in `FontProfile::rules`.
    for rule in &profile.rules {
        if rule.kind == crate::profile::RuleKind::Silent
            && rule.glyph_names.iter().any(|n| is_valid_fvs_name(n))
        {
            if let Some(gid) = rule.gid {
                if !gids.contains(&gid) {
                    gids.push(gid);
                }
            }
        }
    }
    gids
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
/// `harfrust` 对 `chars` 塑形后产出的 `(glyph id, cluster)` 列表。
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
    chars: &[char],
    builder: &mut RunBuilder<'a>,
    mut fvs_obs: Option<&mut FvsObservations>,
) -> Result<(), Error> {
    let glyphs = run_harfrust(cf, chars)?;
    let groups = group_by_cluster(&glyphs, chars.len());

    let mut gap = JoinGap::default();
    let mut pending: Vec<Token<'a>> = Vec::new();
    if let Some(first) = groups.first().filter(|g| g.start > 0) {
        builder.passthrough(0..first.start);
    }
    for group in &groups {
        shape_group(
            builder,
            cf,
            chars,
            group,
            &mut gap,
            &mut pending,
            fvs_obs.as_deref_mut(),
        );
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

/// Positive predicate for characters owned by the Unicode Hudum Mongolian font engine:
/// Nirugu (`U+180A`), FVS1–FVS4 (`U+180B..=U+180D`, `U+180F`), MVS (`U+180E`),
/// Hudum letters (`U+1820..=U+1842`), ZWNJ/ZWJ (`U+200C..=U+200D`), and NNBSP (`U+202F`).
///
/// Unicode 胡都木蒙古文字体引擎的正向支持字符判定：
/// 延音符（`U+180A`）、变体选择符 FVS1–FVS4（`U+180B..=U+180D`、`U+180F`）、MVS（`U+180E`）、
/// 胡都木字母（`U+1820..=U+1842`）、零宽连接控制符（`U+200C..=U+200D`）与 NNBSP（`U+202F`）。
fn is_supported_char(ch: char) -> bool {
    matches!(
        ch,
        NIRUGU | FVS1 | FVS2 | FVS3 | MVS | FVS4 | '\u{1820}'..='\u{1842}' | ZWNJ | ZWJ | NNBSP
    )
}

fn shape_group<'a>(
    builder: &mut RunBuilder<'a>,
    cf: &'a CompiledFont,
    chars: &[char],
    group: &ClusterGroup<'_>,
    gap: &mut JoinGap,
    pending: &mut Vec<Token<'a>>,
    fvs_obs: Option<&mut FvsObservations>,
) {
    let text = &chars[group.start..group.end];
    let range = group.start..group.end;

    if text.iter().any(|&ch| !is_supported_char(ch)) {
        gap.reset();
        for &(gid, _) in group.glyphs {
            if matches!(cf.table.get(gid as usize), Some(CompiledGlyph::Invalid)) {
                builder.report().push(DiagnosticIssue::InvalidGlyph {
                    cluster: group.start,
                    glyph_id: gid,
                });
            }
        }
        for (offset, &ch) in text.iter().enumerate() {
            if is_supported_char(ch) {
                let idx = group.start + offset;
                builder.mark_handled(idx..idx + 1);
            }
        }
        builder.passthrough(range);
        return;
    }

    // All chars in this cluster belong to Unicode Hudum Mongolian; claim them up front so a
    // genuine font missing-glyph `.notdef` reported via `glyph_issue` is never double-counted by
    // `ShaperPool`.
    //
    // 该 cluster 内所有字符都属于 Unicode 胡都木蒙古文，提前认领，避免 `glyph_issue` 已经
    // 报告的字体真实缺字 `.notdef` 被 `ShaperPool` 重复计入。
    builder.mark_handled(range.clone());

    let was_in_mongolian = builder.in_mongolian();
    let first = text[0];

    // 1. Scan `group.glyphs` once to collect diagnostics and emitted tokens.
    //    For `U+180E` (MVS) / `U+202F` (NNBSP), prepend `Token::Mvs` whenever we are inside a
    //    Mongolian run or the font maps the codepoint: profile `MVS`/`NNBSP` glyphs are `Silent`,
    //    so no duplicate `Token::Mvs` is produced while an `MVS + A` ligature cluster still yields
    //    `Token::Mvs` followed by the `A` letter token.
    //
    // 1. 单次遍历 `group.glyphs`，收集诊断信息与本组产出的 token。
    //    对于 `U+180E`（MVS）/ `U+202F`（NNBSP），只要处于蒙文 run 内或字体 `cmap` 有映射，就在
    //    最前面插入 `Token::Mvs`：profile 中 `MVS`/`NNBSP` 字形均为 `Silent`，不会重复发出
    //    `Token::Mvs`，同时 `MVS + A` 合字 cluster 仍会依次产出 `Token::Mvs` 与 `A` 字母 token。
    pending.clear();
    let mut all_silent = true;
    let mut has_notdef = false;
    let mut has_invalid_or_notdef = false;
    let mut has_valid_fvs_marker = false;
    let mut has_leftover_silent = false;
    for &(gid, _) in group.glyphs {
        let entry = cf.table.get(gid as usize).unwrap_or(&NOT_DEF);
        if let Some(issue) = glyph_issue(entry, gid, group.start, first) {
            builder.report().push(issue);
        }
        all_silent &= matches!(entry, CompiledGlyph::Silent);
        has_notdef |= matches!(entry, CompiledGlyph::NotDef);
        if fvs_obs.is_some() {
            has_invalid_or_notdef |=
                matches!(entry, CompiledGlyph::Invalid | CompiledGlyph::NotDef);
            if cf.valid_fvs_gids.contains(&gid) {
                has_valid_fvs_marker = true;
            } else if matches!(entry, CompiledGlyph::Silent) {
                has_leftover_silent = true;
            }
        }
        if let Some(token) = glyph_token(entry, group.start) {
            pending.push(token);
        }
    }
    if let Some(obs) = fvs_obs {
        if text.iter().any(|&c| matches!(c, FVS1 | FVS2 | FVS3 | FVS4)) {
            if has_invalid_or_notdef {
                obs.bad_clusters.push(group.start);
                for (off, &ch) in text.iter().enumerate() {
                    if matches!(ch, FVS1 | FVS2 | FVS3 | FVS4) {
                        obs.bad_indices.push(group.start + off);
                    }
                }
            } else if has_valid_fvs_marker {
                for (off, &ch) in text.iter().enumerate() {
                    if matches!(ch, FVS1 | FVS2 | FVS3 | FVS4) {
                        obs.valid_marker_indices.push(group.start + off);
                    }
                }
            } else if has_leftover_silent {
                let all_fvs = text.iter().all(|&c| matches!(c, FVS1 | FVS2 | FVS3 | FVS4));
                for (off, &ch) in text.iter().enumerate() {
                    if matches!(ch, FVS1 | FVS2 | FVS3 | FVS4) && (off == 0 || all_fvs) {
                        obs.leftover_silent_indices.push(group.start + off);
                    }
                }
            }
        }
    }
    if matches!(first, MVS | NNBSP) && (was_in_mongolian || !has_notdef) {
        pending.insert(0, Token::Mvs(group.start));
    }

    // 2. Check whether this group belongs to the current Mongolian run; otherwise close the run
    //    and pass the slice through verbatim. Pure-format clusters (`FVS1–FVS4`, `ZWNJ`, `ZWJ` —
    //    except standardized Birga variation selectors `U+1800 + FVS1–FVS3`, which belong to the
    //    preceding Birga punctuation) enter the Mongolian run regardless of `was_in_mongolian` or
    //    `all_silent`: invalid/unconsumed `FVS1–FVS4` still record `InvalidGlyph` / `NotDef` above
    //    without splitting the cursive word, resetting `JoinGap`, or leaking raw FVS / preceding
    //    orphan `ZWJ`/`ZWNJ` into `Run::Passthrough` (matching browser `-PDI` rendering); stray
    //    leading `ZWNJ`/`ZWJ`/`FVS` before a Mongolian word is absorbed and normalized away
    //    symmetrically with trailing controls; and standalone or non-Mongolian `ZWNJ`/`ZWJ`/`FVS`
    //    (a run with no Mongolian letters) still passes through verbatim when `RunBuilder::flush`
    //    sees empty `units`. Clusters containing a missing visible letter still pass through.
    //
    // 2. 判断该分组是否属于当前蒙文 run；不属于则结束 run 并原样透传。纯格式控制符分组
    //    （`FVS1–FVS4`、`ZWNJ`、`ZWJ`，但紧跟蒙古文起首符 `U+1800` 的标准 Birga 变体选择符
    //    `FVS1–FVS3` 除外）无论 `was_in_mongolian` 或 `all_silent` 取何值都进入蒙文 run：
    //    非法/未被消费的 `FVS1–FVS4` 仍已在上方记录 `InvalidGlyph` / `NotDef`，但不会截断
    //    连续词、重置 `JoinGap` 或将原始非法 FVS / 前置孤立 `ZWJ`/`ZWNJ` 泄漏到透传文本中
    //    （与浏览器 `-PDI` 渲染一致）；蒙文词前多余的 `ZWNJ`/`ZWJ`/`FVS` 会与词尾控制符对称地
    //    被吸收规整；而独立或非蒙文上下文中的 `ZWNJ`/`ZWJ`/`FVS`（run 内没有蒙文字母）会在
    //    `RunBuilder::flush` 看到空 `units` 时继续原样透传。包含缺失可见字母的 cluster 仍原样透传。
    let pure_format = text.iter().all(|&c| is_format_char(c));
    let is_birga_fvs =
        matches!(first, FVS1 | FVS2 | FVS3) && group.start > 0 && chars[group.start - 1] == BIRGA;
    let in_run =
        !pending.is_empty() || (pure_format && !is_birga_fvs) || (all_silent && was_in_mongolian);
    if !in_run {
        gap.reset();
        builder.passthrough(range);
        return;
    }

    // 3. Emit in physical order: leading format chars -> tokens (or silent run extension) ->
    //    trailing format chars.
    //
    // 3. 按物理顺序写入：前导格式控制符 -> token（或静默延伸 run）-> 尾随格式控制符。
    let (leading, trailing) = split_cluster_format(text);
    gap.feed_slice(leading, builder.last_token_mut());
    if pending.is_empty() {
        builder.extend_silently(range);
    } else {
        let tokens = builder.tokens(range);
        for token in pending.drain(..) {
            gap.push_token(tokens, token);
        }
    }
    gap.feed_slice(trailing, builder.last_token_mut());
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
        CompiledGlyph::Invalid => Some(DiagnosticIssue::InvalidGlyph {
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
    matches!(ch, FVS1 | FVS2 | FVS3 | MVS | FVS4 | ZWNJ | ZWJ)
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
    ///
    /// 上一个 token 之后出现过 `ZWNJ`（`U+200C`）：阻断与前一个字母的连写，并阻止后续 `ZWJ`
    /// 将 `prev.joins_right` 设为 `true`。
    broken: bool,
    /// The most recent `{ZWNJ, ZWJ}` since the last token was `ZWJ` (`U+200D`), pulling the next
    /// letter's `joins_left = true`.
    ///
    /// 上一个 token 之后最近一次出现的 `{ZWNJ, ZWJ}` 是 `ZWJ`（`U+200D`），让下一个字母的
    /// `joins_left` 为 `true`。
    pending_zwj: bool,
}

impl JoinGap {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn feed_slice(&mut self, chars: &[char], mut prev: Option<&mut Token<'_>>) {
        for &ch in chars {
            match ch {
                ZWNJ => {
                    self.broken = true;
                    self.pending_zwj = false;
                }
                ZWJ => {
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

    fn push_token<'a>(&mut self, tokens: &mut Vec<Token<'a>>, token: Token<'a>) {
        match token {
            Token::Mvs(cluster) => {
                tokens.push(Token::Mvs(cluster));
                self.reset();
            }
            Token::Letter(mut letter) => {
                let join_prev = !self.broken && matches!(tokens.last(), Some(Token::Letter(_)));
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
///
/// 提取一个 cluster 开头与结尾的格式控制符切片（`FVS1–FVS4`、`ZWNJ`、`ZWJ`）；
/// 若 `text` 全是格式控制符，则返回 `(text, &[])`。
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
    matches!(ch, FVS1 | FVS2 | FVS3 | FVS4 | ZWNJ | ZWJ)
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use mongol_norm::{PositionedWrittenUnit, UnitPosition, WrittenUnit};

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

    fn nirugu_token(cluster: usize) -> Token<'static> {
        Token::Letter(Letter {
            cluster,
            slots: Slots::Single(
                [PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control); 4],
            ),
            joins_left: false,
            joins_right: false,
            defect: None,
        })
    }

    /// Feed one Unicode cluster into `builder` + `gap` with the given emitted tokens.
    /// 将单个 Unicode cluster 及其产出的 token 送入 `builder` 和 `gap`。
    fn feed_cluster(
        builder: &mut RunBuilder<'_>,
        gap: &mut JoinGap,
        chars: &[char],
        range: Range<usize>,
        emitted: &[Token<'static>],
    ) {
        let (leading, trailing) = split_cluster_format(&chars[range.clone()]);
        gap.feed_slice(leading, builder.last_token_mut());
        if emitted.is_empty() {
            builder.extend_silently(range);
        } else {
            let tokens = builder.tokens(range);
            for &tok in emitted {
                gap.push_token(tokens, tok);
            }
        }
        gap.feed_slice(trailing, builder.last_token_mut());
    }

    /// Run a sequence of `(cluster_range, emitted_tokens)` and return the resulting `(joins_left, joins_right)`
    /// pairs for every `Token::Letter` before flushing.
    ///
    /// 依次喂入一组 `(cluster_range, emitted_tokens)`，并在 `flush` 前返回每个 `Token::Letter`
    /// 的 `(joins_left, joins_right)` 连写状态。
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
        let chars = ['ᠠ', ZWNJ, 'ᠪ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[(0..1, vec![a(0)]), (1..2, vec![]), (2..3, vec![b(2)])]
            ),
            vec![(false, false), (false, false)]
        );

        // `ZWJ + a` (separate and merged clusters)
        // `ZWJ + a`（独立 cluster 与合并 cluster）
        let chars = [ZWJ, 'ᠠ'];
        assert_eq!(
            letter_joins(&chars, &[(0..1, vec![]), (1..2, vec![a(1)])]),
            vec![(true, false)]
        );
        assert_eq!(
            letter_joins(&chars, &[(0..2, vec![a(0)])]),
            vec![(true, false)]
        );

        // `a + ZWJ` (separate and merged clusters)
        // `a + ZWJ`（独立 cluster 与合并 cluster）
        let chars = ['ᠠ', ZWJ];
        assert_eq!(
            letter_joins(&chars, &[(0..1, vec![a(0)]), (1..2, vec![])]),
            vec![(false, true)]
        );
        assert_eq!(
            letter_joins(&chars, &[(0..2, vec![a(0)])]),
            vec![(false, true)]
        );

        // `ZWJ + a + ZWJ` (separate and merged clusters)
        // `ZWJ + a + ZWJ`（独立 cluster 与合并 cluster）
        let chars = [ZWJ, 'ᠠ', ZWJ];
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
        let chars = ['ᠠ', ZWJ, ZWNJ, 'ᠪ'];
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
        // `a + ZWNJ + ZWJ + b`（独立 cluster 与合并的 `[ZWJ, b]`）
        let chars = ['ᠠ', ZWNJ, ZWJ, 'ᠪ'];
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
        let chars = ['ᠠ', ZWJ, ZWNJ, ZWJ, 'ᠪ'];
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
        // 合并 cluster `[a, ZWNJ, ZWJ]` 单独出现，以及后接 `b`
        let chars = ['ᠠ', ZWNJ, ZWJ];
        assert_eq!(
            letter_joins(&chars, &[(0..3, vec![a(0)])]),
            vec![(false, false)]
        );
        let chars = ['ᠠ', ZWNJ, ZWJ, 'ᠪ'];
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
        //
        // 多字形 cluster `[ZWJ, a, b, ZWJ]` -> 内部两个字形相连，前置 ZWJ 落在首字形，后置 ZWJ 落在末字形。
        let chars = [ZWJ, 'ᠠ', 'ᠪ', ZWJ];
        assert_eq!(
            letter_joins(&chars, &[(0..4, vec![a(0), b(0)])]),
            vec![(true, true), (true, true)]
        );

        // Merged ligature cluster `[a, ZWJ, b]` -> interior ZWJ does not become a trailing join.
        // 合字 cluster `[a, ZWJ, b]` -> 夹在中间的 ZWJ 不会变成后置连写。
        let chars = ['ᠠ', ZWJ, 'ᠪ'];
        assert_eq!(
            letter_joins(&chars, &[(0..3, vec![a(0)])]),
            vec![(false, false)]
        );

        // `a + ZWNJ + [g1, g2]` -> ZWNJ breaks before g1, internal pair `(g1, g2)` still joins.
        // `a + ZWNJ + [g1, g2]` -> ZWNJ 阻断 g1 左侧连写，内部 `(g1, g2)` 仍相连。
        let chars = ['ᠠ', ZWNJ, 'ᠪ', 'ᠠ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[(0..1, vec![a(0)]), (1..2, vec![]), (2..4, vec![b(2), a(2)])]
            ),
            vec![(false, false), (false, true), (true, false)]
        );

        // `a + ZWNJ + Nirugu` and `Nirugu + ZWNJ + a`
        // `a + ZWNJ + Nirugu` 与 `Nirugu + ZWNJ + a`
        let chars = ['ᠠ', ZWNJ, NIRUGU];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![]),
                    (2..3, vec![nirugu_token(2)]),
                ]
            ),
            vec![(false, false), (false, false)]
        );
        let chars = [NIRUGU, ZWNJ, 'ᠠ'];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![nirugu_token(0)]),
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
        let (runs, diag, _) = builder.finish();
        assert!(diag.is_clean(), "{diag:?}");
        runs
    }

    #[test]
    fn mvs_with_zwj_and_zwnj_flush_behavior() {
        let a = |c| letter_token(c, WrittenUnit::A);
        let b = |c| letter_token(c, WrittenUnit::B);

        // `a + MVS + ZWJ + b`: `a` is Isol, `b` joins left (`Fina`).
        // `a + MVS + ZWJ + b`：`a` 为孤立形（`Isol`），`b` 左侧连写（`Fina`）。
        let chars = ['ᠠ', MVS, ZWJ, 'ᠪ'];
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
        // `a + MVS + ZWJ + Nirugu`：`MVS + ZWJ` 后的 `Nirugu` 仍会设 `joins_left`。
        let chars = ['ᠠ', MVS, ZWJ, NIRUGU];
        assert_eq!(
            letter_joins(
                &chars,
                &[
                    (0..1, vec![a(0)]),
                    (1..2, vec![Token::Mvs(1)]),
                    (2..3, vec![]),
                    (3..4, vec![nirugu_token(3)]),
                ]
            ),
            vec![(false, false), (true, false)]
        );

        // `a + ZWJ + MVS`: `a` keeps `Init`, trailing MVS detaches as `NNBSP`.
        // `a + ZWJ + MVS`：`a` 保持词首形（`Init`），末尾 MVS 拆出为 `NNBSP`。
        let runs = finish_runs(
            &['ᠠ', ZWJ, MVS],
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
        assert!(matches!(&runs[1], Run::Passthrough(s) if s.chars().eq([NNBSP])));

        // `a + MVS + ZWJ`: `a` stays `Isol`, trailing MVS detaches as `NNBSP`.
        // `a + MVS + ZWJ`：`a` 保持孤立形（`Isol`），末尾 MVS 拆出为 `NNBSP`。
        let runs = finish_runs(
            &['ᠠ', MVS, ZWJ],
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
        assert!(matches!(&runs[1], Run::Passthrough(s) if s.chars().eq([NNBSP])));

        // `ZWJ + MVS` -> passthrough `[ZWJ, NNBSP]`
        // `ZWJ + MVS` -> 透传 `[ZWJ, NNBSP]`
        let runs = finish_runs(&[ZWJ, MVS], &[(0..1, vec![]), (1..2, vec![Token::Mvs(1)])]);
        assert_eq!(runs.len(), 1);
        assert!(matches!(&runs[0], Run::Passthrough(s) if s.chars().eq([ZWJ, NNBSP])));

        // `ZWJ + ZWNJ + MVS` -> passthrough `[ZWJ, ZWNJ, NNBSP]`
        // `ZWJ + ZWNJ + MVS` -> 透传 `[ZWJ, ZWNJ, NNBSP]`
        let runs = finish_runs(
            &[ZWJ, ZWNJ, MVS],
            &[(0..1, vec![]), (1..2, vec![]), (2..3, vec![Token::Mvs(2)])],
        );
        assert_eq!(runs.len(), 1);
        assert!(matches!(
            &runs[0],
            Run::Passthrough(s) if s.chars().eq([ZWJ, ZWNJ, NNBSP])
        ));
    }
}
