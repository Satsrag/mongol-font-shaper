//! Built-in zero-font engines: Menksoft PUA and ZCode / Z52 code tables become tokens.
//!
//! 内置免字体引擎：把蒙科立私用区与 ZCode / Z52 码表变成 token。
//!
//! Both engines read one char at a time and decide only two things: what kind of char it is, and
//! whether a letter joins the previous letter. The latter becomes the letter's `starts_subchain`
//! flag; the shared run pipeline does the rest.
//!
//! 两个引擎逐字符读取，只判断两件事：字符属于哪一类、字母是否与前一个字母相连。后者记为字母的
//! `starts_subchain` 标志，其余全部交给共用的 run 流程。

use mongol_norm::{Position, PositionedWrittenUnit, WrittenUnit};

use super::font::is_safe_external_passthrough;
use super::run::{slot_position, Control, Defect, Letter, RunBuilder, Slots, Token};
use super::ShapedGlyphRecord;
use crate::menk_pua::{
    is_menk_char_only_fina, is_menk_char_only_init, is_menk_pua_nirugu, is_menk_pua_nnbsp,
    menk_char_shapes, menk_pua_punctuation, MenkShape,
};
use crate::profile::{CompiledGlyph, EncodingClass};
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

// ============================================================================
// Shared punctuation translation & side-bearing gap stripping (Menk PUA / Z52)
// 共用标点映射与侧距窄空格剥离（蒙科立私用区 / Z52）
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GapSide {
    Before,
    After,
    Both,
}

const fn gap_side(ch: char, encoding: EncodingClass) -> Option<GapSide> {
    match encoding {
        EncodingClass::Pua => match ch {
            '\u{E235}'..='\u{E239}' // ᠁ ᠂ ᠃ ᠄ ᠅
            | '\u{E23C}'..='\u{E23D}' // ᠈ ᠉
            | '\u{E24E}'..='\u{E253}' // ⁈ ⁉ ! ? ; (
            | '\u{E255}' // 〈
            | '\u{E257}' // 〔
            | '\u{E259}' // 《
            | '\u{E25B}' // 『
            | '\u{E25D}' => Some(GapSide::Before), // ,
            '\u{E254}' // )
            | '\u{E256}' // 〉
            | '\u{E258}' // 〕
            | '\u{E25A}' // 》
            | '\u{E25C}' => Some(GapSide::After), // 』
            '\u{E243}' => Some(GapSide::Both), // ·
            _ => None,
        },
        EncodingClass::Z52 => match ch {
            '\u{1850}'..='\u{1855}' // ⁈ ⁉ ! ? ; (
            | '\u{1857}' // 〈
            | '\u{1859}' // 〔
            | '\u{185B}' // 《
            | '\u{185D}' // 『
            | '\u{185F}' => Some(GapSide::Before), // ,
            '\u{1856}' // )
            | '\u{1858}' // 〉
            | '\u{185A}' // 〕
            | '\u{185C}' // 》
            | '\u{185E}' => Some(GapSide::After), // 』
            '\u{184F}' => Some(GapSide::Both), // ·
            _ => None,
        },
        EncodingClass::Unicode => None,
    }
}

fn is_native_letter(ch: char, encoding: EncodingClass) -> bool {
    match encoding {
        EncodingClass::Pua => menk_char_shapes(ch).is_some(),
        EncodingClass::Z52 => !is_zcode_nirugu(ch) && ZCodeShape::from_char(ch).is_some(),
        EncodingClass::Unicode => false,
    }
}

/// Returns `true` when `chars[idx]` is a single punctuation side-bearing narrow space (`U+E263` in
/// Menk PUA, `U+202F` in ZCode / Z52) that should be stripped without shifting character indices.
///
/// Exception (Option 2): after the 5 closing brackets (`) 〉 〕 》 』`, `GapSide::After`), if the
/// narrow space is immediately followed by a native Mongolian letter of that encoding, keep it as
/// `Control::Mvs` so bracketed suffixes like `《ᠮᠣᠩᠭᠣᠯ》 + gap + ᠤᠨ` preserve `\u{180E}`.
///
/// 判断 `chars[idx]` 是否为应原位剥离（不改变字符下标）的标点侧距窄空格（蒙科立 PUA 中的
/// `U+E263`，ZCode / Z52 中的 `U+202F`）。例外：紧跟 5 个右括号（`) 〉 〕 》 』`）且后接
/// 本编码原生蒙文字母时保留为 `Control::Mvs`，以免丢弃格后缀分隔符 `\u{180E}`。
pub(super) fn is_punctuation_gap(chars: &[char], idx: usize, encoding: EncodingClass) -> bool {
    let expected_space = match encoding {
        EncodingClass::Pua => '\u{E263}',
        EncodingClass::Z52 => '\u{202F}',
        EncodingClass::Unicode => return false,
    };
    if chars.get(idx) != Some(&expected_space) {
        return false;
    }
    let prev = idx
        .checked_sub(1)
        .and_then(|i| gap_side(chars[i], encoding));
    let next_ch = chars.get(idx + 1).copied();
    let next = next_ch.and_then(|c| gap_side(c, encoding));

    matches!(next, Some(GapSide::Before | GapSide::Both))
        || matches!(prev, Some(GapSide::Both))
        || (matches!(prev, Some(GapSide::After))
            && !next_ch.is_some_and(|c| is_native_letter(c, encoding)))
}

/// Translate an encoding-specific punctuation / non-letter codepoint to standard Unicode.
/// 将特定编码的标点/非字母码位还原为标准 Unicode 字符。
pub(super) const fn mapped_punctuation(ch: char, encoding: EncodingClass) -> Option<char> {
    match encoding {
        EncodingClass::Pua => menk_pua_punctuation(ch),
        EncodingClass::Z52 => zcode_punctuation(ch),
        EncodingClass::Unicode => None,
    }
}

// ============================================================================
// Menksoft PUA
// ============================================================================

enum MenkChar {
    /// One or more letter shapes.
    Letters(&'static [MenkShape]),
    Nirugu,
    /// `U+E263`: stripped when acting as a punctuation side-bearing gap; otherwise emits
    /// `Control::Mvs` (any trailing `Mvs` without a following Mongolian letter is detached as
    /// `U+202F` by `RunBuilder::flush`).
    Nnbsp,
    /// One of the 45 Menk PUA non-letter codepoints, written out as its standard Unicode char.
    Punctuation(char),
    Passthrough,
    NotDef,
}

fn classify_menk(ch: char) -> MenkChar {
    if let Some(shapes) = menk_char_shapes(ch) {
        MenkChar::Letters(shapes)
    } else if is_menk_pua_nirugu(ch) {
        MenkChar::Nirugu
    } else if is_menk_pua_nnbsp(ch) {
        MenkChar::Nnbsp
    } else if let Some(mapped) = menk_pua_punctuation(ch) {
        MenkChar::Punctuation(mapped)
    } else if is_safe_external_passthrough(ch, EncodingClass::Pua) {
        MenkChar::Passthrough
    } else {
        MenkChar::NotDef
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

pub(super) fn tokenize_menk(chars: &[char], builder: &mut RunBuilder<'_>) {
    let mut prev = None;

    for (idx, &ch) in chars.iter().enumerate() {
        let range = idx..idx + 1;
        match classify_menk(ch) {
            MenkChar::Letters(shapes) => {
                push_menk_char(builder.tokens(range), &mut prev, idx, ch, shapes);
                continue;
            }
            MenkChar::Nirugu => builder.tokens(range).push(control(idx, Control::Nirugu)),
            MenkChar::Nnbsp if is_punctuation_gap(chars, idx, EncodingClass::Pua) => {
                builder.flush();
            }
            MenkChar::Nnbsp => builder.tokens(range).push(control(idx, Control::Mvs)),
            MenkChar::Punctuation(mapped) => builder.passthrough_char(mapped),
            MenkChar::Passthrough => builder.passthrough_char(ch),
            MenkChar::NotDef => builder.not_def(idx, ch),
        }
        prev = None;
    }
}

pub(super) fn menk_glyph_records(chars: &[char]) -> Vec<ShapedGlyphRecord> {
    glyph_records(chars, |chars, idx| match classify_menk(chars[idx]) {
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
        MenkChar::Nnbsp if is_punctuation_gap(chars, idx, EncodingClass::Pua) => {
            (None, CompiledGlyph::Passthrough)
        }
        MenkChar::Nnbsp => (
            Some("Mvs".to_owned()),
            CompiledGlyph::Control(WrittenUnit::Mvs),
        ),
        MenkChar::Punctuation(_) | MenkChar::Passthrough => (None, CompiledGlyph::Passthrough),
        MenkChar::NotDef => (None, CompiledGlyph::NotDef),
    })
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
    Passthrough,
    NotDef,
}

fn classify_zcode(ch: char) -> ZCodeChar {
    if is_zcode_nirugu(ch) {
        ZCodeChar::Nirugu
    } else if let Some(shape) = ZCodeShape::from_char(ch) {
        ZCodeChar::Letter(shape)
    } else if ch == '\u{202F}' {
        ZCodeChar::Nnbsp
    } else if let Some(mapped) = zcode_punctuation(ch) {
        ZCodeChar::Punctuation(mapped)
    } else if ch == '\u{1807}' || is_safe_external_passthrough(ch, EncodingClass::Z52) {
        // `z52.otf` natively passes through all 10 standard Mongolian punctuation marks `U+1800..=U+1809`
        // (including `U+1807`) in addition to the 21 overloaded punctuation codepoints `U+184F..=U+1863`.
        ZCodeChar::Passthrough
    } else {
        ZCodeChar::NotDef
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

pub(super) fn tokenize_zcode(chars: &[char], builder: &mut RunBuilder<'_>) {
    let mut prev = None;

    for (idx, &ch) in chars.iter().enumerate() {
        let range = idx..idx + 1;
        match classify_zcode(ch) {
            ZCodeChar::Letter(shape) => {
                push_zcode_letter(builder.tokens(range), &mut prev, idx, shape);
                continue;
            }
            ZCodeChar::Nirugu => builder.tokens(range).push(control(idx, Control::Nirugu)),
            ZCodeChar::Nnbsp if is_punctuation_gap(chars, idx, EncodingClass::Z52) => {
                builder.flush();
            }
            ZCodeChar::Nnbsp => builder.tokens(range).push(control(idx, Control::Mvs)),
            ZCodeChar::Punctuation(mapped) => builder.passthrough_char(mapped),
            ZCodeChar::Passthrough => builder.passthrough_char(ch),
            ZCodeChar::NotDef => builder.not_def(idx, ch),
        }
        prev = None;
    }
}

pub(super) fn zcode_glyph_records(chars: &[char]) -> Vec<ShapedGlyphRecord> {
    glyph_records(chars, |chars, idx| match classify_zcode(chars[idx]) {
        ZCodeChar::Nirugu => (
            Some("Nirugu".to_owned()),
            CompiledGlyph::Control(WrittenUnit::Nirugu),
        ),
        ZCodeChar::Letter(shape) => (
            Some(shape.name().to_owned()),
            compiled_units(&[zcode_slots(shape)]),
        ),
        ZCodeChar::Nnbsp if is_punctuation_gap(chars, idx, EncodingClass::Z52) => {
            (None, CompiledGlyph::Passthrough)
        }
        ZCodeChar::Nnbsp => (
            Some("Mvs".to_owned()),
            CompiledGlyph::Control(WrittenUnit::Mvs),
        ),
        ZCodeChar::Punctuation(_) | ZCodeChar::Passthrough => (None, CompiledGlyph::Passthrough),
        ZCodeChar::NotDef => (None, CompiledGlyph::NotDef),
    })
}

// ============================================================================
// `shape_glyphs` records / 字形记录
// ============================================================================

fn glyph_records(
    chars: &[char],
    describe: fn(&[char], usize) -> (Option<String>, CompiledGlyph),
) -> Vec<ShapedGlyphRecord> {
    chars
        .iter()
        .enumerate()
        .map(|(idx, &ch)| {
            let (glyph_name, entry) = describe(chars, idx);
            ShapedGlyphRecord {
                glyph_id: u16::try_from(ch as u32).unwrap_or(0),
                glyph_name,
                cluster: idx,
                ch,
                entry,
            }
        })
        .collect()
}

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
