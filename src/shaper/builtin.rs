//! Built-in zero-font engines: native Menksoft PUA and ZCode / Z52 code tables become tokens.
//!
//! 内置免字体引擎：仅处理蒙科立私用区与 ZCode / Z52 各自原生码表字符，并将其转换为 token。
//!
//! Both engines know only their own native letters, `Nirugu`, `Nnbsp`, and 1:1 mapped punctuation,
//! plus sub-chain joining / ZCode `Tail` fusion rules. Any non-native character resets the open
//! sub-chain state and is handed back to `shaper.rs` for external character classification.
//!
//! 两个引擎仅认识各自原生码表中的字母、`Nirugu`、`Nnbsp` 与一对一映射标点，以及子链连写和
//! ZCode `Tail` 融合规则；任何非原生字符都会先重置当前子链状态，再交由 `shaper.rs` 统一归类。

use mongol_norm::{Position, PositionedWrittenUnit, WrittenUnit};

use super::run::{slot_position, Control, Defect, Letter, RunBuilder, Slots, Token};
use crate::menk_pua::{
    is_menk_char_only_fina, is_menk_char_only_init, is_menk_pua_nirugu, is_menk_pua_nnbsp,
    menk_char_shapes, menk_pua_punctuation, MenkShape,
};
use crate::profile::CompiledGlyph;
use crate::zcode::{is_zcode_nirugu, zcode_punctuation, ZCodeShape};

const POSITIONS: [Position; 4] = [
    Position::Isol,
    Position::Init,
    Position::Medi,
    Position::Fina,
];

fn letter<'a>(cluster: usize, slots: Slots<'a>, starts_subchain: bool) -> Token<'a> {
    Token::Letter(Letter {
        cluster,
        slots,
        starts_subchain,
        defect: None,
    })
}

fn control<'a>(cluster: usize, control: Control) -> Token<'a> {
    Token::Control { cluster, control }
}

/// Stateful cursor for a built-in zero-font code table.
/// 内置免字体码表的有状态游标。
pub(super) enum Builtin {
    Menk(Option<MenkShape>),
    ZCode(Option<ZCodeShape>),
}

impl Builtin {
    pub(super) const fn menk() -> Self {
        Self::Menk(None)
    }

    pub(super) const fn zcode() -> Self {
        Self::ZCode(None)
    }

    /// Consume one character if it belongs to this built-in table; returns `false` for any
    /// non-native character after resetting the open sub-chain state (`prev = None`).
    ///
    /// 若字符属于当前内置码表则消费之；对非本码表字符先重置当前子链状态（`prev = None`）再返回 `false`。
    pub(super) fn step(&mut self, idx: usize, ch: char, builder: &mut RunBuilder<'_>) -> bool {
        let range = idx..idx + 1;
        match self {
            Self::Menk(prev) => {
                let Some(kind) = classify_menk(ch) else {
                    *prev = None;
                    return false;
                };
                match kind {
                    MenkChar::Letters(shapes) => {
                        push_menk_char(builder.tokens(range), prev, idx, ch, shapes);
                        return true;
                    }
                    MenkChar::Nirugu => builder.tokens(range).push(control(idx, Control::Nirugu)),
                    MenkChar::Nnbsp => builder.tokens(range).push(control(idx, Control::Mvs)),
                    MenkChar::Punctuation(mapped) => builder.passthrough_char(mapped),
                }
                *prev = None;
                true
            }
            Self::ZCode(prev) => {
                let Some(kind) = classify_zcode(ch) else {
                    *prev = None;
                    return false;
                };
                match kind {
                    ZCodeChar::Letter(shape) => {
                        push_zcode_letter(builder.tokens(range), prev, idx, shape);
                        return true;
                    }
                    ZCodeChar::Nirugu => builder.tokens(range).push(control(idx, Control::Nirugu)),
                    ZCodeChar::Nnbsp => builder.tokens(range).push(control(idx, Control::Mvs)),
                    ZCodeChar::Punctuation(mapped) => builder.passthrough_char(mapped),
                }
                *prev = None;
                true
            }
        }
    }

    /// Describe a single native character for `shape_glyphs`, or `None` if `ch` is non-native.
    /// 为 `shape_glyphs` 描述单个原生码表字符；非原生字符返回 `None`。
    pub(super) fn describe(&self, ch: char) -> Option<(Option<String>, CompiledGlyph)> {
        match self {
            Self::Menk(_) => classify_menk(ch).map(|kind| match kind {
                MenkChar::Letters(shapes) => {
                    let name = shapes
                        .iter()
                        .map(|s| s.name())
                        .collect::<Vec<_>>()
                        .join("+");
                    let letters: Vec<_> = shapes.iter().map(|&s| menk_slots(s)).collect();
                    (Some(name), compiled_units(&letters))
                }
                MenkChar::Nirugu => (
                    Some("Nirugu".to_owned()),
                    CompiledGlyph::Control(WrittenUnit::Nirugu),
                ),
                MenkChar::Nnbsp => (
                    Some("Mvs".to_owned()),
                    CompiledGlyph::Control(WrittenUnit::Mvs),
                ),
                MenkChar::Punctuation(_) => (None, CompiledGlyph::Passthrough),
            }),
            Self::ZCode(_) => classify_zcode(ch).map(|kind| match kind {
                ZCodeChar::Nirugu => (
                    Some("Nirugu".to_owned()),
                    CompiledGlyph::Control(WrittenUnit::Nirugu),
                ),
                ZCodeChar::Letter(shape) => (
                    Some(shape.name().to_owned()),
                    compiled_units(&[zcode_slots(shape)]),
                ),
                ZCodeChar::Nnbsp => (
                    Some("Mvs".to_owned()),
                    CompiledGlyph::Control(WrittenUnit::Mvs),
                ),
                ZCodeChar::Punctuation(_) => (None, CompiledGlyph::Passthrough),
            }),
        }
    }
}

// ============================================================================
// Menksoft PUA
// ============================================================================

enum MenkChar {
    /// One or more letter shapes.
    Letters(&'static [MenkShape]),
    Nirugu,
    /// `U+E263`: emits `Control::Mvs`; any trailing `Mvs` without a following Mongolian letter
    /// is detached as `U+202F` by `RunBuilder::flush`.
    Nnbsp,
    /// One of the 45 Menk PUA non-letter codepoints, written out as its standard Unicode char.
    Punctuation(char),
}

fn classify_menk(ch: char) -> Option<MenkChar> {
    if let Some(shapes) = menk_char_shapes(ch) {
        Some(MenkChar::Letters(shapes))
    } else if is_menk_pua_nirugu(ch) {
        Some(MenkChar::Nirugu)
    } else if is_menk_pua_nnbsp(ch) {
        Some(MenkChar::Nnbsp)
    } else {
        menk_pua_punctuation(ch).map(MenkChar::Punctuation)
    }
}

fn menk_slots(shape: MenkShape) -> Slots<'static> {
    Slots::Single(POSITIONS.map(|position| shape.to_utn57(position)))
}

/// Append the letters of one Menk char. `prev` is the last shape of the sub-chain being built
/// (`None` when no sub-chain is open). A shape starts a new sub-chain when
/// - no sub-chain is open (the previous char was `only_fina`, a control, or there is none);
/// - its char is `only_init`;
/// - it is an `Aa` that does not follow an open `A` / `I` / `O`.
///
/// 追加一个孟克字符的字母。`prev` 是当前子链的最后一个字形（没有打开的子链时为 `None`）。
/// 字形在以下情况开启新子链：没有打开的子链（前一字符是 `only_fina`、控制符，或不存在）；
/// 所属字符是 `only_init`；它是 `Aa` 且前面不是开放的 `A` / `I` / `O`。
fn push_menk_char(
    tokens: &mut Vec<Token<'_>>,
    prev: &mut Option<MenkShape>,
    cluster: usize,
    ch: char,
    shapes: &[MenkShape],
) {
    for (i, &shape) in shapes.iter().enumerate() {
        let opens_chain = prev.is_none()
            || (i == 0 && is_menk_char_only_init(ch))
            || (shape == MenkShape::Aa
                && !matches!(
                    prev,
                    Some(MenkShape::A_INIT | MenkShape::A_MEDI | MenkShape::I | MenkShape::O)
                ));
        tokens.push(letter(cluster, menk_slots(shape), opens_chain));
        *prev = Some(shape);
    }
    if is_menk_char_only_fina(ch) {
        *prev = None;
    }
}

// ============================================================================
// ZCode / Z52
// ============================================================================

enum ZCodeChar {
    Nirugu,
    Letter(ZCodeShape),
    /// `U+202F`: emits `Control::Mvs`; any trailing `Mvs` without a following Mongolian letter
    /// is detached as `U+202F` by `RunBuilder::flush`.
    Nnbsp,
    /// One of the 21 overloaded punctuation codepoints, written out as its standard character.
    Punctuation(char),
}

fn classify_zcode(ch: char) -> Option<ZCodeChar> {
    if is_zcode_nirugu(ch) {
        Some(ZCodeChar::Nirugu)
    } else if let Some(shape) = ZCodeShape::from_char(ch) {
        Some(ZCodeChar::Letter(shape))
    } else if ch == '\u{202F}' {
        Some(ZCodeChar::Nnbsp)
    } else {
        zcode_punctuation(ch).map(ZCodeChar::Punctuation)
    }
}

fn zcode_slots(shape: ZCodeShape) -> Slots<'static> {
    Slots::Single(POSITIONS.map(|position| shape.to_utn57(position)))
}

/// Append one ZCode letter. `prev` is the last shape of the sub-chain being built (`None` when
/// no sub-chain is open).
///
/// - `Tail` fuses with a combinable `prev` into one fixed unit (`O + Tail -> Ue:fina`, ...) and
///   closes the sub-chain; with nothing to fuse with it is kept as a letter carrying a
///   [`Defect::StrayZCodeTail`], and also closes the sub-chain.
/// - Any other shape starts a new sub-chain when none is open, when it is `only_init`, or when it
///   is an `Aa` after a shape that [`splits_before_aa`](ZCodeShape::splits_before_aa).
///
/// 追加一个 ZCode 字母。`prev` 是当前子链的最后一个字形（没有打开的子链时为 `None`）。
/// `Tail` 与可组合的 `prev` 融合为一个固定 unit 并结束子链；无可融合者则作为带
/// [`Defect::StrayZCodeTail`] 的字母保留，同样结束子链。其余字形在没有打开的子链、`only_init`，
/// 或 `Aa` 跟在 `splits_before_aa` 的字形之后时开启新子链。
fn push_zcode_letter(
    tokens: &mut Vec<Token<'_>>,
    prev: &mut Option<ZCodeShape>,
    cluster: usize,
    shape: ZCodeShape,
) {
    if shape == ZCodeShape::Tail {
        let fused = prev.and_then(ZCodeShape::combine_with_tail);
        match (fused, tokens.last_mut()) {
            (Some(unit), Some(Token::Letter(last))) => last.slots = Slots::Single([unit; 4]),
            _ => tokens.push(Token::Letter(Letter {
                cluster,
                slots: zcode_slots(shape),
                starts_subchain: prev.is_none(),
                defect: Some(Defect::StrayZCodeTail),
            })),
        }
        *prev = None;
        return;
    }

    let opens_chain = prev.is_none()
        || shape.is_only_init()
        || (shape == ZCodeShape::Aa && prev.is_some_and(ZCodeShape::splits_before_aa));
    tokens.push(letter(cluster, zcode_slots(shape), opens_chain));
    *prev = (!shape.is_only_fina()).then_some(shape);
}

// ============================================================================
// `shape_glyphs` helpers / 字形描述辅助
// ============================================================================

/// The glyph of a char made of `letters`, as four positional slots: each letter takes the
/// position it would have if the char alone were written at that slot.
///
/// 由 `letters` 组成的字符对应的字形，输出四个位置槽：每个字母取该字符独立写在该槽时应有的位置。
fn compiled_units(letters: &[Slots<'static>]) -> CompiledGlyph {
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
