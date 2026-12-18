//! Engine-independent half of the shaping pipeline: tokens, the run builder, and Mongolian run
//! finishing.
//!
//! 与引擎无关的塑形管线后半段：token、run 构建器，以及蒙文 run 收尾流程。
//!
//! Engines only turn input into [`Token`]s and feed them to a [`RunBuilder`]. Everything after
//! that — cutting sub-chains, picking positional units, validating, cleaning up `Mvs` — lives
//! here, once. [`write_mongolian_run`] reads top to bottom as the whole finishing procedure.
//!
//! 引擎只负责把输入变成 [`Token`] 并交给 [`RunBuilder`]；其后的切子链、按位置取 units、
//! 校验、清理 `Mvs` 全部只在此处写一遍，[`write_mongolian_run`] 从上到下即是完整的收尾流程。

use std::fmt;
use std::ops::Range;

use mongol_norm::{Position, PositionedWrittenUnit, UnitPosition, WrittenUnit};

use crate::error::{DiagnosticIssue, Diagnostics};

/// Control characters that survive inside a Mongolian run.
/// 可以留在蒙文 run 内部的控制符。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Mvs,
    Nirugu,
}

impl Control {
    pub(super) fn from_unit(unit: WrittenUnit) -> Option<Self> {
        match unit {
            WrittenUnit::Mvs => Some(Self::Mvs),
            WrittenUnit::Nirugu => Some(Self::Nirugu),
            _ => None,
        }
    }

    fn unit(self) -> WrittenUnit {
        match self {
            Self::Mvs => WrittenUnit::Mvs,
            Self::Nirugu => WrittenUnit::Nirugu,
        }
    }
}

/// Units a letter writes at each of the four joining positions.
/// 字母在四个连写位置上各自写出的 units。
#[derive(Clone, Copy)]
pub(super) enum Slots<'a> {
    /// Compiled from a font profile: any number of units per position.
    /// 字体 profile 编译产物：每个位置任意个 unit。
    Compiled {
        isol: &'a [PositionedWrittenUnit],
        init: &'a [PositionedWrittenUnit],
        medi: &'a [PositionedWrittenUnit],
        fina: &'a [PositionedWrittenUnit],
    },
    /// Built-in code tables: exactly one unit per position, in `Isol, Init, Medi, Fina` order.
    /// 内置码表：每个位置恰好一个 unit，顺序为 `Isol, Init, Medi, Fina`。
    Single([PositionedWrittenUnit; 4]),
}

impl Slots<'_> {
    pub(super) fn select(&self, position: Position) -> &[PositionedWrittenUnit] {
        match self {
            Self::Compiled {
                isol,
                init,
                medi,
                fina,
            } => match position {
                Position::Isol => isol,
                Position::Init => init,
                Position::Medi => medi,
                Position::Fina => fina,
            },
            Self::Single(units) => std::slice::from_ref(
                &units[match position {
                    Position::Isol => 0,
                    Position::Init => 1,
                    Position::Medi => 2,
                    Position::Fina => 3,
                }],
            ),
        }
    }
}

/// A defect a letter carries by itself, independent of its neighbours.
/// 字母自身固有的缺陷，与相邻字符无关。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Defect {
    /// ZCode `Tail` (`U+1866`) that has nothing to fuse with.
    /// 无可融合前驱的 ZCode `Tail`（`U+1866`）。
    StrayZCodeTail,
}

#[derive(Clone, Copy)]
pub(super) struct Letter<'a> {
    pub cluster: usize,
    pub slots: Slots<'a>,
    /// This letter does not join the previous letter (or there is none), so a new sub-chain begins.
    /// 该字母不与前一个字母相连（或没有前一个字母），从它起开始新子链。
    pub starts_subchain: bool,
    pub defect: Option<Defect>,
}

#[derive(Clone, Copy)]
pub(super) enum Token<'a> {
    Letter(Letter<'a>),
    Control { cluster: usize, control: Control },
}

impl Token<'_> {
    fn cluster(&self) -> usize {
        match self {
            Self::Letter(letter) => letter.cluster,
            Self::Control { cluster, .. } => *cluster,
        }
    }

    fn is_nirugu(&self) -> bool {
        matches!(
            self,
            Self::Control {
                control: Control::Nirugu,
                ..
            }
        )
    }

    fn is_mvs(&self) -> bool {
        matches!(
            self,
            Self::Control {
                control: Control::Mvs,
                ..
            }
        )
    }
}

/// Position of a letter from whether it joins its left and right neighbour.
/// 由左右是否相连得到字母的连写位置。
pub(super) fn slot_position(joins_left: bool, joins_right: bool) -> Position {
    match (joins_left, joins_right) {
        (false, false) => Position::Isol,
        (false, true) => Position::Init,
        (true, true) => Position::Medi,
        (true, false) => Position::Fina,
    }
}

/// Diagnostics plus the `keep_detail` switch: when it is off, detail strings are never formatted
/// and `issues` is not stored (only counters move).
///
/// 诊断与 `keep_detail` 开关：关闭时不格式化 detail、不存 `issues`，只累加计数。
pub(super) struct Report {
    pub diagnostics: Diagnostics,
    pub keep_detail: bool,
}

impl Report {
    pub(super) fn new(keep_detail: bool) -> Self {
        Self {
            diagnostics: Diagnostics::default(),
            keep_detail,
        }
    }

    pub(super) fn push(&mut self, issue: DiagnosticIssue) {
        self.diagnostics.push(issue, self.keep_detail);
    }

    pub(super) fn detail(&self, args: fmt::Arguments<'_>) -> String {
        if self.keep_detail {
            args.to_string()
        } else {
            String::new()
        }
    }

    pub(super) fn chain_break(&mut self, cluster: usize, detail: fmt::Arguments<'_>) {
        let detail = self.detail(detail);
        self.push(DiagnosticIssue::ChainPositionBreak { cluster, detail });
    }
}

/// One run of the input text: either plain passthrough text emitted without shaping, or a shaped
/// Mongolian run.
///
/// Unlike a HarfBuzz script segment, [`Run::Mongolian`] does **not** span spaces, digits, or
/// punctuation — even Mongolian punctuation (`᠀–᠉` and mapped Menk/ZCode punctuation) and
/// Mongolian digits (`᠐–᠙`) go to [`Run::Passthrough`]. It holds only Mongolian letters plus
/// intra-word controls (`MVS`/`NNBSP`/`U+E263`, `Nirugu`, and in Unicode fonts `FVS1–FVS4`,
/// `ZWNJ`, `ZWJ`, plus any in-scope silent glyph inside an already-open run), so it is usually a
/// single word (including any narrow-space-joined suffix).
///
/// [`Run::Passthrough`] holds text emitted without shaping: spaces, punctuation, digits,
/// non-Mongolian text, mapped punctuation, detached trailing `U+202F`, and `NotDef` characters.
///
/// 输入文本切分出的一段 `Run`：要么是原样透传的文本，要么是已塑形的蒙文 run。
///
/// 与 HarfBuzz 的 script segment 不同，[`Run::Mongolian`] **不**跨越空格、数字或标点——即便是
/// 蒙文标点（`᠀–᠉` 及映射后的蒙科立/ZCode 标点）和蒙文数字（`᠐–᠙`）也归入 [`Run::Passthrough`]。
/// 它只包含蒙文字母及词内控制符（`MVS`/`NNBSP`/`U+E263`、`Nirugu`，在 Unicode 字体中还包含
/// `FVS1–FVS4`、`ZWNJ`、`ZWJ` 以及已开启的蒙文 run 内部的域内静默字形），因此通常对应单个词
/// （含窄空格连接的后缀）。
///
/// [`Run::Passthrough`] 存放不经塑形直接输出的文本：空格、标点、数字、非蒙文文本、还原后的标点、
/// 从词尾拆出的独立 `U+202F` 以及 `NotDef` 字符。
pub(super) enum Run {
    /// Text emitted without shaping (spaces, punctuation, digits, non-Mongolian text, mapped
    /// punctuation, detached trailing `U+202F`, and `NotDef` chars).
    /// 不经塑形直接输出的文本（空格、标点、数字、非蒙文、还原标点、拆出的末尾 `U+202F` 及 `NotDef`）。
    Passthrough(String),
    /// A shaped Mongolian run covering `chars[start..end]`.
    /// 覆盖 `chars[start..end]` 的已塑形蒙文 run。
    Mongolian {
        /// Cluster (char index) where the Mongolian run starts; `chars[start..end]` is its source text.
        /// 蒙文 run 起始 cluster（字符下标）；`chars[start..end]` 即其原文。
        start: usize,
        end: usize,
        units: Vec<PositionedWrittenUnit>,
    },
}

/// Collects tokens of the current Mongolian run and closes it when the text leaves Mongolian.
/// 收集当前蒙文 run 的 token，并在文本离开蒙文时收尾。
pub(super) struct RunBuilder<'a> {
    chars: &'a [char],
    runs: Vec<Run>,
    report: Report,
    /// Source char range of the pending Mongolian run (`Some` even when `tokens` is empty, e.g.
    /// a leading `ZWJ` added via `extend_silently`). `flush` always clears `tokens` when taking it.
    /// 待收尾蒙文 run 的源字符范围（即便 `tokens` 为空也为 `Some`，例如通过 `extend_silently`
    /// 并入的前导 `ZWJ`）。`flush` 取出该范围时总会清空 `tokens`。
    range: Option<Range<usize>>,
    tokens: Vec<Token<'a>>,
}

impl<'a> RunBuilder<'a> {
    pub(super) fn new(chars: &'a [char], keep_detail: bool) -> Self {
        Self {
            chars,
            runs: Vec::new(),
            report: Report::new(keep_detail),
            range: None,
            tokens: Vec::new(),
        }
    }

    pub(super) fn in_mongolian(&self) -> bool {
        self.range.is_some()
    }

    pub(super) fn report(&mut self) -> &mut Report {
        &mut self.report
    }

    pub(super) fn last_token(&self) -> Option<&Token<'a>> {
        self.tokens.last()
    }

    /// Token list of the current Mongolian run (opened if needed), whose source text now reaches
    /// `chars[range]`.
    /// 当前蒙文 run 的 token 列表（必要时新开），其原文延伸到 `chars[range]`。
    pub(super) fn tokens(&mut self, range: Range<usize>) -> &mut Vec<Token<'a>> {
        match &mut self.range {
            Some(current) => current.end = range.end,
            None => self.range = Some(range),
        }
        &mut self.tokens
    }

    /// Keep `chars[range]` inside the current Mongolian run without producing tokens (silent joiners).
    /// 将 `chars[range]` 并入当前蒙文 run 但不产生 token（静默连接符）。
    pub(super) fn extend_silently(&mut self, range: Range<usize>) {
        self.tokens(range);
    }

    /// Close the current Mongolian run and pass `chars[range]` through verbatim.
    /// 结束当前蒙文 run，并将 `chars[range]` 原样透传。
    pub(super) fn passthrough(&mut self, range: Range<usize>) {
        self.flush();
        self.push_passthrough(range);
    }

    /// Close the current Mongolian run and pass `ch` through (it may differ from the input char).
    /// 结束当前蒙文 run，并透传字符 `ch`（可与输入字符不同）。
    pub(super) fn passthrough_char(&mut self, ch: char) {
        self.flush();
        let mut buf = [0u8; 4];
        self.push_text(ch.encode_utf8(&mut buf));
    }

    /// Close the current Mongolian run, report a `.notdef` at `cluster`, and pass `ch` through.
    /// 结束当前蒙文 run，在 `cluster` 报 `.notdef` 并透传 `ch`。
    pub(super) fn not_def(&mut self, cluster: usize, ch: char) {
        self.flush();
        self.report.push(DiagnosticIssue::NotDef {
            cluster,
            codepoint: ch as u32,
        });
        let mut buf = [0u8; 4];
        self.push_text(ch.encode_utf8(&mut buf));
    }

    pub(super) fn flush(&mut self) {
        let Some(range) = self.range.take() else {
            return;
        };
        let keep_len = self
            .tokens
            .iter()
            .rposition(|t| !t.is_mvs())
            .map_or(0, |i| i + 1);
        let tail = &self.tokens[keep_len..];
        let trailing_mvs = tail.len();

        let (tokens, end) = if trailing_mvs == 0 {
            (&self.tokens[..], range.end)
        } else {
            (&self.tokens[..keep_len], tail[0].cluster())
        };
        if !tokens.is_empty() || end > range.start {
            let units = write_mongolian_run(tokens, range.start..end, self.chars, &mut self.report);
            self.report.diagnostics.shaped_unit_count += units.len();
            if units.is_empty() {
                self.push_passthrough(range.start..end);
            } else {
                self.runs.push(Run::Mongolian {
                    start: range.start,
                    end,
                    units,
                });
            }
        }
        self.tokens.clear();
        for _ in 0..trailing_mvs {
            self.push_text("\u{202F}");
        }
    }

    pub(super) fn finish(mut self) -> (Vec<Run>, Diagnostics) {
        self.flush();
        (self.runs, self.report.diagnostics)
    }

    fn push_passthrough(&mut self, range: Range<usize>) {
        let text: String = self.chars[range].iter().collect();
        self.push_text(&text);
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(Run::Passthrough(prev)) = self.runs.last_mut() {
            prev.push_str(text);
        } else {
            self.runs.push(Run::Passthrough(text.to_owned()));
        }
    }
}

// ============================================================================
// Mongolian run finishing / 蒙文 run 收尾
// ============================================================================

/// Turn the tokens of one Mongolian run into positioned units.
///
/// 1. controls are written as they are; each stretch of letters is cut into sub-chains;
/// 2. per sub-chain: decide whether it joins its neighbours, pick units by position, report
///    defects, validate, write;
/// 3. drop `Mvs` that would be redundant or dangling.
///
/// 把一个蒙文 run 的 token 变成带位置的 units：控制符照写、连续字母切成子链 →
/// 每条子链判断左右是否相连、按位置取 units、报告缺陷、校验、写出 → 清理多余或悬空的 `Mvs`。
pub(super) fn write_mongolian_run(
    tokens: &[Token<'_>],
    bounds: Range<usize>,
    chars: &[char],
    report: &mut Report,
) -> Vec<PositionedWrittenUnit> {
    let mut written: Vec<(usize, PositionedWrittenUnit)> = Vec::new();

    let mut i = 0;
    while i < tokens.len() {
        match tokens[i] {
            Token::Control { cluster, control } => {
                let unit = PositionedWrittenUnit::new(control.unit(), UnitPosition::Control);
                written.push((cluster, unit));
                i += 1;
            }
            Token::Letter(_) => {
                let chain_start = i;
                i += 1;
                while let Some(Token::Letter(next)) = tokens.get(i) {
                    let prev_cluster = tokens[i - 1].cluster();
                    let separated_by_zwnj = chars
                        .get(prev_cluster + 1..=next.cluster)
                        .is_some_and(|s| s.contains(&'\u{200C}'));
                    if next.starts_subchain || separated_by_zwnj {
                        break;
                    }
                    i += 1;
                }
                let chain = Chain::new(tokens, chain_start..i, &bounds, chars);
                write_chain(&chain, &mut written, report);
            }
        }
    }

    drop_stray_mvs(&written, report)
}

/// A sub-chain: letters that are written as one joined sequence, and whether it joins the text
/// on its left / right.
/// 子链：作为一条连写序列写出的字母，以及它是否与左右文本相连。
struct Chain<'t, 'a> {
    letters: &'t [Token<'a>],
    joins_left: bool,
    joins_right: bool,
}

impl<'t, 'a> Chain<'t, 'a> {
    /// A sub-chain joins a neighbour when a `ZWJ` sits between the nearest `ZWNJ` and the chain,
    /// or when the neighbour token is `Nirugu` with no intervening `ZWNJ`. The left slice covers
    /// from after `before`'s cluster through the chain's first cluster; the right slice covers
    /// from after the chain's last cluster up to `after`'s cluster (or the run's edge).
    ///
    /// 最近 `ZWNJ` 与子链之间夹着 `ZWJ`，或相邻 token 为 `Nirugu` 且中间无 `ZWNJ`，即视为相连。
    /// 左侧切片从前驱 token 之后延伸到本子链首字母 cluster，右侧切片从末字母之后到后继 token（或 run 边缘）。
    fn new(
        tokens: &'t [Token<'a>],
        range: Range<usize>,
        bounds: &Range<usize>,
        chars: &[char],
    ) -> Self {
        let letters = &tokens[range.clone()];
        let before = range.start.checked_sub(1).map(|i| &tokens[i]);
        let after = tokens.get(range.end);

        let first = letters[0].cluster();
        let last = letters[letters.len() - 1].cluster();
        let left_bound = before.map_or(bounds.start, |t| t.cluster() + 1);
        let right_bound = after.map_or(bounds.end.min(chars.len()), Token::cluster);

        let left_slice = chars
            .get(left_bound..=first.min(chars.len().saturating_sub(1)))
            .unwrap_or(&[]);
        let right_slice = chars.get(last + 1..right_bound).unwrap_or(&[]);

        Self {
            letters,
            joins_left: joins_edge(left_slice, true, before.is_some_and(Token::is_nirugu)),
            joins_right: joins_edge(right_slice, false, after.is_some_and(Token::is_nirugu)),
        }
    }

    /// Units of every letter at the position its place in the chain gives it.
    /// 每个字母按其在子链中的位置取出的 units。
    fn picked(&self) -> Vec<Picked<'t>> {
        let m = self.letters.len();
        self.letters
            .iter()
            .enumerate()
            .map(|(k, token)| {
                let Token::Letter(letter) = token else {
                    unreachable!("a chain holds letters only")
                };
                let position =
                    slot_position(k > 0 || self.joins_left, k + 1 < m || self.joins_right);
                Picked {
                    cluster: letter.cluster,
                    units: letter.slots.select(position),
                }
            })
            .collect()
    }
}

struct Picked<'t> {
    cluster: usize,
    units: &'t [PositionedWrittenUnit],
}

/// Whether a sub-chain joins its left (`from_left = true`) or right edge: a `ZWJ` between the
/// nearest `ZWNJ` and the chain joins, as does an adjacent `Nirugu` with no `ZWNJ` in between.
fn joins_edge(slice: &[char], from_left: bool, neighbor_is_nirugu: bool) -> bool {
    let segment = if from_left {
        slice.rsplit(|&c| c == '\u{200C}').next().unwrap_or(&[])
    } else {
        slice.split(|&c| c == '\u{200C}').next().unwrap_or(&[])
    };
    let blocked_by_zwnj = segment.len() < slice.len();
    segment.contains(&'\u{200D}') || (!blocked_by_zwnj && neighbor_is_nirugu)
}

fn write_chain(
    chain: &Chain<'_, '_>,
    written: &mut Vec<(usize, PositionedWrittenUnit)>,
    report: &mut Report,
) {
    let picked = chain.picked();
    report_letter_defects(chain, report);
    validate_chain(&picked, chain.joins_left, chain.joins_right, report);
    for slot in &picked {
        written.extend(slot.units.iter().map(|&unit| (slot.cluster, unit)));
    }
}

fn report_letter_defects(chain: &Chain<'_, '_>, report: &mut Report) {
    for token in chain.letters {
        if let Token::Letter(Letter {
            cluster,
            defect: Some(Defect::StrayZCodeTail),
            ..
        }) = token
        {
            report.chain_break(
                *cluster,
                format_args!("stray ZCode Tail (U+1866) without combinable predecessor"),
            );
        }
    }
}

/// Check the chain's first form, last form and every interior join; report, never repair.
/// 校验子链的首形、尾形与每处内部连写；只报告，不修复。
fn validate_chain(picked: &[Picked<'_>], joins_left: bool, joins_right: bool, report: &mut Report) {
    let m = picked.len();

    if !joins_left {
        if let Some(&first) = picked[0].units.first() {
            let connects_right = m > 1 || joins_right;
            let broken = matches!(first.position, UnitPosition::Medi | UnitPosition::Fina)
                || (first.position == UnitPosition::Isol && connects_right);
            if broken {
                report.chain_break(
                    picked[0].cluster,
                    format_args!(
                        "chain starts with non-initial form {:?}:{:?}",
                        first.unit, first.position
                    ),
                );
            }
        }
    }

    if !joins_right {
        let last_slot = &picked[m - 1];
        if let Some(&last) = last_slot.units.last() {
            let connects_left = m > 1 || joins_left;
            // A lone letter may borrow its `Init` form as its only form.
            let borrowed_init = m == 1
                && !joins_left
                && last_slot.units.len() == 1
                && last.position == UnitPosition::Init;
            let broken = last.position == UnitPosition::Medi
                || (last.position == UnitPosition::Init
                    && !borrowed_init
                    && !is_init_only(last.unit))
                || (last.position == UnitPosition::Isol && connects_left);
            if broken {
                report.chain_break(
                    last_slot.cluster,
                    format_args!(
                        "chain ends with non-final form {:?}:{:?}",
                        last.unit, last.position
                    ),
                );
            }
        }
    }

    for pair in picked.windows(2) {
        if let (Some(&prev), Some(&next)) = (pair[0].units.last(), pair[1].units.first()) {
            let prev_cannot_join_right = !is_init_only(prev.unit)
                && matches!(prev.position, UnitPosition::Isol | UnitPosition::Fina);
            let next_cannot_join_left = !is_init_only(next.unit)
                && matches!(next.position, UnitPosition::Isol | UnitPosition::Init);
            if prev_cannot_join_right || next_cannot_join_left {
                report.chain_break(
                    pair[1].cluster,
                    format_args!(
                        "broken interior join {:?}:{:?} -> {:?}:{:?}",
                        prev.unit, prev.position, next.unit, next.position
                    ),
                );
            }
        }
    }
}

/// `Zr` and `Cr` only have a word-initial form, so they never count as a broken join.
/// `Zr`、`Cr` 只有词首形，因此不算连写断裂。
pub(super) fn is_init_only(unit: WrittenUnit) -> bool {
    matches!(unit, WrittenUnit::Zr | WrittenUnit::Cr)
}

/// Remove `Mvs` that `mongol-norm` must never see: one before a detached `Aa:isol`, before another
/// `Mvs`, or before a medial/final form is redundant (dropped); an interior `Mvs` before another
/// control (`Nirugu`) or any remaining run-end `Mvs` is dangling (dropped and reported). Note that
/// run-trailing `Mvs` tokens without a following Mongolian letter are detached as `U+202F` in
/// [`RunBuilder::flush`] before [`write_mongolian_run`] is called.
///
/// 移除不应交给 `mongol-norm` 的 `Mvs`：后接独立 `Aa:isol`、另一个 `Mvs` 或词中/词尾形的是多余的
/// （直接丢弃）；蒙文 run 内部后接其他控制符（`Nirugu`）或残余的末尾 `Mvs` 是悬空的（丢弃并报告）。
/// 注：蒙文 run 末尾无后续蒙文字母的 `Mvs` 已在 [`RunBuilder::flush`] 中统一拆出为 `U+202F`。
fn drop_stray_mvs(
    written: &[(usize, PositionedWrittenUnit)],
    report: &mut Report,
) -> Vec<PositionedWrittenUnit> {
    let mut units = Vec::with_capacity(written.len());
    for (i, &(cluster, unit)) in written.iter().enumerate() {
        if unit.unit != WrittenUnit::Mvs {
            units.push(unit);
            continue;
        }
        match written.get(i + 1).map(|&(_, next)| next) {
            Some(PositionedWrittenUnit {
                unit: WrittenUnit::Aa,
                position: UnitPosition::Isol,
            })
            | Some(PositionedWrittenUnit {
                unit: WrittenUnit::Mvs,
                ..
            })
            | Some(PositionedWrittenUnit {
                position: UnitPosition::Medi | UnitPosition::Fina,
                ..
            }) => {}
            Some(PositionedWrittenUnit {
                position: UnitPosition::Init | UnitPosition::Isol,
                ..
            }) => units.push(unit),
            None
            | Some(PositionedWrittenUnit {
                position: UnitPosition::Control,
                ..
            }) => report.chain_break(
                cluster,
                format_args!("dangling Mvs control without following initial/isolated suffix"),
            ),
        }
    }
    units
}
