//! Direct Menksoft PUA (`U+E264..=U+E34F`) shape extraction and UTN #57 `PositionedWrittenUnit`
//! conversion (ported directly from `https://github.com/Satsrag/menk-to-utn57`), operating in pure
//! Rust without any font binary or `*.profile.json`.
//!
//! 蒙科立私用区编码（Menk PUA，`U+E264..=U+E34F`）字形提取与 UTN #57 位置书写单元
//! （[`PositionedWrittenUnit`]）纯代码直转模块（直接移植自 `https://github.com/Satsrag/menk-to-utn57`），
//! 无需加载任何外部字体文件或 `*.profile.json` 配置。

use mongol_norm::{Position, PositionedWrittenUnit, UnitPosition, WrittenUnit};

use super::builtin::{compiled_units, letter, single_slots, BuiltinTable, NativeChar};
use super::run::{push_letter, Token};
use crate::profile::CompiledGlyph;

/// Returns `true` when `ch` is the Menksoft PUA Nirugu character (`U+E23E`, `≡ U+180A ᠊`).
///
/// 判断 `ch` 是否为蒙科立私用区延音符 Nirugu（`U+E23E`，对应 `U+180A ᠊`）。
pub const fn is_menk_pua_nirugu(ch: char) -> bool {
    ch == '\u{E23E}'
}

/// Returns `true` when `ch` is the Menksoft PUA narrow non-breaking suffix space (`U+E263`,
/// `≡ U+202F` NNBSP / `Mvs` suffix separator: emits `Mvs` before Mongolian letters and
/// normalizes to `U+202F` otherwise).
///
/// 判断 `ch` 是否为蒙科立私用区窄不断行后缀空格（`U+E263`，对应 `U+202F` NNBSP / `Mvs` 后缀分隔符：
/// 后接蒙文字母时发出 `Mvs`，其余位置统一转为 `U+202F`）。
pub const fn is_menk_pua_nnbsp(ch: char) -> bool {
    ch == '\u{E263}'
}

/// Translate one of the 45 Menksoft PUA non-letter codepoints (`U+E234..=U+E23D` or
/// `U+E23F..=U+E261`) to its standard UTN #57 / Unicode character.
///
/// Note that `U+E23E` is Menk PUA Nirugu (handled by [`is_menk_pua_nirugu`]), `U+E262` is an
/// unmapped hole (returns `None`: passed through unhandled by `Shaper`, and reported as
/// `CompiledGlyph::NotDef` by `shape_glyphs`), and `U+E263` is Menk PUA NNBSP (handled by
/// [`is_menk_pua_nnbsp`]).
///
/// 将蒙科立私用区的 45 个非字母码位（`U+E234..=U+E23D` 或 `U+E23F..=U+E261`）映射为标准
/// UTN #57 / Unicode 字符。注意 `U+E23E` 为延音符 Nirugu（由 [`is_menk_pua_nirugu`] 处理），
/// `U+E262` 为未分配空洞（返回 `None`：单个 `Shaper` 透传且不认领，`shape_glyphs` 报
/// `CompiledGlyph::NotDef`），`U+E263` 为窄不断行空格（由 [`is_menk_pua_nnbsp`] 处理）。
pub const fn menk_pua_punctuation(ch: char) -> Option<char> {
    match ch {
        // 0xE234..=0xE23D: 10 Mongolian punctuation marks (U+1800..=U+1809)
        '\u{E234}' => Some('\u{1800}'), // '' -> ᠀ BIRGA
        '\u{E235}' => Some('\u{1801}'), // '' -> ᠁ ELLIPSIS
        '\u{E236}' => Some('\u{1802}'), // '' -> ᠂ COMMA
        '\u{E237}' => Some('\u{1803}'), // '' -> ᠃ FULL STOP
        '\u{E238}' => Some('\u{1804}'), // '' -> ᠄ COLON
        '\u{E239}' => Some('\u{1805}'), // '' -> ᠅ FOUR DOTS
        '\u{E23A}' => Some('\u{1806}'), // '' -> ᠆ TODO SOFT HYPHEN
        '\u{E23B}' => Some('\u{1807}'), // '' -> ᠇ SIBE SYLLABLE BOUNDARY MARKER
        '\u{E23C}' => Some('\u{1808}'), // '' -> ᠈ MANCHU COMMA
        '\u{E23D}' => Some('\u{1809}'), // '' -> ᠉ MANCHU FULL STOP
        // 0xE23F..=0xE242: 4 ornamental Birgas in Mongolian Supplement (U+11660..=U+11663)
        '\u{E23F}' => Some('\u{11660}'), // '' -> 𑙠 BIRGA WITH ORNAMENT
        '\u{E240}' => Some('\u{11661}'), // '' -> 𑙡 ROTATED BIRGA
        '\u{E241}' => Some('\u{11662}'), // '' -> 𑙢 DOUBLE BIRGA WITH ORNAMENT
        '\u{E242}' => Some('\u{11663}'), // '' -> 𑙣 TRIPLE BIRGA WITH ORNAMENT
        // 0xE243: middle dot
        '\u{E243}' => Some('\u{00B7}'), // '' -> · MIDDLE DOT
        // 0xE244..=0xE24D: 10 Mongolian digits (U+1810..=U+1819)
        '\u{E244}' => Some('\u{1810}'), // '' -> ᠐ DIGIT ZERO
        '\u{E245}' => Some('\u{1811}'), // '' -> ᠑ DIGIT ONE
        '\u{E246}' => Some('\u{1812}'), // '' -> ᠒ DIGIT TWO
        '\u{E247}' => Some('\u{1813}'), // '' -> ᠓ DIGIT THREE
        '\u{E248}' => Some('\u{1814}'), // '' -> ᠔ DIGIT FOUR
        '\u{E249}' => Some('\u{1815}'), // '' -> ᠕ DIGIT FIVE
        '\u{E24A}' => Some('\u{1816}'), // '' -> ᠖ DIGIT SIX
        '\u{E24B}' => Some('\u{1817}'), // '' -> ᠗ DIGIT SEVEN
        '\u{E24C}' => Some('\u{1818}'), // '' -> ᠘ DIGIT EIGHT
        '\u{E24D}' => Some('\u{1819}'), // '' -> ᠙ DIGIT NINE
        // 0xE24E..=0xE261: 20 shared punctuation / brackets / symbols (matching ZCode 0x1850..=0x1863)
        '\u{E24E}' => Some('\u{2048}'), // '' -> ⁈ QUESTION EXCLAMATION MARK
        '\u{E24F}' => Some('\u{2049}'), // '' -> ⁉ EXCLAMATION QUESTION MARK
        '\u{E250}' => Some('!'),        // '' -> ! EXCLAMATION MARK
        '\u{E251}' => Some('?'),        // '' -> ? QUESTION MARK
        '\u{E252}' => Some(';'),        // '' -> ; SEMICOLON
        '\u{E253}' => Some('('),        // '' -> ( LEFT PARENTHESIS
        '\u{E254}' => Some(')'),        // '' -> ) RIGHT PARENTHESIS
        '\u{E255}' => Some('\u{3008}'), // '' -> 〈 LEFT ANGLE BRACKET
        '\u{E256}' => Some('\u{3009}'), // '' -> 〉 RIGHT ANGLE BRACKET
        '\u{E257}' => Some('\u{3014}'), // '' -> 〔 LEFT TORTOISE SHELL BRACKET
        '\u{E258}' => Some('\u{3015}'), // '' -> 〕 RIGHT TORTOISE SHELL BRACKET
        '\u{E259}' => Some('\u{300A}'), // '' -> 《 LEFT DOUBLE ANGLE BRACKET
        '\u{E25A}' => Some('\u{300B}'), // '' -> 》 RIGHT DOUBLE ANGLE BRACKET
        '\u{E25B}' => Some('\u{300E}'), // '' -> 『 LEFT WHITE CORNER BRACKET
        '\u{E25C}' => Some('\u{300F}'), // '' -> 』 RIGHT WHITE CORNER BRACKET
        '\u{E25D}' => Some(','),        // '' -> , COMMA
        '\u{E25E}' => Some('\u{00D7}'), // '' -> × MULTIPLICATION SIGN
        '\u{E25F}' => Some('\u{203B}'), // '' -> ※ REFERENCE MARK
        '\u{E260}' => Some('-'),        // '' -> - HYPHEN-MINUS
        '\u{E261}' => Some('|'),        // '' -> | VERTICAL LINE
        _ => None,
    }
}

/// Single-character Menk glyph shape (`46` distinct shapes: `Nirugu` `U+E23E` plus `45` letter
/// shapes in `U+E264..=U+E34F`).
///
/// 孟克编码单字符基础字形（共 `46` 种：`Nirugu` `U+E23E` 与位于 `U+E264..=U+E34F` 的 `45` 种字母字形）。
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MenkShape {
    /// `Nirugu`: `''` (`U+E23E`).
    Nirugu,
    /// `A_INIT`: `''` (`U+E267`).
    A_INIT,
    /// `A_FINA`: `''` (`U+E268`).
    A_FINA,
    /// `Aa`: `''` (`U+E269`).
    Aa,
    /// `A_MEDI`: `''` (`U+E26C`).
    A_MEDI,
    /// `G`: `''` (`U+E27B`).
    G,
    /// `I_FINA`: `''` (`U+E27C`).
    I_FINA,
    /// `I`: `''` (`U+E27E`).
    I,
    /// `B`: `''` (`U+E285`).
    B,
    /// `O`: `''` (`U+E286`).
    O,
    /// `Ue`: `''` (`U+E297`).
    Ue,
    /// `W`: `''` (`U+E2AF`).
    W,
    /// `N_INIT`: `''` (`U+E2B1`).
    N_INIT,
    /// `N_FINA`: `''` (`U+E2B6`).
    N_FINA,
    /// `N_MEDI`: `''` (`U+E2B7`).
    N_MEDI,
    /// `B_FINA`: `''` (`U+E2C3`).
    B_FINA,
    /// `P`: `''` (`U+E2C8`).
    P,
    /// `P_FINA`: `''` (`U+E2CA`).
    P_FINA,
    /// `H_INIT`: `''` (`U+E2CE`).
    H_INIT,
    /// `Hx_INIT`: `''` (`U+E2CF`).
    Hx_INIT,
    /// `Gx`: `''` (`U+E2D1`).
    Gx,
    /// `H_FINA`: `''` (`U+E2D6`).
    H_FINA,
    /// `Hx_FINA`: `''` (`U+E2D7`).
    Hx_FINA,
    /// `M_INIT`: `''` (`U+E2F1`).
    M_INIT,
    /// `M_FINA`: `''` (`U+E2F3`).
    M_FINA,
    /// `M_MEDI`: `''` (`U+E2F4`).
    M_MEDI,
    /// `L_INIT`: `''` (`U+E2F7`).
    L_INIT,
    /// `L_FINA`: `''` (`U+E2F9`).
    L_FINA,
    /// `L_MEDI`: `''` (`U+E2FA`).
    L_MEDI,
    /// `S`: `''` (`U+E2FD`).
    S,
    /// `Sh`: `''` (`U+E303`).
    Sh,
    /// `T`: `''` (`U+E308`).
    T,
    /// `D`: `''` (`U+E30B`).
    D,
    /// `Ch`: `''` (`U+E315`).
    Ch,
    /// `J`: `''` (`U+E31B`).
    J,
    /// `Y`: `''` (`U+E31E`).
    Y,
    /// `R`: `''` (`U+E322`).
    R,
    /// `K`: `''` (`U+E325`).
    K,
    /// `F`: `''` (`U+E32D`).
    F,
    /// `F_FINA`: `''` (`U+E32F`).
    F_FINA,
    /// `K_FINA`: `''` (`U+E33B`).
    K_FINA,
    /// `C`: `''` (`U+E33F`).
    C,
    /// `Z`: `''` (`U+E342`).
    Z,
    /// `Hr`: `''` (`U+E347`) — short-hook Galik `Hr`/`Zr` (`Zr:init` / `Hr:medi`).
    Hr,
    /// `Hr_FINA`: `''` (`U+E346`) — long-tailed final Galik `Hr` (`Hr:fina`).
    Hr_FINA,
    /// `Rh`: `''` (`U+E348`).
    Rh,
}

impl MenkShape {
    /// All 46 single-character Menk shapes.
    ///
    /// 全部 46 种孟克单字符基础字形。
    pub const ALL: &'static [Self] = &[
        Self::Nirugu,
        Self::A_INIT,
        Self::A_FINA,
        Self::Aa,
        Self::A_MEDI,
        Self::G,
        Self::I_FINA,
        Self::I,
        Self::B,
        Self::O,
        Self::Ue,
        Self::W,
        Self::N_INIT,
        Self::N_FINA,
        Self::N_MEDI,
        Self::B_FINA,
        Self::P,
        Self::P_FINA,
        Self::H_INIT,
        Self::Hx_INIT,
        Self::Gx,
        Self::H_FINA,
        Self::Hx_FINA,
        Self::M_INIT,
        Self::M_FINA,
        Self::M_MEDI,
        Self::L_INIT,
        Self::L_FINA,
        Self::L_MEDI,
        Self::S,
        Self::Sh,
        Self::T,
        Self::D,
        Self::Ch,
        Self::J,
        Self::Y,
        Self::R,
        Self::K,
        Self::F,
        Self::F_FINA,
        Self::K_FINA,
        Self::C,
        Self::Z,
        Self::Hr,
        Self::Hr_FINA,
        Self::Rh,
    ];

    /// Key name in `menk_shape_map.json` (plus `"Nirugu"` for `U+E23E`).
    ///
    /// 在 `menk_shape_map.json` 中对应的键名（外加 `U+E23E` 对应的 `"Nirugu"`）。
    pub const fn name(self) -> &'static str {
        match self {
            Self::Nirugu => "Nirugu",
            Self::A_INIT => "A_INIT",
            Self::A_FINA => "A_FINA",
            Self::Aa => "Aa",
            Self::A_MEDI => "A_MEDI",
            Self::G => "G",
            Self::I_FINA => "I_FINA",
            Self::I => "I",
            Self::B => "B",
            Self::O => "O",
            Self::Ue => "Ue",
            Self::W => "W",
            Self::N_INIT => "N_INIT",
            Self::N_FINA => "N_FINA",
            Self::N_MEDI => "N_MEDI",
            Self::B_FINA => "B_FINA",
            Self::P => "P",
            Self::P_FINA => "P_FINA",
            Self::H_INIT => "H_INIT",
            Self::Hx_INIT => "Hx_INIT",
            Self::Gx => "Gx",
            Self::H_FINA => "H_FINA",
            Self::Hx_FINA => "Hx_FINA",
            Self::M_INIT => "M_INIT",
            Self::M_FINA => "M_FINA",
            Self::M_MEDI => "M_MEDI",
            Self::L_INIT => "L_INIT",
            Self::L_FINA => "L_FINA",
            Self::L_MEDI => "L_MEDI",
            Self::S => "S",
            Self::Sh => "Sh",
            Self::T => "T",
            Self::D => "D",
            Self::Ch => "Ch",
            Self::J => "J",
            Self::Y => "Y",
            Self::R => "R",
            Self::K => "K",
            Self::F => "F",
            Self::F_FINA => "F_FINA",
            Self::K_FINA => "K_FINA",
            Self::C => "C",
            Self::Z => "Z",
            Self::Hr => "Hr",
            Self::Hr_FINA => "Hr_FINA",
            Self::Rh => "Rh",
        }
    }

    /// Map `(self, position)` to a UTN #57 [`PositionedWrittenUnit`] (from `menk-to-utn57` `menk_shape_map.json`).
    ///
    /// 根据 `menk-to-utn57` 四位置槽位表将 `(self, position)` 映射为 UTN #57 [`PositionedWrittenUnit`]。
    pub const fn to_utn57(self, position: Position) -> PositionedWrittenUnit {
        match (self, position) {
            (Self::Nirugu, _) => {
                PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control)
            }
            (Self::A_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            (Self::A_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
            (Self::Aa, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol)
            }
            (Self::Aa, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina)
            }
            (Self::A_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Medi),
            (Self::G, Position::Isol) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Isol)
            }
            (Self::G, Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::G, UnitPosition::Init)
            }
            (Self::G, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::G, UnitPosition::Medi)
            }
            (Self::G, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Fina)
            }
            (Self::I_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Fina),
            (Self::I, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Init)
            }
            (Self::I, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Medi)
            }
            (Self::B, Position::Isol) => {
                PositionedWrittenUnit::new(WrittenUnit::U, UnitPosition::Isol)
            }
            (Self::B, Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Init)
            }
            (Self::B, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Medi)
            }
            (Self::B, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::U, UnitPosition::Fina)
            }
            (Self::O, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Init)
            }
            (Self::O, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Medi)
            }
            (Self::O, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Fina)
            }
            (Self::Ue, _) => PositionedWrittenUnit::new(WrittenUnit::Ue, UnitPosition::Fina),
            (Self::W, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::W, UnitPosition::Init)
            }
            (Self::W, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::W, UnitPosition::Medi)
            }
            (Self::W, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::W, UnitPosition::Fina)
            }
            (Self::N_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Init),
            (Self::N_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Fina),
            (Self::N_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Medi),
            (Self::B_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Fina),
            (Self::P, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::P, UnitPosition::Init)
            }
            (Self::P, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::P, UnitPosition::Medi)
            }
            (Self::P_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::P, UnitPosition::Fina),
            (Self::H_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::H, UnitPosition::Init),
            (Self::Hx_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::Hx, UnitPosition::Init),
            (Self::Gx, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Gx, UnitPosition::Init)
            }
            (Self::Gx, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Gx, UnitPosition::Medi)
            }
            (Self::H_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::H, UnitPosition::Fina),
            (Self::Hx_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::Hx, UnitPosition::Fina),
            (Self::M_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::M, UnitPosition::Init),
            (Self::M_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::M, UnitPosition::Fina),
            (Self::M_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::M, UnitPosition::Medi),
            (Self::L_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Init),
            (Self::L_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Fina),
            (Self::L_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Medi),
            (Self::S, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Init)
            }
            (Self::S, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Medi)
            }
            (Self::S, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Fina)
            }
            (Self::Sh, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Sh, UnitPosition::Init)
            }
            (Self::Sh, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::Sh, UnitPosition::Medi)
            }
            (Self::Sh, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Sh, UnitPosition::Fina)
            }
            (Self::T, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::T, UnitPosition::Init)
            }
            (Self::T, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::T, UnitPosition::Medi)
            }
            (Self::T, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::T, UnitPosition::Fina)
            }
            (Self::D, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::D, UnitPosition::Init)
            }
            (Self::D, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::D, UnitPosition::Medi)
            }
            (Self::D, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::D, UnitPosition::Fina)
            }
            (Self::Ch, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Ch, UnitPosition::Init)
            }
            (Self::Ch, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::Ch, UnitPosition::Medi)
            }
            (Self::Ch, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Ch, UnitPosition::Fina)
            }
            (Self::J, Position::Isol | Position::Init | Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::J, UnitPosition::Medi)
            }
            (Self::J, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::J, UnitPosition::Fina)
            }
            (Self::Y, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Y, UnitPosition::Init)
            }
            (Self::Y, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Y, UnitPosition::Medi)
            }
            (Self::R, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Init)
            }
            (Self::R, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Medi)
            }
            (Self::K, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::K2, UnitPosition::Init)
            }
            (Self::K, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::K2, UnitPosition::Medi)
            }
            (Self::K, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Fina)
            }
            (Self::F, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::F, UnitPosition::Init)
            }
            (Self::F, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::F, UnitPosition::Medi)
            }
            (Self::F_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::F, UnitPosition::Fina),
            (Self::K_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::K2, UnitPosition::Fina),
            (Self::C, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::C, UnitPosition::Init)
            }
            (Self::C, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::C, UnitPosition::Medi)
            }
            (Self::C, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::C, UnitPosition::Fina)
            }
            (Self::Z, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Z, UnitPosition::Init)
            }
            (Self::Z, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::Z, UnitPosition::Medi)
            }
            (Self::Z, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Z, UnitPosition::Fina)
            }
            (Self::Hr, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Zr, UnitPosition::Init)
            }
            (Self::Hr, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Hr, UnitPosition::Medi)
            }
            (Self::Hr_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::Hr, UnitPosition::Fina),
            (Self::Rh, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::Rh, UnitPosition::Init)
            }
            (Self::Rh, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::Rh, UnitPosition::Medi)
            }
            (Self::Rh, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Rh, UnitPosition::Fina)
            }
        }
    }
}

/// Decompose a Menk PUA character (`U+E264..=U+E34F`) into its [`MenkShape`] sequence.
///
/// 将孟克字符（`U+E264..=U+E34F`）拆分为对应的 [`MenkShape`] 基础字形序列。
pub const fn menk_char_shapes(ch: char) -> Option<&'static [MenkShape]> {
    use MenkShape::*;
    match ch {
        '' // U+E267 (a)
        | '' // U+E271 (e)
        | '' // U+E2B2 (n)
        | '' => Some(&[A_INIT]), // U+E2B4 (n)
        '' // U+E268 (a)
        | '' // U+E273 (e)
        | '' // U+E2B5 (n)
        | '' => Some(&[A_FINA]), // U+E300 (s)
        '' // U+E269 (a)
        | '' // U+E26A (a)
        | '' => Some(&[Aa]), // U+E274 (e)
        '' // U+E26C (a)
        | '' // U+E26D (a)
        | '' // U+E26F (a)
        | '' // U+E276 (e)
        | '' // U+E277 (e)
        | '' // U+E278 (e)
        | '' // U+E2B8 (n)
        | '' // U+E2BA (n)
        | '' => Some(&[A_MEDI]), // U+E2C0 (n)
        '' // U+E27B (i)
        | '' // U+E282 (i)
        | '' // U+E2D0 (h)
        | '' // U+E2D4 (h)
        | '' // U+E2DA (h)
        | '' // U+E2DD (h)
        | '' // U+E2DF (h)
        | '' // U+E2E3 (g)
        | '' // U+E2E6 (g)
        | '' // U+E2EB (g)
        | '' // U+E2ED (g)
        | '' // U+E2EF (g)
        | '' // U+E2F0 (g)
        | '' // U+E31C (z)
        | '' => Some(&[G]), // U+E31F (y)
        '' => Some(&[I_FINA]), // U+E27C (i)
        '' // U+E27E (i)
        | '' // U+E27F (i)
        | '' // U+E280 (i)
        | '' // U+E318 (z)
        | '' // U+E319 (z)
        | '' // U+E31A (z)
        | '' => Some(&[I]), // U+E321 (y)
        '' // U+E285 (o)
        | '' // U+E28D (u)
        | '' // U+E296 (ɵ)
        | '' // U+E2A3 (ʉ)
        | '' // U+E2C1 (b)
        | '' // U+E2C2 (b)
        | '' // U+E2C5 (b)
        | '' // U+E2C6 (b)
        | '' // U+E2C7 (b)
        | '' => Some(&[B]), // U+E32B (w)
        '' // U+E286 (o)
        | '' // U+E287 (o)
        | '' // U+E289 (o)
        | '' // U+E28A (o)
        | '' // U+E28E (u)
        | '' // U+E28F (u)
        | '' // U+E291 (u)
        | '' // U+E292 (u)
        | '' // U+E299 (ɵ)
        | '' // U+E29A (ɵ)
        | '' // U+E29E (ɵ)
        | '' // U+E29F (ɵ)
        | '' // U+E2A6 (ʉ)
        | '' // U+E2A7 (ʉ)
        | '' // U+E2AB (ʉ)
        | '' => Some(&[O]), // U+E2AC (ʉ)
        '' // U+E297 (ɵ)
        | '' // U+E298 (ɵ)
        | '' // U+E2A4 (ʉ)
        | '' => Some(&[Ue]), // U+E2A5 (ʉ)
        '' // U+E2AF (ë)
        | '' // U+E2B0 (ë)
        | '' // U+E329 (w)
        | '' // U+E32A (w)
        | '' => Some(&[W]), // U+E32C (w)
        '' // U+E2B1 (n)
        | '' => Some(&[N_INIT]), // U+E2B3 (n)
        '' => Some(&[N_FINA]), // U+E2B6 (n)
        '' // U+E2B7 (n)
        | '' // U+E2B9 (n)
        | '' => Some(&[N_MEDI]), // U+E2BF (n)
        '' => Some(&[B_FINA]), // U+E2C3 (b)
        '' // U+E2C8 (p)
        | '' // U+E2C9 (p)
        | '' // U+E2CB (p)
        | '' // U+E2CC (p)
        | '' => Some(&[P]), // U+E2CD (p)
        '' => Some(&[P_FINA]), // U+E2CA (p)
        '' // U+E2CE (h)
        | '' // U+E2D2 (h)
        | '' // U+E2E2 (g)
        | '' => Some(&[H_INIT]), // U+E2E5 (g)
        '' // U+E2CF (h)
        | '' // U+E2D3 (h)
        | '' // U+E2E1 (g)
        | '' => Some(&[Hx_INIT]), // U+E2E4 (g)
        '' // U+E2D1 (h)
        | '' // U+E2D5 (h)
        | '' // U+E2DB (h)
        | '' // U+E2DE (h)
        | '' => Some(&[Gx]), // U+E2E0 (h)
        '' // U+E2D6 (h)
        | '' => Some(&[H_FINA]), // U+E2E7 (g)
        '' // U+E2D7 (h)
        | '' => Some(&[Hx_FINA]), // U+E2E9 (g)
        '' // U+E2F1 (m)
        | '' => Some(&[M_INIT]), // U+E2F2 (m)
        '' => Some(&[M_FINA]), // U+E2F3 (m)
        '' // U+E2F4 (m)
        | '' // U+E2F5 (m)
        | '' => Some(&[M_MEDI]), // U+E2F6 (m)
        '' // U+E2F7 (l)
        | '' => Some(&[L_INIT]), // U+E2F8 (l)
        '' => Some(&[L_FINA]), // U+E2F9 (l)
        '' // U+E2FA (l)
        | '' // U+E2FB (l)
        | '' => Some(&[L_MEDI]), // U+E2FC (l)
        '' // U+E2FD (s)
        | '' // U+E2FE (s)
        | '' // U+E2FF (s)
        | '' // U+E301 (s)
        | '' => Some(&[S]), // U+E302 (s)
        '' // U+E303 (š)
        | '' // U+E304 (š)
        | '' // U+E305 (š)
        | '' // U+E306 (š)
        | '' => Some(&[Sh]), // U+E307 (š)
        '' // U+E308 (t)
        | '' // U+E309 (t)
        | '' // U+E30A (t)
        | '' // U+E30C (t)
        | '' // U+E30D (t)
        | '' // U+E30E (d)
        | '' => Some(&[T]), // U+E30F (d)
        '' // U+E30B (t)
        | '' // U+E310 (d)
        | '' // U+E312 (d)
        | '' => Some(&[D]), // U+E313 (d)
        '' // U+E315 (c)
        | '' // U+E316 (c)
        | '' => Some(&[Ch]), // U+E317 (c)
        '' // U+E31B (z)
        | '' => Some(&[J]), // U+E31D (z)
        '' // U+E31E (y)
        | '' => Some(&[Y]), // U+E320 (y)
        '' // U+E322 (r)
        | '' // U+E323 (r)
        | '' // U+E324 (r)
        | '' // U+E326 (r)
        | '' // U+E327 (r)
        | '' => Some(&[R]), // U+E328 (r)
        '' // U+E325 (r)
        | '' // U+E333 (k)
        | '' // U+E334 (k)
        | '' // U+E336 (k)
        | '' // U+E337 (k)
        | '' // U+E338 (k)
        | '' // U+E339 (k)
        | '' // U+E33A (k)
        | '' // U+E33C (k)
        | '' // U+E33D (k)
        | '' => Some(&[K]), // U+E33E (k)
        '' // U+E32D (f)
        | '' // U+E32E (f)
        | '' // U+E330 (f)
        | '' // U+E331 (f)
        | '' => Some(&[F]), // U+E332 (f)
        '' => Some(&[F_FINA]), // U+E32F (f)
        '' // U+E335 (k)
        | '' => Some(&[K_FINA]), // U+E33B (k)
        '' // U+E33F (č)
        | '' // U+E340 (č)
        | '' => Some(&[C]), // U+E341 (č)
        '' // U+E342 (ž)
        | '' // U+E343 (ž)
        | '' => Some(&[Z]), // U+E344 (ž)
        '' => Some(&[Hr_FINA]), // U+E346 (ħ)
        '' // U+E347 (ħ)
        | '' => Some(&[Hr]), // U+E34E (ẑ)
        '' // U+E348 (ř)
        | '' // U+E349 (ř)
        | '' => Some(&[Rh]), // U+E34A (ř)
        '' => Some(&[A_INIT, A_FINA]), // U+E264 (a)
        '' // U+E265 (a)
        | '' => Some(&[A_INIT, Aa]), // U+E270 (e)
        '' // U+E266 (a)
        | '' => Some(&[A_INIT, A_MEDI]), // U+E272 (e)
        '' => Some(&[A_INIT, G]), // U+E279 (i)
        '' => Some(&[A_INIT, I]), // U+E27A (i)
        '' // U+E294 (ɵ)
        | '' => Some(&[A_INIT, B]), // U+E2A1 (ʉ)
        '' // U+E283 (o)
        | '' // U+E284 (o)
        | '' // U+E28B (u)
        | '' => Some(&[A_INIT, O]), // U+E28C (u)
        '' // U+E295 (ɵ)
        | '' => Some(&[A_INIT, O, I]), // U+E2A2 (ʉ)
        '' // U+E293 (ɵ)
        | '' => Some(&[A_INIT, Ue]), // U+E2A0 (ʉ)
        '' // U+E2AD (ë)
        | '' => Some(&[A_INIT, W]), // U+E2AE (ë)
        '' => Some(&[A_INIT, Hr]), // U+E345 (ħ)
        '' // U+E26B (a)
        | '' => Some(&[A_MEDI, Aa]), // U+E275 (e)
        '' // U+E26E (a)
        | '' // U+E2D8 (h)
        | '' // U+E2DC (h)
        | '' => Some(&[A_MEDI, A_MEDI]), // U+E2EE (g)
        '' // U+E2BC (ŋ)
        | '' // U+E2BD (ŋ)
        | '' => Some(&[A_MEDI, G]), // U+E2BE (ŋ)
        '' => Some(&[A_MEDI, I]), // U+E27D (i)
        '' => Some(&[A_MEDI, I, Aa]), // U+E2BB (ŋ)
        '' // U+E288 (o)
        | '' => Some(&[A_MEDI, O]), // U+E290 (u)
        '' // U+E29B (ɵ)
        | '' => Some(&[A_MEDI, O, I]), // U+E2A8 (ʉ)
        '' => Some(&[I, Aa]), // U+E2E8 (g)
        '' => Some(&[I, I]), // U+E281 (i)
        '' => Some(&[O, A_FINA]), // U+E311 (d)
        '' => Some(&[O, Aa]), // U+E2C4 (b)
        '' => Some(&[O, A_MEDI]), // U+E314 (d)
        '' // U+E29C (ɵ)
        | '' // U+E29D (ɵ)
        | '' // U+E2A9 (ʉ)
        | '' => Some(&[O, I]), // U+E2AA (ʉ)
        '' => Some(&[O, O]), // U+E34F (ĉ)
        '' // U+E2D9 (h)
        | '' // U+E2EA (g)
        | '' => Some(&[N_MEDI, N_MEDI]), // U+E2EC (g)
        '' => Some(&[L_INIT, Hr]), // U+E34B (ł)
        '' // U+E34C (ł)
        | '' => Some(&[L_MEDI, Hr]), // U+E34D (ł)
        _ => None,
    }
}

/// True when `ch` is strictly initial (starts a new sub-chain; 39 codepoints in `U+E264..=U+E34F`).
///
/// 判断 `ch` 是否仅用于词首（在前方切分子链；`U+E264..=U+E34F` 中共 39 个码位）。
pub const fn is_menk_char_only_init(ch: char) -> bool {
    matches!(
        ch,
        '' // U+E264 (a)
        | '' // U+E265 (a)
        | '' // U+E266 (a)
        | '' // U+E267 (a)
        | '' // U+E270 (e)
        | '' // U+E271 (e)
        | '' // U+E272 (e)
        | '' // U+E279 (i)
        | '' // U+E27A (i)
        | '' // U+E283 (o)
        | '' // U+E284 (o)
        | '' // U+E28B (u)
        | '' // U+E28C (u)
        | '' // U+E293 (ɵ)
        | '' // U+E294 (ɵ)
        | '' // U+E295 (ɵ)
        | '' // U+E2A0 (ʉ)
        | '' // U+E2A1 (ʉ)
        | '' // U+E2A2 (ʉ)
        | '' // U+E2AD (ë)
        | '' // U+E2AE (ë)
        | '' // U+E2B1 (n)
        | '' // U+E2B2 (n)
        | '' // U+E2B3 (n)
        | '' // U+E2B4 (n)
        | '' // U+E2CE (h)
        | '' // U+E2CF (h)
        | '' // U+E2D2 (h)
        | '' // U+E2D3 (h)
        | '' // U+E2E1 (g)
        | '' // U+E2E2 (g)
        | '' // U+E2E4 (g)
        | '' // U+E2E5 (g)
        | '' // U+E2F1 (m)
        | '' // U+E2F2 (m)
        | '' // U+E2F7 (l)
        | '' // U+E2F8 (l)
        | '' // U+E345 (ħ)
        | '' // U+E34B (ł)
    )
}

/// True when `ch` is strictly final (closes the current sub-chain; 48 codepoints in `U+E264..=U+E34F`).
///
/// 判断 `ch` 是否仅用于词尾（在后方切分子链；`U+E264..=U+E34F` 中共 48 个码位）。
pub const fn is_menk_char_only_fina(ch: char) -> bool {
    matches!(
        ch,
        '' // U+E264 (a)
        | '' // U+E265 (a)
        | '' // U+E268 (a)
        | '' // U+E269 (a)
        | '' // U+E26A (a)
        | '' // U+E26B (a)
        | '' // U+E270 (e)
        | '' // U+E273 (e)
        | '' // U+E274 (e)
        | '' // U+E275 (e)
        | '' // U+E27C (i)
        | '' // U+E293 (ɵ)
        | '' // U+E297 (ɵ)
        | '' // U+E298 (ɵ)
        | '' // U+E2A0 (ʉ)
        | '' // U+E2A4 (ʉ)
        | '' // U+E2A5 (ʉ)
        | '' // U+E2AD (ë)
        | '' // U+E2AF (ë)
        | '' // U+E2B5 (n)
        | '' // U+E2B6 (n)
        | '' // U+E2BB (ŋ)
        | '' // U+E2C3 (b)
        | '' // U+E2C4 (b)
        | '' // U+E2CA (p)
        | '' // U+E2D6 (h)
        | '' // U+E2D7 (h)
        | '' // U+E2E7 (g)
        | '' // U+E2E8 (g)
        | '' // U+E2E9 (g)
        | '' // U+E2F3 (m)
        | '' // U+E2F9 (l)
        | '' // U+E2FF (s)
        | '' // U+E300 (s)
        | '' // U+E305 (š)
        | '' // U+E30A (t)
        | '' // U+E311 (d)
        | '' // U+E312 (d)
        | '' // U+E316 (c)
        | '' // U+E31B (z)
        | '' // U+E32A (w)
        | '' // U+E32F (f)
        | '' // U+E335 (k)
        | '' // U+E33B (k)
        | '' // U+E340 (č)
        | '' // U+E343 (ž)
        | '' // U+E346 (ħ)
        | '' // U+E34A (ř)
    )
}

/// Stateful [`BuiltinTable`] engine for Menksoft PUA.
/// 蒙科立私用区内置 [`BuiltinTable`] 引擎。
#[derive(Default)]
pub(super) struct MenkPua {
    prev: Option<MenkShape>,
}

impl BuiltinTable for MenkPua {
    type Letters = &'static [MenkShape];

    fn classify(ch: char) -> Option<NativeChar<Self::Letters>> {
        if let Some(shapes) = menk_char_shapes(ch) {
            Some(NativeChar::Letters(shapes))
        } else if is_menk_pua_nirugu(ch) {
            Some(NativeChar::Letters(&[MenkShape::Nirugu]))
        } else if is_menk_pua_nnbsp(ch) {
            Some(NativeChar::Nnbsp)
        } else {
            menk_pua_punctuation(ch).map(NativeChar::Punctuation)
        }
    }

    /// Append the letters of one Menk char. `self.prev` is the last shape of the sub-chain being
    /// built (`None` when no sub-chain is open). A shape starts a new sub-chain when:
    /// - no sub-chain is open (the previous char was `only_fina`, a control, or there is none);
    /// - its char is `only_init`;
    /// - it is an `Aa` following any bowed shape (`G` / `B` / `K` / `P` / `F` / `Gx`, matching
    ///   `mongol-norm` E8 so bare `<bowed> + Aa` detaches as `Aa:isol` without synthesizing an
    ///   extra medial `A` tooth; `only_fina` chars already reset `self.prev` to `None`).
    fn push_letters(
        &mut self,
        tokens: &mut Vec<Token<'_>>,
        cluster: usize,
        ch: char,
        shapes: Self::Letters,
    ) {
        if is_menk_char_only_init(ch) {
            self.prev = None;
        }
        for &shape in shapes {
            let join_prev = self.prev.is_some()
                && !(shape == MenkShape::Aa
                    && matches!(
                        self.prev,
                        Some(
                            MenkShape::G
                                | MenkShape::B
                                | MenkShape::K
                                | MenkShape::P
                                | MenkShape::F
                                | MenkShape::Gx
                        )
                    ));
            let slots = single_slots(|pos| shape.to_utn57(pos));
            push_letter(tokens, letter(cluster, slots), join_prev);
            self.prev = Some(shape);
        }
        if is_menk_char_only_fina(ch) {
            self.prev = None;
        }
    }

    fn describe_letters(shapes: Self::Letters) -> (String, CompiledGlyph) {
        let names: Vec<_> = shapes.iter().map(|s| s.name()).collect();
        let letters: Vec<_> = shapes
            .iter()
            .map(|&s| single_slots(|pos| s.to_utn57(pos)))
            .collect();
        (names.join("+"), compiled_units(&letters))
    }

    fn reset(&mut self) {
        self.prev = None;
    }
}
