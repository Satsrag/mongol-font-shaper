//! Direct Menksoft PUA (`U+E264..=U+E34F`) shape extraction and UTN #57 `PositionedWrittenUnit`
//! conversion (ported directly from `https://github.com/Satsrag/menk-to-utn57`), operating in pure
//! Rust without any font binary or `*.profile.json`.
//!
//! 蒙科立私用区编码（Menk PUA，`U+E264..=U+E34F`）字形提取与 UTN #57 位置书写单元
//! （[`PositionedWrittenUnit`]）纯代码直转模块（直接移植自 `https://github.com/Satsrag/menk-to-utn57`），
//! 无需加载任何外部字体文件或 `*.profile.json` 配置。

use std::error::Error as StdError;
use std::fmt;

use mongol_norm::{Position, PositionedWrittenUnit, UnitPosition, WrittenUnit};

/// Regional Unicode letter choice when extracting approximate Mongolian letters from Menk `'k'` glyphs.
///
/// 从孟克 `'k'` 字形提取粗略蒙古文 Unicode 基础字母时的地区用字配置（区分内蒙古与蒙古国用字习惯）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KLetter {
    /// `U+183A` (`'ᠺ'`, Mongolian Letter KA, `WrittenUnit::K2`), standard in Inner Mongolia (default).
    /// `U+183A`（`'ᠺ'`，`WrittenUnit::K2`），内蒙古标准用法（默认）。
    #[default]
    Ka,
    /// `U+183B` (`'ᠻ'`, Mongolian Letter KHA, `WrittenUnit::K`), used in Mongolia.
    /// `U+183B`（`'ᠻ'`，`WrittenUnit::K`），蒙古国用法。
    Kha,
}

impl KLetter {
    /// Return the Unicode Mongolian character (`'ᠺ'` or `'ᠻ'`).
    ///
    /// 返回对应的蒙古文 Unicode 字母（`'ᠺ'` 或 `'ᠻ'`）。
    pub const fn as_char(self) -> char {
        match self {
            Self::Ka => 'ᠺ',  // U+183A MONGOLIAN LETTER KA (Inner Mongolia)
            Self::Kha => 'ᠻ', // U+183B MONGOLIAN LETTER KHA (Mongolia)
        }
    }

    /// Return the UTN #57 [`WrittenUnit`] produced by this `'k'` letter.
    ///
    /// 返回该 `'k'` 字母对应的 UTN #57 [`WrittenUnit`]。
    pub const fn written_unit(self) -> WrittenUnit {
        match self {
            Self::Ka => WrittenUnit::K2,
            Self::Kha => WrittenUnit::K,
        }
    }
}

/// Error returned when an input character is outside the Menk Hudum letter inventory (`U+E264..=U+E34F`).
///
/// 当输入字符不在孟克字母/字形编码范围（`U+E264..=U+E34F`）内时返回的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenkShapeError {
    /// Character index (0-based in `.chars()`) where the unsupported character occurred.
    /// 非法字符所在的字符下标（按 `.chars()` 从 0 计数）。
    pub index: usize,
    /// The unsupported character.
    /// 不受支持的字符。
    pub character: char,
}

impl fmt::Display for MenkShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported Menk character U+{:04X} at char index {}",
            self.character as u32, self.index
        )
    }
}

impl StdError for MenkShapeError {}

/// Returns `true` when `ch` is the Menksoft PUA Nirugu character (`U+E23E`, `≡ U+180A ᠊`).
///
/// 判断 `ch` 是否为蒙科立私用区延音符 Nirugu（`U+E23E`，对应 `U+180A ᠊`）。
pub const fn is_menk_pua_nirugu(ch: char) -> bool {
    ch == '\u{E23E}'
}

/// Returns `true` when `ch` is a Menksoft PUA punctuation, ornamental Birga, vertical digit (`0..9`),
/// vertical bracket/symbol (`U+E234..=U+E23D` or `U+E23F..=U+E261`), or Menk PUA non-breaking space
/// (`U+E263`). Note that `U+E262` is an unassigned hole in the MenkShape table and returns `false`
/// (triggering `NotDef`).
///
/// 判断 `ch` 是否属于蒙科立私用区标点、花体起首符、竖排蒙古文数字、竖排括号符号
/// （`U+E234..=U+E23D` 或 `U+E23F..=U+E261`）或蒙科立私用区专属不断行空格（`U+E263`）。
/// 注意 `U+E262` 在 MenkShape 码表中为空洞，返回 `false`（触发 `NotDef`）。
pub const fn is_menk_pua_passthrough(ch: char) -> bool {
    matches!(ch as u32, 0xE234..=0xE23D | 0xE23F..=0xE261 | 0xE263)
}

/// Single-character Menk glyph shape (`44` distinct shapes in `U+E264..=U+E34F`).
///
/// 孟克编码单字符基础字形（共 `44` 种，位于 `U+E264..=U+E34F`）。
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MenkShape {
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
    /// `Hr`: `''` (`U+E346`).
    Hr,
    /// `Rh`: `''` (`U+E348`).
    Rh,
}

impl MenkShape {
    /// All 44 single-character Menk shapes.
    ///
    /// 全部 44 种孟克单字符基础字形。
    pub const ALL: &'static [Self] = &[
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
        Self::Rh,
    ];

    /// Key name in `menk_shape_map.json`.
    ///
    /// 在 `menk_shape_map.json` 中对应的键名。
    pub const fn name(self) -> &'static str {
        match self {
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
            Self::Rh => "Rh",
        }
    }

    /// Representative Menk PUA shape character.
    ///
    /// 该基础字形对应的代表孟克字符。
    pub const fn shape_char(self) -> char {
        match self {
            Self::A_INIT => '',  // U+E267
            Self::A_FINA => '',  // U+E268
            Self::Aa => '',      // U+E269
            Self::A_MEDI => '',  // U+E26C
            Self::G => '',       // U+E27B
            Self::I_FINA => '',  // U+E27C
            Self::I => '',       // U+E27E
            Self::B => '',       // U+E285
            Self::O => '',       // U+E286
            Self::Ue => '',      // U+E297
            Self::W => '',       // U+E2AF
            Self::N_INIT => '',  // U+E2B1
            Self::N_FINA => '',  // U+E2B6
            Self::N_MEDI => '',  // U+E2B7
            Self::B_FINA => '',  // U+E2C3
            Self::P => '',       // U+E2C8
            Self::P_FINA => '',  // U+E2CA
            Self::H_INIT => '',  // U+E2CE
            Self::Hx_INIT => '', // U+E2CF
            Self::Gx => '',      // U+E2D1
            Self::H_FINA => '',  // U+E2D6
            Self::Hx_FINA => '', // U+E2D7
            Self::M_INIT => '',  // U+E2F1
            Self::M_FINA => '',  // U+E2F3
            Self::M_MEDI => '',  // U+E2F4
            Self::L_INIT => '',  // U+E2F7
            Self::L_FINA => '',  // U+E2F9
            Self::L_MEDI => '',  // U+E2FA
            Self::S => '',       // U+E2FD
            Self::Sh => '',      // U+E303
            Self::T => '',       // U+E308
            Self::D => '',       // U+E30B
            Self::Ch => '',      // U+E315
            Self::J => '',       // U+E31B
            Self::Y => '',       // U+E31E
            Self::R => '',       // U+E322
            Self::K => '',       // U+E325
            Self::F => '',       // U+E32D
            Self::F_FINA => '',  // U+E32F
            Self::K_FINA => '',  // U+E33B
            Self::C => '',       // U+E33F
            Self::Z => '',       // U+E342
            Self::Hr => '',      // U+E346
            Self::Rh => '',      // U+E348
        }
    }

    /// Parse a representative Menk PUA shape character into [`MenkShape`].
    ///
    /// 将代表孟克字形字符解析为 [`MenkShape`]。
    pub const fn from_shape_char(ch: char) -> Option<Self> {
        match ch {
            '' => Some(Self::A_INIT),  // U+E267
            '' => Some(Self::A_FINA),  // U+E268
            '' => Some(Self::Aa),      // U+E269
            '' => Some(Self::A_MEDI),  // U+E26C
            '' => Some(Self::G),       // U+E27B
            '' => Some(Self::I_FINA),  // U+E27C
            '' => Some(Self::I),       // U+E27E
            '' => Some(Self::B),       // U+E285
            '' => Some(Self::O),       // U+E286
            '' => Some(Self::Ue),      // U+E297
            '' => Some(Self::W),       // U+E2AF
            '' => Some(Self::N_INIT),  // U+E2B1
            '' => Some(Self::N_FINA),  // U+E2B6
            '' => Some(Self::N_MEDI),  // U+E2B7
            '' => Some(Self::B_FINA),  // U+E2C3
            '' => Some(Self::P),       // U+E2C8
            '' => Some(Self::P_FINA),  // U+E2CA
            '' => Some(Self::H_INIT),  // U+E2CE
            '' => Some(Self::Hx_INIT), // U+E2CF
            '' => Some(Self::Gx),      // U+E2D1
            '' => Some(Self::H_FINA),  // U+E2D6
            '' => Some(Self::Hx_FINA), // U+E2D7
            '' => Some(Self::M_INIT),  // U+E2F1
            '' => Some(Self::M_FINA),  // U+E2F3
            '' => Some(Self::M_MEDI),  // U+E2F4
            '' => Some(Self::L_INIT),  // U+E2F7
            '' => Some(Self::L_FINA),  // U+E2F9
            '' => Some(Self::L_MEDI),  // U+E2FA
            '' => Some(Self::S),       // U+E2FD
            '' => Some(Self::Sh),      // U+E303
            '' => Some(Self::T),       // U+E308
            '' => Some(Self::D),       // U+E30B
            '' => Some(Self::Ch),      // U+E315
            '' => Some(Self::J),       // U+E31B
            '' => Some(Self::Y),       // U+E31E
            '' => Some(Self::R),       // U+E322
            '' => Some(Self::K),       // U+E325
            '' => Some(Self::F),       // U+E32D
            '' => Some(Self::F_FINA),  // U+E32F
            '' => Some(Self::K_FINA),  // U+E33B
            '' => Some(Self::C),       // U+E33F
            '' => Some(Self::Z),       // U+E342
            '' => Some(Self::Hr),      // U+E346
            '' => Some(Self::Rh),      // U+E348
            _ => None,
        }
    }

    /// Map `(self, position)` to a UTN #57 [`PositionedWrittenUnit`] (from `menk-to-utn57` `menk_shape_map.json`).
    ///
    /// 根据 `menk-to-utn57` 四位置槽位表将 `(self, position)` 映射为 UTN #57 [`PositionedWrittenUnit`]。
    pub const fn to_utn57(self, position: Position) -> PositionedWrittenUnit {
        match (self, position) {
            (Self::A_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            (Self::A_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
            (Self::Aa, Position::Isol) => {
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol)
            }
            (Self::Aa, Position::Init | Position::Medi | Position::Fina) => {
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
                PositionedWrittenUnit::new(WrittenUnit::K, UnitPosition::Init)
            }
            (Self::K, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::K, UnitPosition::Medi)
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
            (Self::K_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::K, UnitPosition::Fina),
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
            (Self::Hr, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::Hr, UnitPosition::Medi)
            }
            (Self::Hr, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Hr, UnitPosition::Fina)
            }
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
        '' // U+E346 (ħ)
        | '' // U+E347 (ħ)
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

/// Return the representative shape character string of a single character (`ch` unchanged if outside Menk).
///
/// 获取单个字符对应的代表字形字符串（非孟克字符原样返回）。
pub fn get_char_shape(ch: char) -> String {
    if let Some(shapes) = menk_char_shapes(ch) {
        shapes.iter().map(|s| s.shape_char()).collect()
    } else {
        ch.to_string()
    }
}

/// Convert Menk characters in `text` to their representative shape characters, passing other characters through.
///
/// 将文本中的孟克字符转换为代表字形字符，其余字符原样保留。
pub fn get_shape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if let Some(shapes) = menk_char_shapes(ch) {
            for &s in shapes {
                out.push(s.shape_char());
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Return the single-character Mongolian Latin letter of a Menk PUA character (`U+E264..=U+E34F`),
/// matching `MenkCode::getStandardLatin` with unambiguous single-character notation (`ë`, `ŋ`, `ħ`, `ř`, `ł`, `ẑ`, `ĉ`).
///
/// 获取单个蒙科立字符（`U+E264..=U+E34F`）对应的单字符蒙古文拉丁转写（采用无歧义单字符记法）。
pub const fn menk_char_latin(ch: char) -> Option<char> {
    match ch {
        ''..='' => Some('a'),
        ''..='' => Some('e'),
        ''..='' => Some('i'),
        ''..='' => Some('o'),
        ''..='' => Some('u'),
        ''..='' => Some('ɵ'),
        ''..='' => Some('ʉ'),
        ''..='' => Some('ë'),
        ''..='' | '' | '' => Some('n'),
        ''..='' => Some('ŋ'),
        ''..='' => Some('b'),
        ''..='' => Some('p'),
        ''..='' => Some('h'),
        ''..='' => Some('g'),
        ''..='' => Some('m'),
        ''..='' => Some('l'),
        ''..='' => Some('s'),
        ''..='' => Some('š'),
        ''..='' => Some('t'),
        ''..='' => Some('d'),
        ''..='' => Some('c'),
        ''..='' => Some('z'),
        ''..='' => Some('y'),
        ''..='' => Some('r'),
        ''..='' => Some('w'),
        ''..='' => Some('f'),
        ''..='' => Some('k'),
        ''..='' => Some('č'),
        ''..='' => Some('ž'),
        ''..='' => Some('ħ'),
        ''..='' => Some('ř'),
        ''..='' => Some('ł'),
        '' => Some('ẑ'),
        '' => Some('ĉ'),
        _ => None,
    }
}

/// Return the approximate Unicode Mongolian letter (`U+1820..=U+1842`) of a Menk PUA character (`U+E264..=U+E34F`).
///
/// 获取单个蒙科立字符（`U+E264..=U+E34F`）对应的粗略蒙古文 Unicode 基础字母（`U+1820..=U+1842`，不含 FVS / MVS）。
pub const fn menk_char_letter(ch: char, k_letter: KLetter) -> Option<char> {
    match ch {
        ''..='' => Some('ᠠ'),
        ''..='' => Some('ᠡ'),
        ''..='' => Some('ᠢ'),
        ''..='' => Some('ᠣ'),
        ''..='' => Some('ᠤ'),
        ''..='' => Some('ᠥ'),
        ''..='' => Some('ᠦ'),
        ''..='' => Some('ᠧ'),
        ''..='' | '' | '' => Some('ᠨ'),
        ''..='' => Some('ᠩ'),
        ''..='' => Some('ᠪ'),
        ''..='' => Some('ᠫ'),
        ''..='' => Some('ᠬ'),
        ''..='' => Some('ᠭ'),
        ''..='' => Some('ᠮ'),
        ''..='' => Some('ᠯ'),
        ''..='' => Some('ᠰ'),
        ''..='' => Some('ᠱ'),
        ''..='' => Some('ᠲ'),
        ''..='' => Some('ᠳ'),
        ''..='' => Some('ᠴ'),
        ''..='' => Some('ᠵ'),
        ''..='' => Some('ᠶ'),
        ''..='' => Some('ᠷ'),
        ''..='' => Some('ᠸ'),
        ''..='' => Some('ᠹ'),
        ''..='' => Some(k_letter.as_char()),
        ''..='' => Some('ᠼ'),
        ''..='' => Some('ᠽ'),
        ''..='' => Some('ᠾ'),
        ''..='' => Some('ᠿ'),
        ''..='' => Some('ᡀ'),
        '' => Some('ᡁ'),
        '' => Some('ᡂ'),
        _ => None,
    }
}

/// Compute the positional slot (`Isol`, `Init`, `Medi`, `Fina`) of element `index` in a sub-chain of length `count`.
///
/// 计算长度为 `count` 的子链中第 `index` 个元素所处的位置槽位（`Isol`、`Init`、`Medi`、`Fina`）。
const fn slot_position(index: usize, count: usize) -> Position {
    match (index, count) {
        (0, 1) => Position::Isol,
        (0, _) => Position::Init,
        _ if index + 1 == count => Position::Fina,
        _ => Position::Medi,
    }
}

fn flush_chain<T>(chains: &mut Vec<Vec<T>>, current: &mut Vec<T>) {
    if !current.is_empty() {
        chains.push(std::mem::take(current));
    }
}

/// Transcribe a Menk PUA word (`U+E264..=U+E34F`) into its single-character Mongolian Latin
/// spelling (`ë`, `ŋ`, `ħ`, `ř`, `ł`, `ẑ`, `ĉ`).
///
/// 将蒙科立词串（`U+E264..=U+E34F`）转写为单字符蒙古文拉丁拼写（`ë`、`ŋ`、`ħ`、`ř`、`ł`、`ẑ`、`ĉ`）。
pub fn get_standard_latin(word: &str) -> Result<String, MenkShapeError> {
    let mut out = String::with_capacity(word.len());
    for (index, character) in word.chars().enumerate() {
        let ch = menk_char_latin(character).ok_or(MenkShapeError { index, character })?;
        out.push(ch);
    }
    Ok(out)
}

/// Approximate the pure Unicode Mongolian letter sequence (`U+1820..=U+1842`, without `MVS` or `FVS`)
/// of a Menk PUA word (`U+E264..=U+E34F`), using [`KLetter::Ka`] (`'ᠺ'` `U+183A`) for `'k'`.
///
/// 获取孟克编码词串（`U+E264..=U+E34F`）对应的粗略纯蒙古文 Unicode 基础字母串（不含 `MVS` / `FVS`）。
pub fn get_standard_letters(word: &str) -> Result<String, MenkShapeError> {
    get_standard_letters_with_k(word, KLetter::default())
}

/// Approximate the pure Unicode Mongolian letter sequence (`U+1820..=U+1842`, without `MVS` or `FVS`)
/// of a Menk PUA word (`U+E264..=U+E34F`) with an explicit [`KLetter`] choice (`'ᠺ'` vs `'ᠻ'`).
///
/// 按指定的 [`KLetter`]（`'ᠺ'` 或 `'ᠻ'`）获取孟克编码词串对应的粗略纯蒙古文 Unicode 基础字母串。
pub fn get_standard_letters_with_k(
    word: &str,
    k_letter: KLetter,
) -> Result<String, MenkShapeError> {
    let mut out = String::with_capacity(word.len());
    for (index, character) in word.chars().enumerate() {
        let ch =
            menk_char_letter(character, k_letter).ok_or(MenkShapeError { index, character })?;
        out.push(ch);
    }
    Ok(out)
}

/// Extract the [`MenkShape`] sequence of a Menk PUA word (`U+E264..=U+E34F`).
///
/// 提取孟克编码词串（`U+E264..=U+E34F`）对应的 [`MenkShape`] 基础字形序列。
pub fn menk_shapes(word: &str) -> Result<Vec<MenkShape>, MenkShapeError> {
    let mut out = Vec::with_capacity(word.len());
    for (index, character) in word.chars().enumerate() {
        let shapes = menk_char_shapes(character).ok_or(MenkShapeError { index, character })?;
        out.extend_from_slice(shapes);
    }
    Ok(out)
}

/// Parse a PUA shape string returned by [`get_shape`] into `Vec<MenkShape>`.
///
/// 将 [`get_shape`] 生成的代表字形字符串解析为 `Vec<MenkShape>`。
pub fn parse_menk_shapes(shape_str: &str) -> Result<Vec<MenkShape>, MenkShapeError> {
    let mut out = Vec::with_capacity(shape_str.len());
    for (index, character) in shape_str.chars().enumerate() {
        let shape =
            MenkShape::from_shape_char(character).ok_or(MenkShapeError { index, character })?;
        out.push(shape);
    }
    Ok(out)
}

/// Convert a Menk PUA word (`U+E264..=U+E34F`) directly into UTN #57 [`PositionedWrittenUnit`]s
/// (verbatim algorithm from `menk-to-utn57`).
///
/// 将孟克编码词串（`U+E264..=U+E34F`）直接转换为 UTN #57 [`PositionedWrittenUnit`] 序列：
/// 1. [`is_menk_char_only_init`]: flushes any preceding sub-chain before a strictly initial glyph;
/// 2. [`MenkShape::Aa`]: joins onto `A_INIT | A_MEDI | I | O` as `Aa:fina`, otherwise detaches as `Aa:isol`;
/// 3. [`is_menk_char_only_fina`]: flushes the current sub-chain after a strictly final glyph.
pub fn menk_word_to_utn57(word: &str) -> Result<Vec<PositionedWrittenUnit>, MenkShapeError> {
    let mut chains: Vec<Vec<MenkShape>> = Vec::new();
    let mut current: Vec<MenkShape> = Vec::new();
    let mut total_shapes = 0usize;

    for (index, character) in word.chars().enumerate() {
        let shapes = menk_char_shapes(character).ok_or(MenkShapeError { index, character })?;
        total_shapes += shapes.len();

        if is_menk_char_only_init(character) {
            flush_chain(&mut chains, &mut current);
        }
        for &shape in shapes {
            if shape == MenkShape::Aa
                && !matches!(
                    current.last(),
                    Some(MenkShape::A_INIT | MenkShape::A_MEDI | MenkShape::I | MenkShape::O)
                )
            {
                flush_chain(&mut chains, &mut current);
            }
            current.push(shape);
        }
        if is_menk_char_only_fina(character) {
            flush_chain(&mut chains, &mut current);
        }
    }
    flush_chain(&mut chains, &mut current);

    let mut out = Vec::with_capacity(total_shapes);
    for chain in &chains {
        let len = chain.len();
        for (i, &shape) in chain.iter().enumerate() {
            out.push(shape.to_utn57(slot_position(i, len)));
        }
    }
    Ok(out)
}

/// Partition a slice of `(cluster, menk_char)` items (all verified in `U+E264..=U+E34F`) into
/// sub-chains of `(cluster, MenkShape)` using the exact `menk_word_to_utn57` splitting rules.
pub(crate) fn split_menk_char_subchains(chars: &[(usize, char)]) -> Vec<Vec<(usize, MenkShape)>> {
    let mut chains: Vec<Vec<(usize, MenkShape)>> = Vec::new();
    let mut current: Vec<(usize, MenkShape)> = Vec::new();

    for &(cluster, character) in chars {
        let Some(shapes) = menk_char_shapes(character) else {
            continue;
        };
        if is_menk_char_only_init(character) {
            flush_chain(&mut chains, &mut current);
        }
        for &shape in shapes {
            if shape == MenkShape::Aa
                && !matches!(
                    current.last().map(|&(_, s)| s),
                    Some(MenkShape::A_INIT | MenkShape::A_MEDI | MenkShape::I | MenkShape::O)
                )
            {
                flush_chain(&mut chains, &mut current);
            }
            current.push((cluster, shape));
        }
        if is_menk_char_only_fina(character) {
            flush_chain(&mut chains, &mut current);
        }
    }
    flush_chain(&mut chains, &mut current);
    chains
}
