//! Shared interface and helpers for built-in zero-font code tables.
//!
//! 内置免字体码表引擎的共用接口与辅助函数。
//!
//! Each built-in code-table module implements [`BuiltinTable`] for its own native letters,
//! `Nirugu`, `Nnbsp`, and 1:1 mapped punctuation, plus its sub-chain joining rules. Any
//! non-native character resets the open sub-chain state and is handed back to `shaper.rs` for
//! external character classification.
//!
//! 各内置码表模块分别实现 [`BuiltinTable`]，仅处理各自原生字母、`Nirugu`、`Nnbsp`、一对一映射标点
//! 与子链连写规则；任何非原生字符都会先重置当前子链状态，再交由 `shaper.rs` 统一归类。

use mongol_norm::{Position, PositionedWrittenUnit, WrittenUnit};

use super::run::{push_letter, slot_position, Letter, RunBuilder, Slots, Token};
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
    Nirugu,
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

    /// Consume one character if it belongs to this built-in table; returns `false` for any
    /// non-native character after resetting the open sub-chain state.
    ///
    /// 若字符属于当前内置码表则消费之；对非本码表字符先重置当前子链状态再返回 `false`。
    fn step(&mut self, idx: usize, ch: char, builder: &mut RunBuilder<'_>) -> bool {
        let Some(kind) = Self::classify(ch) else {
            self.reset();
            return false;
        };
        let range = idx..idx + 1;
        match kind {
            NativeChar::Letters(letters) => {
                // `Nirugu` resets `self.prev` so it never triggers glyph-pair rules like
                // `splits_before_aa` or `Tail` fusion, yet the next letter still joins it.
                let prev_is_nirugu = builder.last_token().is_some_and(Token::is_nirugu);
                let tokens = builder.tokens(range);
                let before_len = tokens.len();
                self.push_letters(tokens, idx, ch, letters);
                if prev_is_nirugu && tokens.len() > before_len {
                    if let [.., Token::Letter(nirugu), Token::Letter(first)] =
                        &mut tokens[..=before_len]
                    {
                        nirugu.joins_right = true;
                        first.joins_left = true;
                    }
                }
                return true;
            }
            NativeChar::Nirugu => push_letter(builder.tokens(range), Letter::nirugu(idx), true),
            NativeChar::Nnbsp => builder.tokens(range).push(Token::Mvs(idx)),
            NativeChar::Punctuation(mapped) => builder.passthrough_char(mapped),
        }
        self.reset();
        true
    }

    /// Describe a single native character for `shape_glyphs`, or `None` if `ch` is non-native.
    /// 为 `shape_glyphs` 描述单个原生码表字符；非原生字符返回 `None`。
    fn describe(ch: char) -> Option<(Option<String>, CompiledGlyph)> {
        Self::classify(ch).map(|kind| match kind {
            NativeChar::Letters(letters) => {
                let (name, glyph) = Self::describe_letters(letters);
                (Some(name), glyph)
            }
            NativeChar::Nirugu => (
                Some("Nirugu".to_owned()),
                CompiledGlyph::Control(WrittenUnit::Nirugu),
            ),
            NativeChar::Nnbsp => (
                Some("Mvs".to_owned()),
                CompiledGlyph::Control(WrittenUnit::Mvs),
            ),
            NativeChar::Punctuation(_) => (None, CompiledGlyph::Passthrough),
        })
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
