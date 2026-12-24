//! Shared interface and helpers for built-in zero-font code tables.
//!
//! 内置免字体码表引擎的共用接口与辅助函数。
//!
//! Each built-in code-table module implements [`BuiltinTable`] purely positively for its own
//! native letters (including `Nirugu`), `Nnbsp`, and 1:1 mapped punctuation, plus its sub-chain
//! joining rules. Any character outside the table resets the open sub-chain state and passes
//! through verbatim without setting `handled` (cross-encoding `NotDef` is decided by `ShaperPool`).
//!
//! 各内置码表模块分别实现正向的 [`BuiltinTable`]，仅处理各自原生字母（含 `Nirugu`）、`Nnbsp`、
//! 一对一映射标点与子链连写规则；任何码表之外的字符都会先重置当前子链状态，再原样透传且不置位
//! `handled`（跨编码 `NotDef` 由 `ShaperPool` 统一判定）。

use mongol_norm::{Position, PositionedWrittenUnit};

use super::run::{slot_position, Letter, RunBuilder, Slots, Token};
use crate::profile::CompiledGlyph;

const POSITIONS: [Position; 4] = [
    Position::Isol,
    Position::Init,
    Position::Medi,
    Position::Fina,
];

/// Classification of a character belonging to a built-in code table.
/// 内置码表原生字符的分类结果。
pub(super) enum NativeChar<L> {
    Letters(L),
    /// Emits `Token::Mvs`; any trailing `Mvs` without a following Mongolian letter is detached
    /// as `U+202F` by `RunBuilder::flush`.
    Nnbsp,
    /// Encoding-specific non-letter codepoint, written out as its standard Unicode char.
    Punctuation(char),
}

/// Stateful interface implemented by each built-in zero-font code table.
/// 各内置免字体码表实现的有状态接口。
pub(super) trait BuiltinTable: Default {
    type Letters;

    fn classify(ch: char) -> Option<NativeChar<Self::Letters>>;

    fn push_letters(
        &mut self,
        tokens: &mut Vec<Token<'_>>,
        cluster: usize,
        ch: char,
        letters: Self::Letters,
    );

    fn describe_letters(letters: Self::Letters) -> (String, CompiledGlyph);

    fn reset(&mut self);

    /// Consume one character: native letters/controls/punctuation mark `handled[idx] = true`, while
    /// any character outside the table resets the open sub-chain state and passes through verbatim
    /// with `handled[idx] = false` (no `NotDef` under a standalone `Shaper`).
    ///
    /// 消费单个字符：原生字母/控制符/标点会置位 `handled[idx] = true`；码表之外的字符先重置当前子链
    /// 状态再原样透传，保持 `handled[idx] = false`（单个 `Shaper` 下不报 `NotDef`）。
    fn step(&mut self, idx: usize, ch: char, builder: &mut RunBuilder<'_>) {
        let range = idx..idx + 1;
        match Self::classify(ch) {
            Some(NativeChar::Letters(letters)) => {
                self.push_letters(builder.tokens(range), idx, ch, letters);
                return;
            }
            Some(NativeChar::Nnbsp) => builder.tokens(range).push(Token::Mvs(idx)),
            Some(NativeChar::Punctuation(mapped)) => {
                builder.mark_handled(range);
                builder.passthrough_char(mapped);
            }
            None => builder.passthrough_char(ch),
        }
        self.reset();
    }

    /// Describe a single character for `shape_glyphs`; anything outside the built-in table reports
    /// [`CompiledGlyph::NotDef`].
    /// 为 `shape_glyphs` 描述单个字符；内置码表之外的字符一律返回 [`CompiledGlyph::NotDef`]。
    fn describe(ch: char) -> (Option<String>, CompiledGlyph) {
        match Self::classify(ch) {
            Some(NativeChar::Letters(letters)) => {
                let (name, glyph) = Self::describe_letters(letters);
                (Some(name), glyph)
            }
            Some(NativeChar::Nnbsp) => (Some("Mvs".to_owned()), CompiledGlyph::Silent),
            Some(NativeChar::Punctuation(mapped)) => (
                Some(format!("Punctuation({mapped})")),
                CompiledGlyph::Silent,
            ),
            None => (None, CompiledGlyph::NotDef),
        }
    }
}

pub(super) fn single_slots(f: impl Fn(Position) -> PositionedWrittenUnit) -> Slots<'static> {
    Slots::Single(POSITIONS.map(f))
}

pub(super) fn letter<'a>(cluster: usize, slots: Slots<'a>) -> Letter<'a> {
    Letter {
        cluster,
        slots,
        joins_left: false,
        joins_right: false,
        defect: None,
    }
}

/// The glyph of a char made of `letters`, as four positional slots: each letter takes the
/// position it would have if the char alone were written at that slot.
///
/// 由 `letters` 组成的字符对应的字形，输出四个位置槽：每个字母取该字符独立写在该槽时应有的位置。
pub(super) fn compiled_units(letters: &[Slots<'static>]) -> CompiledGlyph {
    CompiledGlyph::Units {
        isol: units_at(letters, Position::Isol),
        init: units_at(letters, Position::Init),
        medi: units_at(letters, Position::Medi),
        fina: units_at(letters, Position::Fina),
    }
}

fn units_at(letters: &[Slots<'static>], position: Position) -> Box<[PositionedWrittenUnit]> {
    let joins_left = matches!(position, Position::Medi | Position::Fina);
    let joins_right = matches!(position, Position::Init | Position::Medi);
    let n = letters.len();
    letters
        .iter()
        .enumerate()
        .map(|(i, slots)| {
            let at = slot_position(i > 0 || joins_left, i + 1 < n || joins_right);
            slots.select(at)[0]
        })
        .collect()
}
