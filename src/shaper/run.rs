//! Engine-independent half of the shaping pipeline: tokens, the run builder, and Mongolian run
//! finishing.
//!
//! 与引擎无关的塑形管线后半段：token、run 构建器，以及蒙文 run 收尾流程。
//!
//! Engines only turn input into [`Token`]s and feed them to a [`RunBuilder`]. Everything after
//! that — picking positional units from `joins_left` / `joins_right`, validating, cleaning up
//! `Mvs` — lives here, once. [`write_mongolian_run`] reads top to bottom as the whole finishing
//! procedure.
//!
//! 引擎只负责把输入变成 [`Token`] 并交给 [`RunBuilder`]；其后的按 `joins_left` / `joins_right`
//! 取位置 units、校验、清理 `Mvs` 全部只在此处写一遍，[`write_mongolian_run`] 从上到下即是完整的收尾流程。

use std::fmt;
use std::ops::Range;

use mongol_norm::{Position, PositionedWrittenUnit, UnitPosition, WrittenUnit};

use crate::error::{DiagnosticIssue, Diagnostics};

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
    /// Joins its left neighbour (preceding letter or leading `ZWJ`).
    /// 与左侧相连（前一个字母或前置 `ZWJ`）。
    pub joins_left: bool,
    /// Joins its right neighbour (following letter or trailing `ZWJ`).
    /// 与右侧相连（后一个字母或后置 `ZWJ`）。
    pub joins_right: bool,
    pub defect: Option<Defect>,
}

impl Letter<'_> {
    pub(super) fn is_nirugu(&self) -> bool {
        matches!(
            self.slots,
            Slots::Single([unit, ..]) if unit.unit == WrittenUnit::Nirugu
        )
    }
}

impl Letter<'static> {
    /// A `Nirugu` spine extender as a joinable chain element writing `Nirugu:Control`.
    /// 作为可连写子链元素的 `Nirugu` 延音符，各位置均写出 `Nirugu:Control`。
    pub(super) fn nirugu(cluster: usize) -> Self {
        Self {
            cluster,
            slots: Slots::Single(
                [PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control); 4],
            ),
            joins_left: false,
            joins_right: false,
            defect: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Token<'a> {
    Letter(Letter<'a>),
    Mvs(usize),
}

impl Token<'_> {
    fn cluster(&self) -> usize {
        match self {
            Self::Letter(letter) => letter.cluster,
            Self::Mvs(cluster) => *cluster,
        }
    }

    pub(super) fn is_nirugu(&self) -> bool {
        matches!(self, Self::Letter(letter) if letter.is_nirugu())
    }

    fn is_mvs(&self) -> bool {
        matches!(self, Self::Mvs(_))
    }
}

/// Append `letter` to `tokens`; when `join_prev` is `true` and the last token is a
/// [`Token::Letter`], link both sides (`prev.joins_right = true`, `letter.joins_left = true`).
///
/// 向 `tokens` 追加 `letter`；当 `join_prev` 为真且前一个 token 是 [`Token::Letter`] 时，
/// 建立双侧连写（`prev.joins_right = true`、`letter.joins_left = true`）。
pub(super) fn push_letter<'a>(
    tokens: &mut Vec<Token<'a>>,
    mut letter: Letter<'a>,
    join_prev: bool,
) {
    if join_prev {
        if let Some(Token::Letter(prev)) = tokens.last_mut() {
            prev.joins_right = true;
            letter.joins_left = true;
        }
    }
    tokens.push(Token::Letter(letter));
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
    /// Source char range of the pending Mongolian run. `flush` always clears `tokens` when taking it.
    /// 待收尾蒙文 run 的源字符范围。`flush` 取出该范围时总会清空 `tokens`。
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

    pub(super) fn last_token_mut(&mut self) -> Option<&mut Token<'a>> {
        self.tokens.last_mut()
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

    /// Keep `chars[range]` inside the current Mongolian run without producing tokens (silent
    /// glyphs and in-run `FVS`/`ZWNJ`/`ZWJ`).
    /// 将 `chars[range]` 并入当前蒙文 run 但不产生 token（静默字形及 run 内的 `FVS`/`ZWNJ`/`ZWJ`）。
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
        // Detach trailing `Mvs` tokens at the end of a run (with no following Mongolian letter,
        // e.g. narrow space before punctuation or end-of-text across Menk PUA `U+E263`, ZCode
        // `U+202F`, or Unicode `U+180E`/`U+202F`) so they are emitted below as `U+202F` (Unicode
        // NNBSP) passthrough text instead of staying in the Mongolian run.
        //
        // 拆出蒙文 run 末尾无后续蒙文字母的 `Mvs`（如标点前或文末的蒙科立 PUA `U+E263`、ZCode
        // `U+202F`、Unicode `U+180E`/`U+202F`），在下方统一转为 `U+202F`（Unicode NNBSP）透传输出。
        let keep_len = self
            .tokens
            .iter()
            .rposition(|t| !t.is_mvs())
            .map_or(0, |i| i + 1);
        let tail = &self.tokens[keep_len..];
        let trailing_mvs = tail.len();
        let end = tail.first().map_or(range.end, Token::cluster);
        let tokens = &self.tokens[..keep_len];
        if !tokens.is_empty() || end > range.start {
            let units = write_mongolian_run(tokens, &mut self.report);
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
        // Emit detached trailing `Mvs` (no following Mongolian letter) as `U+202F` (Unicode NNBSP).
        // 末尾无后续蒙文字母的 `Mvs` 转为 `U+202F`（Unicode NNBSP）透传文本。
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
/// 1. `Mvs` is written as-is;
/// 2. each `Letter` (including `Nirugu`) selects its units directly via
///    `slot_position(joins_left, joins_right)`, reports any intrinsic defect, runs local start
///    (`!joins_left`) / adjacent-pair (`prev.joins_right && next.joins_left`) / end
///    (`!joins_right`) validations, and writes its units;
/// 3. drop `Mvs` that would be redundant or dangling.
///
/// 把一个蒙文 run 的 token 变成带位置的 units：`Mvs` 照写；每个 `Letter`（含 `Nirugu`）直接按
/// `slot_position(joins_left, joins_right)` 取 units，报告自身缺陷并执行局部首形（`!joins_left`）、
/// 相邻连写（`prev.joins_right && next.joins_left`）、尾形（`!joins_right`）校验后写出；最后清理多余或悬空的 `Mvs`。
pub(super) fn write_mongolian_run(
    tokens: &[Token<'_>],
    report: &mut Report,
) -> Vec<PositionedWrittenUnit> {
    let mut written: Vec<(usize, PositionedWrittenUnit)> = Vec::new();
    let mut prev_letter: Option<(bool, PositionedWrittenUnit)> = None;

    for &token in tokens {
        match token {
            Token::Mvs(cluster) => {
                let unit = PositionedWrittenUnit::new(WrittenUnit::Mvs, UnitPosition::Control);
                written.push((cluster, unit));
                prev_letter = None;
            }
            Token::Letter(letter) => {
                if let Some(Defect::StrayZCodeTail) = letter.defect {
                    report.chain_break(
                        letter.cluster,
                        format_args!("stray ZCode Tail (U+1866) without combinable predecessor"),
                    );
                }
                let units = letter
                    .slots
                    .select(slot_position(letter.joins_left, letter.joins_right));
                validate_letter(&letter, units, prev_letter, report);
                written.extend(units.iter().map(|&unit| (letter.cluster, unit)));
                prev_letter = units.last().map(|&last| (letter.joins_right, last));
            }
        }
    }

    drop_stray_mvs(&written, report)
}

/// Check a letter's start form (`!joins_left`), interior join with `prev` (when both sides join),
/// and end form (`!joins_right`); report, never repair.
/// 校验字母的首形（`!joins_left`）、与前驱的内部连写（双侧相连时）及尾形（`!joins_right`）；
/// 只报告，不修复。
fn validate_letter(
    letter: &Letter<'_>,
    units: &[PositionedWrittenUnit],
    prev: Option<(bool, PositionedWrittenUnit)>,
    report: &mut Report,
) {
    if !letter.joins_left {
        if let Some(&first) = units.first() {
            let broken = matches!(first.position, UnitPosition::Medi | UnitPosition::Fina)
                || (first.position == UnitPosition::Isol && letter.joins_right);
            if broken {
                report.chain_break(
                    letter.cluster,
                    format_args!(
                        "chain starts with non-initial form {:?}:{:?}",
                        first.unit, first.position
                    ),
                );
            }
        }
    }

    if let (Some((true, prev_unit)), true, Some(&next_unit)) =
        (prev, letter.joins_left, units.first())
    {
        if prev_unit.position != UnitPosition::Control
            && next_unit.position != UnitPosition::Control
        {
            let prev_cannot_join_right = !is_init_only(prev_unit.unit)
                && matches!(prev_unit.position, UnitPosition::Isol | UnitPosition::Fina);
            let next_cannot_join_left = !is_init_only(next_unit.unit)
                && matches!(next_unit.position, UnitPosition::Isol | UnitPosition::Init);
            if prev_cannot_join_right || next_cannot_join_left {
                report.chain_break(
                    letter.cluster,
                    format_args!(
                        "broken interior join {:?}:{:?} -> {:?}:{:?}",
                        prev_unit.unit, prev_unit.position, next_unit.unit, next_unit.position
                    ),
                );
            }
        }
    }

    if !letter.joins_right {
        if let Some(&last) = units.last() {
            // A lone letter may borrow its `Init` form as its only form.
            let borrowed_init =
                !letter.joins_left && units.len() == 1 && last.position == UnitPosition::Init;
            let broken = last.position == UnitPosition::Medi
                || (last.position == UnitPosition::Init
                    && !borrowed_init
                    && !is_init_only(last.unit))
                || (last.position == UnitPosition::Isol && letter.joins_left);
            if broken {
                report.chain_break(
                    letter.cluster,
                    format_args!(
                        "chain ends with non-final form {:?}:{:?}",
                        last.unit, last.position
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
