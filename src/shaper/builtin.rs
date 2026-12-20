//! Shared interface and helpers for built-in zero-font code tables.
//!
//! 内置免字体码表引擎的共用接口与辅助函数。
//!
//! Each built-in code-table module implements [`BuiltinTable`] with its own complete character
//! classification ([`CharClass`]: native letters including `Nirugu`, `Nnbsp`, passthrough text /
//! mapped punctuation, and out-of-scope `NotDef`) plus its sub-chain joining rules.
//!
//! 各内置码表模块分别实现 [`BuiltinTable`]，各自负责完整的字符分类（[`CharClass`]：原生字母含
//! `Nirugu`、`Nnbsp`、透传字符/映射标点以及域外 `NotDef`）与子链连写规则。

use mongol_norm::{Position, PositionedWrittenUnit, WrittenUnit};

use super::run::{slot_position, Letter, RunBuilder, Slots, Token};
use crate::profile::CompiledGlyph;

const POSITIONS: [Position; 4] = [
    Position::Isol,
    Position::Init,
    Position::Medi,
    Position::Fina,
];

/// Complete classification of an input character for a built-in code-table engine.
/// 内置码表引擎对输入字符的完整分类结果。
pub(super) enum CharClass<L> {
    Letters(L),
    /// Emits `Token::Mvs`; any trailing `Mvs` without a following Mongolian letter is detached
    /// as `U+202F` by `RunBuilder::flush`.
    Nnbsp,
    /// Character emitted verbatim as passthrough (mapped encoding punctuation or safe external text).
    Passthrough(char),
    /// Out-of-scope or unassigned codepoint reported as `.notdef` and passed through verbatim.
    NotDef,
}

/// Stateful interface implemented by each built-in zero-font code table.
/// 各内置免字体码表实现的有状态接口。
pub(super) trait BuiltinTable: Default {
    type Letters;

    fn classify(ch: char) -> CharClass<Self::Letters>;

    fn push_letters(
        &mut self,
        tokens: &mut Vec<Token<'_>>,
        cluster: usize,
        ch: char,
        letters: Self::Letters,
    );

    fn describe_letters(letters: Self::Letters) -> (String, CompiledGlyph);

    fn reset(&mut self);

    /// Consume one character according to this built-in table's classification, resetting the
    /// open sub-chain state whenever a non-letter character is encountered.
    ///
    /// 按当前内置码表的分类结果消费单个字符；遇到非字母字符时重置当前子链状态。
    fn step(&mut self, idx: usize, ch: char, builder: &mut RunBuilder<'_>) {
        let range = idx..idx + 1;
        match Self::classify(ch) {
            CharClass::Letters(letters) => {
                self.push_letters(builder.tokens(range), idx, ch, letters);
                return;
            }
            CharClass::Nnbsp => builder.tokens(range).push(Token::Mvs(idx)),
            CharClass::Passthrough(mapped) => builder.passthrough_char(mapped),
            CharClass::NotDef => builder.not_def(idx, ch),
        }
        self.reset();
    }

    /// Describe a single character for `shape_glyphs`.
    /// 为 `shape_glyphs` 描述单个字符。
    fn describe(ch: char) -> (Option<String>, CompiledGlyph) {
        match Self::classify(ch) {
            CharClass::Letters(letters) => {
                let (name, glyph) = Self::describe_letters(letters);
                (Some(name), glyph)
            }
            CharClass::Nnbsp => (
                Some("Mvs".to_owned()),
                CompiledGlyph::Control(WrittenUnit::Mvs),
            ),
            CharClass::Passthrough(_) => (None, CompiledGlyph::Passthrough),
            CharClass::NotDef => (None, CompiledGlyph::NotDef),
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
