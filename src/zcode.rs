//! Direct ZCode / Z52 (`U+1865..=U+18AA` sparse, 52 glyph codepoints + 21 overloaded punctuation
//! codepoints `U+184F..=U+1863`) shape extraction and UTN #57 `PositionedWrittenUnit` conversion,
//! operating in pure Rust without any font binary or `*.profile.json`.
//!
//! ZCode / Z52 编码（`U+1865..=U+18AA` 共 52 个无重复字形码位 + `U+184F..=U+1863` 共 21 个
//! 重载标点码位）纯 Rust 免字体、免 JSON 直转 UTN #57 [`PositionedWrittenUnit`] 模块。
//!
//! Unlike Menksoft PUA (which encodes 236 contextual PUA clones that collapse into 44 representative
//! shapes), ZCode (`Z52`) has **zero duplicate glyph codepoints** — each of the 52 glyph codepoints
//! maps 1-to-1 to its own atomic [`ZCodeShape`] variant.

use std::error::Error as StdError;
use std::fmt;

use mongol_norm::{Position, PositionedWrittenUnit, UnitPosition, WrittenUnit};

/// Error returned when an input character is outside the 52-codepoint ZCode glyph inventory
/// (`U+1865..=U+18AA` sparse).
///
/// 当输入字符不在 52 个 ZCode 字形码位范围内时返回的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZCodeShapeError {
    /// Character index (0-based in `.chars()`) where the unsupported character occurred.
    /// 非法字符所在的字符下标（按 `.chars()` 从 0 计数）。
    pub index: usize,
    /// The unsupported character.
    /// 不受支持的字符。
    pub character: char,
}

impl fmt::Display for ZCodeShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported ZCode character U+{:04X} at char index {}",
            self.character as u32, self.index
        )
    }
}

impl StdError for ZCodeShapeError {}

/// Translate one of the 21 ZCode overloaded punctuation codepoints (`U+184F..=U+1863`) to its
/// standard Unicode punctuation character.
///
/// Only apply this mapping inside the explicit ZCode / Z52 shaper; never reinterpret `U+184F..=U+1863`
/// (Todo / Sibe letters in standard Unicode) outside ZCode / Z52.
///
/// 将 ZCode / Z52 重载占用的 21 个标点码位（`U+184F..=U+1863`）还原为标准 Unicode 标点字符。
/// 仅限在 ZCode / Z52 塑形器内部调用，切勿在普通 Unicode 文本中误转托忒/锡伯字母。
pub const fn zcode_punctuation(ch: char) -> Option<char> {
    match ch {
        '\u{184F}' => Some('\u{00B7}'), // 'ᡏ' -> · MIDDLE DOT
        '\u{1850}' => Some('\u{2048}'), // 'ᡐ' -> ⁈ QUESTION EXCLAMATION MARK
        '\u{1851}' => Some('\u{2049}'), // 'ᡑ' -> ⁉ EXCLAMATION QUESTION MARK
        '\u{1852}' => Some('!'),        // 'ᡒ' -> ! EXCLAMATION MARK
        '\u{1853}' => Some('?'),        // 'ᡓ' -> ? QUESTION MARK
        '\u{1854}' => Some(';'),        // 'ᡔ' -> ; SEMICOLON
        '\u{1855}' => Some('('),        // 'ᡕ' -> ( LEFT PARENTHESIS
        '\u{1856}' => Some(')'),        // 'ᡖ' -> ) RIGHT PARENTHESIS
        '\u{1857}' => Some('\u{3008}'), // 'ᡗ' -> 〈 LEFT ANGLE BRACKET
        '\u{1858}' => Some('\u{3009}'), // 'ᡘ' -> 〉 RIGHT ANGLE BRACKET
        '\u{1859}' => Some('\u{3014}'), // 'ᡙ' -> 〔 LEFT TORTOISE SHELL BRACKET
        '\u{185A}' => Some('\u{3015}'), // 'ᡚ' -> 〕 RIGHT TORTOISE SHELL BRACKET
        '\u{185B}' => Some('\u{300A}'), // 'ᡛ' -> 《 LEFT DOUBLE ANGLE BRACKET
        '\u{185C}' => Some('\u{300B}'), // 'ᡜ' -> 》 RIGHT DOUBLE ANGLE BRACKET
        '\u{185D}' => Some('\u{300E}'), // 'ᡝ' -> 『 LEFT WHITE CORNER BRACKET
        '\u{185E}' => Some('\u{300F}'), // 'ᡞ' -> 』 RIGHT WHITE CORNER BRACKET
        '\u{185F}' => Some(','),        // 'ᡟ' -> , COMMA
        '\u{1860}' => Some('\u{00D7}'), // 'ᡠ' -> × MULTIPLICATION SIGN
        '\u{1861}' => Some('\u{203B}'), // 'ᡡ' -> ※ REFERENCE MARK
        '\u{1862}' => Some('-'),        // 'ᡢ' -> - HYPHEN-MINUS
        '\u{1863}' => Some('|'),        // 'ᡣ' -> | VERTICAL LINE
        _ => None,
    }
}

/// Returns `true` when `ch` is one of the 21 ZCode overloaded punctuation codepoints (`U+184F..=U+1863`).
///
/// 判断 `ch` 是否属于 ZCode / Z52 的 21 个重载标点码位（`U+184F..=U+1863`）。
pub const fn is_zcode_punctuation(ch: char) -> bool {
    zcode_punctuation(ch).is_some()
}

/// Returns `true` when `ch` is the ZCode Nirugu / spine extender (`U+186E`, `≡ U+180A ᠊`).
///
/// 判断 `ch` 是否为 ZCode 延音符 Nirugu（`U+186E`，对应 `U+180A ᠊`）。
pub const fn is_zcode_nirugu(ch: char) -> bool {
    ch == '\u{186E}' // 'ᡮ'
}

/// Atomic 1-to-1 ZCode (`Z52`) glyph shape (`52` distinct codepoints in `U+1865..=U+18AA` sparse).
///
/// Each variant corresponds bijectively to one Z52 codepoint (verified visually against
/// `z52horqtsagaantig.ttf` / `z52tsagaantig.ttf` and structurally against `FROM_Z52` / `TO_Z52`).
///
/// ZCode (`Z52`) 原子字形枚举（共 `52` 个，与 `U+1865..=U+18AA` 中的 52 个码位一一对应，无重复码位合并层）。
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ZCodeShape {
    /// `A:init` (`'ᡥ'`, `U+1865`): initial crown + tooth.
    A_INIT,
    /// `Tail` (`'ᡦ'`, `U+1866`): short left-curving final-closing stroke (turns `O -> Ue:fina`, `I -> I:fina`,
    /// and open-stem consonants `T/D/Ch/J/W/C/Z/Hr/Rh -> *:fina`).
    Tail,
    /// `A:fina` (`'ᡧ'`, `U+1867`): upward-right sweeping final `A`/`E` tail (`orhits`).
    A_FINA,
    /// `Aa` (`'ᡨ'`, `U+1868`): downward-left sweeping `Aa` tail (`Aa:fina` when cursive after any
    /// of the 26 open-spine shapes where [`Self::joins_cursive_aa`] is `true`, or Chachlag
    /// `Aa:isol` when detached at word start or after any of the 26 `only_fina` / `bow` shapes
    /// where [`Self::splits_before_aa`] is `true`).
    Aa,
    /// `A:medi` (`'ᡪ'`, `U+186A`): single medial tooth.
    A_MEDI,
    /// `I:fina` (`'ᡫ'`, `U+186B`): hooked final/isolated `I` bow (`I:isol` when isolated, `I:fina` when attached).
    I_FINA,
    /// `I` (`'ᡬ'`, `U+186C`): shin stroke (`I:init` / `I:medi`; `+ Tail -> I:fina`).
    I,
    /// `O` (`'ᡭ'`, `U+186D`): round belly loop (`O:init` / `O:medi` / `O:fina`; `+ Tail -> Ue:fina`).
    O,
    /// `Nirugu` (`'ᡮ'`, `U+186E`): spine extender bar (`WrittenUnit::Nirugu`).
    Nirugu,
    /// `N:init` (`'ᡯ'`, `U+186F`): initial dotted `N`.
    N_INIT,
    /// `N:fina` (`'ᡰ'`, `U+1870`): final dotted `N` tail (`N:fina`; followed by `Aa` yields `[N:fina, Aa:isol]`).
    N_FINA,
    /// `N:medi` (`'ᡱ'`, `U+1871`): medial dotted `N` tooth.
    N_MEDI,
    /// `B:fina` (`'ᡲ'`, `U+1872`): closed final `B`.
    B_FINA,
    /// `B` (`'ᡳ'`, `U+1873`): narrow `B` bow (`U:isol` / `B:init` / `B:medi` / `U:fina`).
    B,
    /// `B:round` (`'ᡴ'`, `U+1874`): wide/round `B` bow preceding round vowel `O` (`B:init` / `B:medi`).
    B_ROUND,
    /// `P:fina` (`'ᡵ'`, `U+1875`): closed final `P`.
    P_FINA,
    /// `P` (`'ᡶ'`, `U+1876`): narrow `P` bow (`P:init` / `P:medi`).
    P,
    /// `P:round` (`'ᡷ'`, `U+1877`): wide/round `P` bow preceding round vowel `O` (`P:init` / `P:medi`).
    P_ROUND,
    /// `H:init` (`'ᡸ'`, `U+1878`): initial masculine `H` (double-bow crown, undotted).
    H_INIT,
    /// `H:fina` (`'ᢇ'`, `U+1887`): final masculine `H` (double-tooth + upward-right tail, undotted).
    H_FINA,
    /// `Hx:init` (`'ᢈ'`, `U+1888`): initial dotted `G`/`Hx` (double-bow crown + 2 dots).
    Hx_INIT,
    /// `Hx:fina` (`'ᢉ'`, `U+1889`): final dotted `G`/`Hx` tail (`Hx:fina`; followed by `Aa` yields `[Hx:fina, Aa:isol]`).
    Hx_FINA,
    /// `G` (`'ᢊ'`, `U+188A`): narrow feminine `G`/`K` bow (`G:init` / `G:medi`).
    G,
    /// `G:round` (`'ᢋ'`, `U+188B`): wide/round feminine `G`/`K` bow preceding round vowel `O` (`G:init` / `G:medi`).
    G_ROUND,
    /// `M:init` (`'ᢌ'`, `U+188C`): initial `M`.
    M_INIT,
    /// `M:fina` (`'ᢍ'`, `U+188D`): final `M`.
    M_FINA,
    /// `M:medi` (`'ᢎ'`, `U+188E`): medial `M`.
    M_MEDI,
    /// `L:init` (`'ᢏ'`, `U+188F`): initial `L`.
    L_INIT,
    /// `L:fina` (`'ᢐ'`, `U+1890`): final `L`.
    L_FINA,
    /// `L:medi` (`'ᢑ'`, `U+1891`): medial `L`.
    L_MEDI,
    /// `S:fina` (`'ᢓ'`, `U+1893`): final `S` tail.
    S_FINA,
    /// `S` (`'ᢔ'`, `U+1894`): initial/medial `S` (`S:init` / `S:medi`; joins cursively before `Aa`).
    S,
    /// `Sh:fina` (`'ᢖ'`, `U+1896`): final `Sh` tail (with 2 dots).
    Sh_FINA,
    /// `Sh` (`'ᢗ'`, `U+1897`): initial/medial `Sh` (`Sh:init` / `Sh:medi`; joins cursively before `Aa`).
    Sh,
    /// `T` (`'ᢘ'`, `U+1898`): `T` (`T:init` / `T:medi`; `+ Tail -> T:fina`).
    T,
    /// `D` (`'ᢙ'`, `U+1899`): `D` (`D:init` / `D:medi`; `+ Tail -> D:fina`).
    D,
    /// `Ch` (`'ᢚ'`, `U+189A`): `Ch` (`Ch:init` / `Ch:medi`; `+ Tail -> Ch:fina`).
    Ch,
    /// `J` (`'ᢛ'`, `U+189B`): `J` (`J:medi`; `+ Tail -> J:fina`).
    J,
    /// `Y` (`'ᢜ'`, `U+189C`): `Y` (`Y:init` / `Y:medi`).
    Y,
    /// `R:fina` (`'ᢝ'`, `U+189D`): final `R`.
    R_FINA,
    /// `R` (`'ᢞ'`, `U+189E`): initial/medial `R` (`R:init` / `R:medi`).
    R,
    /// `W` (`'ᢟ'`, `U+189F`): `W` (`W:init` / `W:medi`; `+ Tail -> W:fina`).
    W,
    /// `F:fina` (`'ᢠ'`, `U+18A0`): closed final `F`.
    F_FINA,
    /// `F` (`'ᢡ'`, `U+18A1`): narrow `F` bow (`F:init` / `F:medi`).
    F,
    /// `F:round` (`'ᢢ'`, `U+18A2`): wide/round `F` bow preceding round vowel `O` (`F:init` / `F:medi`).
    F_ROUND,
    /// `K:fina` (`'ᢣ'`, `U+18A3`): closed final `K`.
    K_FINA,
    /// `K` (`'ᢤ'`, `U+18A4`): narrow `K` bow (`K:init` / `K:medi`).
    K,
    /// `K:round` (`'ᢥ'`, `U+18A5`): wide/round `K` bow preceding round vowel `O` (`K:init` / `K:medi`).
    K_ROUND,
    /// `C` (`'ᢦ'`, `U+18A6`): `C` (`C:init` / `C:medi`; `+ Tail -> C:fina`).
    C,
    /// `Z` (`'ᢧ'`, `U+18A7`): `Z` (`Z:init` / `Z:medi`; `+ Tail -> Z:fina`).
    Z,
    /// `Hr` (`'ᢨ'`, `U+18A8`): Galik `Hr` (`Zr:init` / `Hr:medi`; `+ Tail -> Hr:fina`).
    Hr,
    /// `Rh` (`'ᢪ'`, `U+18AA`): Galik `Rh` (`Rh:init` / `Rh:medi`; `+ Tail -> Rh:fina`).
    Rh,
}

/// Alias for [`ZCodeShape`].
/// [`ZCodeShape`] 的别名。
pub type Z52Shape = ZCodeShape;

impl ZCodeShape {
    /// All 52 ZCode (`Z52`) glyph shapes in ascending Unicode codepoint order (`U+1865..=U+18AA`).
    ///
    /// 按码位升序排列的全部 52 个 ZCode（`Z52`）原子字形。
    pub const ALL: &'static [Self] = &[
        Self::A_INIT,
        Self::Tail,
        Self::A_FINA,
        Self::Aa,
        Self::A_MEDI,
        Self::I_FINA,
        Self::I,
        Self::O,
        Self::Nirugu,
        Self::N_INIT,
        Self::N_FINA,
        Self::N_MEDI,
        Self::B_FINA,
        Self::B,
        Self::B_ROUND,
        Self::P_FINA,
        Self::P,
        Self::P_ROUND,
        Self::H_INIT,
        Self::H_FINA,
        Self::Hx_INIT,
        Self::Hx_FINA,
        Self::G,
        Self::G_ROUND,
        Self::M_INIT,
        Self::M_FINA,
        Self::M_MEDI,
        Self::L_INIT,
        Self::L_FINA,
        Self::L_MEDI,
        Self::S_FINA,
        Self::S,
        Self::Sh_FINA,
        Self::Sh,
        Self::T,
        Self::D,
        Self::Ch,
        Self::J,
        Self::Y,
        Self::R_FINA,
        Self::R,
        Self::W,
        Self::F_FINA,
        Self::F,
        Self::F_ROUND,
        Self::K_FINA,
        Self::K,
        Self::K_ROUND,
        Self::C,
        Self::Z,
        Self::Hr,
        Self::Rh,
    ];

    /// Canonical human-readable shape name (e.g. `"A:init"`, `"Aa"`, `"B:round"`, `"Tail"`).
    ///
    /// 规范可读字形名称（如 `"A:init"`、`"Aa"`、`"B:round"`、`"Tail"`）。
    pub const fn name(self) -> &'static str {
        match self {
            Self::A_INIT => "A:init",
            Self::Tail => "Tail",
            Self::A_FINA => "A:fina",
            Self::Aa => "Aa",
            Self::A_MEDI => "A:medi",
            Self::I_FINA => "I:fina",
            Self::I => "I",
            Self::O => "O",
            Self::Nirugu => "Nirugu",
            Self::N_INIT => "N:init",
            Self::N_FINA => "N:fina",
            Self::N_MEDI => "N:medi",
            Self::B_FINA => "B:fina",
            Self::B => "B",
            Self::B_ROUND => "B:round",
            Self::P_FINA => "P:fina",
            Self::P => "P",
            Self::P_ROUND => "P:round",
            Self::H_INIT => "H:init",
            Self::H_FINA => "H:fina",
            Self::Hx_INIT => "Hx:init",
            Self::Hx_FINA => "Hx:fina",
            Self::G => "G",
            Self::G_ROUND => "G:round",
            Self::M_INIT => "M:init",
            Self::M_FINA => "M:fina",
            Self::M_MEDI => "M:medi",
            Self::L_INIT => "L:init",
            Self::L_FINA => "L:fina",
            Self::L_MEDI => "L:medi",
            Self::S_FINA => "S:fina",
            Self::S => "S",
            Self::Sh_FINA => "Sh:fina",
            Self::Sh => "Sh",
            Self::T => "T",
            Self::D => "D",
            Self::Ch => "Ch",
            Self::J => "J",
            Self::Y => "Y",
            Self::R_FINA => "R:fina",
            Self::R => "R",
            Self::W => "W",
            Self::F_FINA => "F:fina",
            Self::F => "F",
            Self::F_ROUND => "F:round",
            Self::K_FINA => "K:fina",
            Self::K => "K",
            Self::K_ROUND => "K:round",
            Self::C => "C",
            Self::Z => "Z",
            Self::Hr => "Hr",
            Self::Rh => "Rh",
        }
    }

    /// Return the exact ZCode (`Z52`) Unicode character (`U+1865..=U+18AA`) for this shape.
    ///
    /// 返回该字形唯一对应的 ZCode（`Z52`）字符（`U+1865..=U+18AA`）。
    pub const fn as_char(self) -> char {
        match self {
            Self::A_INIT => '\u{1865}',  // 'ᡥ'
            Self::Tail => '\u{1866}',    // 'ᡦ'
            Self::A_FINA => '\u{1867}',  // 'ᡧ'
            Self::Aa => '\u{1868}',      // 'ᡨ'
            Self::A_MEDI => '\u{186A}',  // 'ᡪ'
            Self::I_FINA => '\u{186B}',  // 'ᡫ'
            Self::I => '\u{186C}',       // 'ᡬ'
            Self::O => '\u{186D}',       // 'ᡭ'
            Self::Nirugu => '\u{186E}',  // 'ᡮ'
            Self::N_INIT => '\u{186F}',  // 'ᡯ'
            Self::N_FINA => '\u{1870}',  // 'ᡰ'
            Self::N_MEDI => '\u{1871}',  // 'ᡱ'
            Self::B_FINA => '\u{1872}',  // 'ᡲ'
            Self::B => '\u{1873}',       // 'ᡳ'
            Self::B_ROUND => '\u{1874}', // 'ᡴ'
            Self::P_FINA => '\u{1875}',  // 'ᡵ'
            Self::P => '\u{1876}',       // 'ᡶ'
            Self::P_ROUND => '\u{1877}', // 'ᡷ'
            Self::H_INIT => '\u{1878}',  // 'ᡸ'
            Self::H_FINA => '\u{1887}',  // 'ᢇ'
            Self::Hx_INIT => '\u{1888}', // 'ᢈ'
            Self::Hx_FINA => '\u{1889}', // 'ᢉ'
            Self::G => '\u{188A}',       // 'ᢊ'
            Self::G_ROUND => '\u{188B}', // 'ᢋ'
            Self::M_INIT => '\u{188C}',  // 'ᢌ'
            Self::M_FINA => '\u{188D}',  // 'ᢍ'
            Self::M_MEDI => '\u{188E}',  // 'ᢎ'
            Self::L_INIT => '\u{188F}',  // 'ᢏ'
            Self::L_FINA => '\u{1890}',  // 'ᢐ'
            Self::L_MEDI => '\u{1891}',  // 'ᢑ'
            Self::S_FINA => '\u{1893}',  // 'ᢓ'
            Self::S => '\u{1894}',       // 'ᢔ'
            Self::Sh_FINA => '\u{1896}', // 'ᢖ'
            Self::Sh => '\u{1897}',      // 'ᢗ'
            Self::T => '\u{1898}',       // 'ᢘ'
            Self::D => '\u{1899}',       // 'ᢙ'
            Self::Ch => '\u{189A}',      // 'ᢚ'
            Self::J => '\u{189B}',       // 'ᢛ'
            Self::Y => '\u{189C}',       // 'ᢜ'
            Self::R_FINA => '\u{189D}',  // 'ᢝ'
            Self::R => '\u{189E}',       // 'ᢞ'
            Self::W => '\u{189F}',       // 'ᢟ'
            Self::F_FINA => '\u{18A0}',  // 'ᢠ'
            Self::F => '\u{18A1}',       // 'ᢡ'
            Self::F_ROUND => '\u{18A2}', // 'ᢢ'
            Self::K_FINA => '\u{18A3}',  // 'ᢣ'
            Self::K => '\u{18A4}',       // 'ᢤ'
            Self::K_ROUND => '\u{18A5}', // 'ᢥ'
            Self::C => '\u{18A6}',       // 'ᢦ'
            Self::Z => '\u{18A7}',       // 'ᢧ'
            Self::Hr => '\u{18A8}',      // 'ᢨ'
            Self::Rh => '\u{18AA}',      // 'ᢪ'
        }
    }

    /// Parse a ZCode (`Z52`) glyph character (`U+1865..=U+18AA` sparse) into its [`ZCodeShape`].
    ///
    /// 将单个 ZCode（`Z52`）字形码位直接解析为对应的 [`ZCodeShape`]（1 对 1 映射）。
    pub const fn from_char(ch: char) -> Option<Self> {
        match ch {
            '\u{1865}' => Some(Self::A_INIT),  // 'ᡥ'
            '\u{1866}' => Some(Self::Tail),    // 'ᡦ'
            '\u{1867}' => Some(Self::A_FINA),  // 'ᡧ'
            '\u{1868}' => Some(Self::Aa),      // 'ᡨ'
            '\u{186A}' => Some(Self::A_MEDI),  // 'ᡪ'
            '\u{186B}' => Some(Self::I_FINA),  // 'ᡫ'
            '\u{186C}' => Some(Self::I),       // 'ᡬ'
            '\u{186D}' => Some(Self::O),       // 'ᡭ'
            '\u{186E}' => Some(Self::Nirugu),  // 'ᡮ'
            '\u{186F}' => Some(Self::N_INIT),  // 'ᡯ'
            '\u{1870}' => Some(Self::N_FINA),  // 'ᡰ'
            '\u{1871}' => Some(Self::N_MEDI),  // 'ᡱ'
            '\u{1872}' => Some(Self::B_FINA),  // 'ᡲ'
            '\u{1873}' => Some(Self::B),       // 'ᡳ'
            '\u{1874}' => Some(Self::B_ROUND), // 'ᡴ'
            '\u{1875}' => Some(Self::P_FINA),  // 'ᡵ'
            '\u{1876}' => Some(Self::P),       // 'ᡶ'
            '\u{1877}' => Some(Self::P_ROUND), // 'ᡷ'
            '\u{1878}' => Some(Self::H_INIT),  // 'ᡸ'
            '\u{1887}' => Some(Self::H_FINA),  // 'ᢇ'
            '\u{1888}' => Some(Self::Hx_INIT), // 'ᢈ'
            '\u{1889}' => Some(Self::Hx_FINA), // 'ᢉ'
            '\u{188A}' => Some(Self::G),       // 'ᢊ'
            '\u{188B}' => Some(Self::G_ROUND), // 'ᢋ'
            '\u{188C}' => Some(Self::M_INIT),  // 'ᢌ'
            '\u{188D}' => Some(Self::M_FINA),  // 'ᢍ'
            '\u{188E}' => Some(Self::M_MEDI),  // 'ᢎ'
            '\u{188F}' => Some(Self::L_INIT),  // 'ᢏ'
            '\u{1890}' => Some(Self::L_FINA),  // 'ᢐ'
            '\u{1891}' => Some(Self::L_MEDI),  // 'ᢑ'
            '\u{1893}' => Some(Self::S_FINA),  // 'ᢓ'
            '\u{1894}' => Some(Self::S),       // 'ᢔ'
            '\u{1896}' => Some(Self::Sh_FINA), // 'ᢖ'
            '\u{1897}' => Some(Self::Sh),      // 'ᢗ'
            '\u{1898}' => Some(Self::T),       // 'ᢘ'
            '\u{1899}' => Some(Self::D),       // 'ᢙ'
            '\u{189A}' => Some(Self::Ch),      // 'ᢚ'
            '\u{189B}' => Some(Self::J),       // 'ᢛ'
            '\u{189C}' => Some(Self::Y),       // 'ᢜ'
            '\u{189D}' => Some(Self::R_FINA),  // 'ᢝ'
            '\u{189E}' => Some(Self::R),       // 'ᢞ'
            '\u{189F}' => Some(Self::W),       // 'ᢟ'
            '\u{18A0}' => Some(Self::F_FINA),  // 'ᢠ'
            '\u{18A1}' => Some(Self::F),       // 'ᢡ'
            '\u{18A2}' => Some(Self::F_ROUND), // 'ᢢ'
            '\u{18A3}' => Some(Self::K_FINA),  // 'ᢣ'
            '\u{18A4}' => Some(Self::K),       // 'ᢤ'
            '\u{18A5}' => Some(Self::K_ROUND), // 'ᢥ'
            '\u{18A6}' => Some(Self::C),       // 'ᢦ'
            '\u{18A7}' => Some(Self::Z),       // 'ᢧ'
            '\u{18A8}' => Some(Self::Hr),      // 'ᢨ'
            '\u{18AA}' => Some(Self::Rh),      // 'ᢪ'
            _ => None,
        }
    }

    /// True when this shape is strictly initial (starts a new sub-chain; 6 shapes).
    ///
    /// 判断该字形是否仅用于词首（在前方切分子链；共 6 种）。
    pub const fn is_only_init(self) -> bool {
        matches!(
            self,
            Self::A_INIT
                | Self::N_INIT
                | Self::H_INIT
                | Self::Hx_INIT
                | Self::M_INIT
                | Self::L_INIT
        )
    }

    /// True when this shape is strictly final (closes the current sub-chain; 16 shapes).
    ///
    /// 判断该字形是否仅用于词尾（在后方切分子链；共 16 种）。
    pub const fn is_only_fina(self) -> bool {
        matches!(
            self,
            Self::Tail
                | Self::A_FINA
                | Self::Aa
                | Self::I_FINA
                | Self::N_FINA
                | Self::B_FINA
                | Self::P_FINA
                | Self::H_FINA
                | Self::Hx_FINA
                | Self::M_FINA
                | Self::L_FINA
                | Self::S_FINA
                | Self::Sh_FINA
                | Self::R_FINA
                | Self::F_FINA
                | Self::K_FINA
        )
    }

    /// True when this shape is one of the 10 overhanging bow shapes (`B`, `B:round`, `P`,
    /// `P:round`, `G`, `G:round`, `F`, `F:round`, `K`, `K:round`).
    ///
    /// 判断该字形是否属于 10 种悬弓字形（`B`、`B:round`、`P`、`P:round`、`G`、`G:round`、
    /// `F`、`F:round`、`K`、`K:round`）。
    pub const fn is_bow(self) -> bool {
        matches!(
            self,
            Self::B
                | Self::B_ROUND
                | Self::P
                | Self::P_ROUND
                | Self::G
                | Self::G_ROUND
                | Self::F
                | Self::F_ROUND
                | Self::K
                | Self::K_ROUND
        )
    }

    /// True when a following [`ZCodeShape::Aa`] (`'ᡨ'`, `U+1868`) detaches into a new sub-chain
    /// as Chachlag `Aa:isol` (26 shapes: 16 [`Self::is_only_fina`] + 10 [`Self::is_bow`]).
    ///
    /// 判断紧随 `self` 之后的 [`ZCodeShape::Aa`]（`'ᡨ'`，`U+1868`）是否切分为脱离式牙床甩尾
    /// `Aa:isol`（共 26 种：16 种 [`Self::is_only_fina`] + 10 种 [`Self::is_bow`]）。
    pub const fn splits_before_aa(self) -> bool {
        self.is_only_fina() || self.is_bow()
    }

    /// True when [`ZCodeShape::Aa`] (`'ᡨ'`, `U+1868`) cursively attaches to `self` as `Aa:fina`
    /// (the 26 open-spine shapes where `!self.splits_before_aa()`). After any of the 26
    /// [`Self::splits_before_aa`] shapes, `Aa` detaches as Chachlag `Aa:isol`.
    ///
    /// 判断 [`ZCodeShape::Aa`]（`'ᡨ'`，`U+1868`）紧随 `self` 之后时是否构成连写 `Aa:fina`
    /// （共 26 种开放主干字形，即 `!self.splits_before_aa()`；其余 26 种 `only_fina` / `bow`
    /// 字形后的 `Aa` 均切分为脱离式 `Aa:isol`）。
    pub const fn joins_cursive_aa(self) -> bool {
        !self.splits_before_aa()
    }

    /// When `self` is immediately followed by [`ZCodeShape::Tail`] (`U+1866`), return the
    /// combined final [`PositionedWrittenUnit`].
    ///
    /// 当 `self` 紧接短收尾笔画 [`ZCodeShape::Tail`]（`U+1866`）时，返回组合后的词尾
    /// [`PositionedWrittenUnit`]（如 `O + Tail -> Ue:fina`、`I + Tail -> I:fina`、`T + Tail -> T:fina` 等）。
    pub const fn combine_with_tail(self) -> Option<PositionedWrittenUnit> {
        match self {
            Self::O => Some(PositionedWrittenUnit::new(
                WrittenUnit::Ue,
                UnitPosition::Fina,
            )),
            Self::I => Some(PositionedWrittenUnit::new(
                WrittenUnit::I,
                UnitPosition::Fina,
            )),
            Self::T => Some(PositionedWrittenUnit::new(
                WrittenUnit::T,
                UnitPosition::Fina,
            )),
            Self::D => Some(PositionedWrittenUnit::new(
                WrittenUnit::D,
                UnitPosition::Fina,
            )),
            Self::Ch => Some(PositionedWrittenUnit::new(
                WrittenUnit::Ch,
                UnitPosition::Fina,
            )),
            Self::J => Some(PositionedWrittenUnit::new(
                WrittenUnit::J,
                UnitPosition::Fina,
            )),
            Self::W => Some(PositionedWrittenUnit::new(
                WrittenUnit::W,
                UnitPosition::Fina,
            )),
            Self::C => Some(PositionedWrittenUnit::new(
                WrittenUnit::C,
                UnitPosition::Fina,
            )),
            Self::Z => Some(PositionedWrittenUnit::new(
                WrittenUnit::Z,
                UnitPosition::Fina,
            )),
            Self::Hr => Some(PositionedWrittenUnit::new(
                WrittenUnit::Hr,
                UnitPosition::Fina,
            )),
            Self::Rh => Some(PositionedWrittenUnit::new(
                WrittenUnit::Rh,
                UnitPosition::Fina,
            )),
            _ => None,
        }
    }

    /// Map `(self, position)` to a UTN #57 [`PositionedWrittenUnit`].
    ///
    /// 根据连写位置槽位（`Isol` / `Init` / `Medi` / `Fina`）将 `self` 映射为 UTN #57 [`PositionedWrittenUnit`]。
    pub const fn to_utn57(self, position: Position) -> PositionedWrittenUnit {
        match (self, position) {
            (Self::A_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            (Self::Tail, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
            (Self::A_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
            (Self::Aa, Position::Isol) => {
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol)
            }
            (Self::Aa, Position::Init | Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina)
            }
            (Self::A_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Medi),
            (Self::I_FINA, Position::Isol) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Isol)
            }
            (Self::I_FINA, Position::Init | Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Fina)
            }
            (Self::I, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Init)
            }
            (Self::I, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Medi)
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
            (Self::Nirugu, _) => {
                PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control)
            }
            (Self::N_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Init),
            (Self::N_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Fina),
            (Self::N_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Medi),
            (Self::B_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Fina),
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
            (Self::B_ROUND, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Init)
            }
            (Self::B_ROUND, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Medi)
            }
            (Self::P_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::P, UnitPosition::Fina),
            (Self::P | Self::P_ROUND, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::P, UnitPosition::Init)
            }
            (Self::P | Self::P_ROUND, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::P, UnitPosition::Medi)
            }
            (Self::H_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::H, UnitPosition::Init),
            (Self::H_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::H, UnitPosition::Fina),
            (Self::Hx_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::Hx, UnitPosition::Init),
            (Self::Hx_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::Hx, UnitPosition::Fina),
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
            (Self::G_ROUND, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::G, UnitPosition::Init)
            }
            (Self::G_ROUND, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::G, UnitPosition::Medi)
            }
            (Self::M_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::M, UnitPosition::Init),
            (Self::M_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::M, UnitPosition::Fina),
            (Self::M_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::M, UnitPosition::Medi),
            (Self::L_INIT, _) => PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Init),
            (Self::L_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Fina),
            (Self::L_MEDI, _) => PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Medi),
            (Self::S_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Fina),
            (Self::S, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Init)
            }
            (Self::S, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Medi)
            }
            (Self::S, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Fina)
            }
            (Self::Sh_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::Sh, UnitPosition::Fina),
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
            (Self::R_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Fina),
            (Self::R, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Init)
            }
            (Self::R, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Medi)
            }
            (Self::W, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::W, UnitPosition::Init)
            }
            (Self::W, Position::Medi) => {
                PositionedWrittenUnit::new(WrittenUnit::W, UnitPosition::Medi)
            }
            (Self::W, Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::W, UnitPosition::Fina)
            }
            (Self::F_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::F, UnitPosition::Fina),
            (Self::F | Self::F_ROUND, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::F, UnitPosition::Init)
            }
            (Self::F | Self::F_ROUND, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::F, UnitPosition::Medi)
            }
            (Self::K_FINA, _) => PositionedWrittenUnit::new(WrittenUnit::K, UnitPosition::Fina),
            (Self::K | Self::K_ROUND, Position::Isol | Position::Init) => {
                PositionedWrittenUnit::new(WrittenUnit::K, UnitPosition::Init)
            }
            (Self::K | Self::K_ROUND, Position::Medi | Position::Fina) => {
                PositionedWrittenUnit::new(WrittenUnit::K, UnitPosition::Medi)
            }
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

impl fmt::Display for ZCodeShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Extract the [`ZCodeShape`] sequence of a ZCode (`Z52`) word (`U+1865..=U+18AA` sparse).
///
/// 提取 ZCode（`Z52`）词串对应的 [`ZCodeShape`] 原子字形序列。
pub fn zcode_shapes(word: &str) -> Result<Vec<ZCodeShape>, ZCodeShapeError> {
    let mut out = Vec::with_capacity(word.len());
    for (index, character) in word.chars().enumerate() {
        let shape = ZCodeShape::from_char(character).ok_or(ZCodeShapeError { index, character })?;
        out.push(shape);
    }
    Ok(out)
}

/// Resolved element inside a ZCode sub-chain (either an atomic shape or a shape fused with `Tail`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZCodeChainItem {
    Shape(ZCodeShape),
    Tailed(PositionedWrittenUnit),
}

fn flush_chain<T>(chains: &mut Vec<Vec<T>>, current: &mut Vec<T>) {
    if !current.is_empty() {
        chains.push(std::mem::take(current));
    }
}

/// Partition a slice of `(cluster, ZCodeShape)` (excluding `Nirugu` controls, which are handled at
/// the token level in `shaper.rs`, or included as spine-preserving items in `zcode_word_to_utn57`)
/// into connected sub-chains, fusing `shape + Tail` and detaching Chachlag `Aa`.
pub(crate) fn split_zcode_shape_subchains(
    items: &[(usize, ZCodeShape)],
) -> Vec<Vec<(usize, ZCodeChainItem)>> {
    let mut chains: Vec<Vec<(usize, ZCodeChainItem)>> = Vec::new();
    let mut current: Vec<(usize, ZCodeChainItem)> = Vec::new();

    for &(cluster, shape) in items {
        if shape == ZCodeShape::Tail {
            if let Some((_, ZCodeChainItem::Shape(prev))) = current.last().copied() {
                if let Some(combined) = prev.combine_with_tail() {
                    let prev_cluster = current.last().unwrap().0;
                    *current.last_mut().unwrap() = (prev_cluster, ZCodeChainItem::Tailed(combined));
                    flush_chain(&mut chains, &mut current);
                    continue;
                }
            }
            // Stray `Tail` without a combinable predecessor: push and close chain.
            current.push((cluster, ZCodeChainItem::Shape(shape)));
            flush_chain(&mut chains, &mut current);
            continue;
        }

        if shape.is_only_init() {
            flush_chain(&mut chains, &mut current);
        }

        if shape == ZCodeShape::Aa {
            let can_join = matches!(
                current.last(),
                Some((_, ZCodeChainItem::Shape(prev))) if prev.joins_cursive_aa()
            );
            if !can_join {
                flush_chain(&mut chains, &mut current);
            }
        }

        current.push((cluster, ZCodeChainItem::Shape(shape)));

        if shape.is_only_fina() {
            flush_chain(&mut chains, &mut current);
        }
    }
    flush_chain(&mut chains, &mut current);
    chains
}

/// Compute the positional slot (`Isol`, `Init`, `Medi`, `Fina`) of element `index` in a sub-chain of length `count`.
const fn slot_position(index: usize, count: usize) -> Position {
    match (index, count) {
        (0, 1) => Position::Isol,
        (0, _) => Position::Init,
        _ if index + 1 == count => Position::Fina,
        _ => Position::Medi,
    }
}

/// Convert a ZCode (`Z52`) word (`U+1865..=U+18AA` sparse) directly into UTN #57
/// [`PositionedWrittenUnit`]s without any font binary or JSON profile.
///
/// 将 ZCode（`Z52`）词串直接转换为 UTN #57 [`PositionedWrittenUnit`] 序列：
/// 1. [`ZCodeShape::Tail`] (`U+1866`): fuses with a preceding `O` (`Ue:fina`), `I` (`I:fina`), or
///    open-stem consonant (`T/D/Ch/J/W/C/Z/Hr/Rh -> *:fina`) and flushes the sub-chain;
/// 2. [`ZCodeShape::is_only_init`]: flushes any preceding sub-chain before a strictly initial glyph;
/// 3. [`ZCodeShape::Aa`] (`'ᡨ'`, `U+1868`): joins onto any of the 26 open-spine shapes
///    ([`ZCodeShape::joins_cursive_aa`]) as cursive `Aa:fina`, otherwise detaches after any of the
///    26 `only_fina` / `bow` shapes ([`ZCodeShape::splits_before_aa`]) as Chachlag `Aa:isol`;
/// 4. [`ZCodeShape::is_only_fina`]: flushes the current sub-chain after a strictly final glyph;
/// 5. [`ZCodeShape::Nirugu`] (`U+186E`): emits `Nirugu` control while keeping adjacent spans joined.
pub fn zcode_word_to_utn57(word: &str) -> Result<Vec<PositionedWrittenUnit>, ZCodeShapeError> {
    let mut parsed: Vec<(usize, ZCodeShape)> = Vec::with_capacity(word.len());
    for (index, character) in word.chars().enumerate() {
        let shape = ZCodeShape::from_char(character).ok_or(ZCodeShapeError { index, character })?;
        parsed.push((index, shape));
    }

    // Split by Nirugu (`U+186E`) while remembering spine joining on both sides.
    let mut out = Vec::with_capacity(parsed.len());
    let mut idx = 0usize;
    while idx < parsed.len() {
        if parsed[idx].1 == ZCodeShape::Nirugu {
            out.push(PositionedWrittenUnit::new(
                WrittenUnit::Nirugu,
                UnitPosition::Control,
            ));
            idx += 1;
            continue;
        }
        let span_start = idx;
        while idx < parsed.len() && parsed[idx].1 != ZCodeShape::Nirugu {
            idx += 1;
        }
        let span_joined_left = span_start > 0 && parsed[span_start - 1].1 == ZCodeShape::Nirugu;
        let span_joined_right = idx < parsed.len() && parsed[idx].1 == ZCodeShape::Nirugu;

        let subchains = split_zcode_shape_subchains(&parsed[span_start..idx]);
        let num_chains = subchains.len();
        for (c_idx, chain) in subchains.into_iter().enumerate() {
            let m = chain.len();
            let chain_joined_left = c_idx == 0 && span_joined_left;
            let chain_joined_right = c_idx + 1 == num_chains && span_joined_right;
            for (i, (_, item)) in chain.into_iter().enumerate() {
                let pu = match item {
                    ZCodeChainItem::Tailed(u) => u,
                    ZCodeChainItem::Shape(shape) => {
                        let pos = if chain_joined_left || chain_joined_right {
                            let connects_left = (i > 0) || chain_joined_left;
                            let connects_right = (i + 1 < m) || chain_joined_right;
                            match (connects_left, connects_right) {
                                (false, false) => Position::Isol,
                                (false, true) => Position::Init,
                                (true, true) => Position::Medi,
                                (true, false) => Position::Fina,
                            }
                        } else {
                            slot_position(i, m)
                        };
                        shape.to_utn57(pos)
                    }
                };
                out.push(pu);
            }
        }
    }

    Ok(out)
}
