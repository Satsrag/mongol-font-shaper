//! Authoritative Menksoft PUA (`U+E234..=U+E34F`, 284 codepoints) preset table for `init-map`.
//!
//! 蒙科立私用区编码（`U+E234..=U+E34F`，共 284 个码位）标准四槽位字形单元、控制符与标点预置映射表：
//! - `U+E234..=U+E23D`: 10 Mongolian / Todo / Sibe / Manchu punctuation marks (`≡ U+1800..U+1809`);
//! - `U+E23E`: Structural `Nirugu` control (`≡ U+180A ᠊`);
//! - `U+E23F..=U+E243`: 4 ornamental swirl Birga variants + middle dot (`≡ U+00B7 ·`);
//! - `U+E244..=U+E24D`: 10 vertical Mongolian digits `0..9` (`≡ U+1810..U+1819 ᠐..᠙`);
//! - `U+E24E..=U+E261`: 20 vertical punctuation & symbol glyphs (`⁈`, `⁉`, `!`, `?`, `;`, brackets, dashes);
//! - `U+E262..=U+E263`: 2 Menksoft PUA space slots (`U+E262` narrow/reserved zero-ink space, `U+E263` full space);
//! - `U+E264..=U+E34F`: 236 Traditional Mongolian Hudum letter & multi-unit ligature glyphs (`U+1820..U+1842`).

use crate::profile::{PositionalForms, RuleKind};

/// Pre-populated rule payload for a single Menksoft PUA codepoint (`U+E234..=U+E34F`).
/// 单个蒙科立私用区码位（`U+E234..=U+E34F`）的预置映射规格。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenkPuaPreset {
    pub kind: RuleKind,
    pub forms: Option<PositionalForms>,
    pub control: &'static str,
    pub review: bool,
    pub note: &'static str,
}

impl MenkPuaPreset {
    fn units(forms: PositionalForms, review: bool, note: &'static str) -> Self {
        Self {
            kind: RuleKind::Units,
            forms: Some(forms),
            control: "",
            review,
            note,
        }
    }

    fn control(ctrl: &'static str, review: bool, note: &'static str) -> Self {
        Self {
            kind: RuleKind::Control,
            forms: None,
            control: ctrl,
            review,
            note,
        }
    }

    fn passthrough(review: bool, note: &'static str) -> Self {
        Self {
            kind: RuleKind::Passthrough,
            forms: None,
            control: "",
            review,
            note,
        }
    }
}

/// Look up the canonical Menksoft PUA preset for `cp` in `0xE234..=0xE34F`.
/// 查询蒙科立私用区标准码位 `0xE234..=0xE34F` 的预置规则（四槽位非空映射、控制符或标点透传）。
pub(crate) fn lookup_menk_pua_preset(cp: u32) -> Option<MenkPuaPreset> {
    let u = PositionalForms::uniform;
    let f = PositionalForms::new;

    let preset = match cp {
        // ====================================================================
        // 1. U+E234..=U+E263 (48 codepoints): Punctuation, Nirugu, Digits, Spaces
        // ====================================================================
        0xE234 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Birga (≡ U+1800 ᠀) / 蒙科立私用区书头符 Birga（对应 U+1800 ᠀）",
        ),
        0xE235 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Ellipsis (≡ U+1801 ᠁) / 蒙科立私用区四点省略号（对应 U+1801 ᠁）",
        ),
        0xE236 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Comma (≡ U+1802 ᠂) / 蒙科立私用区蒙古文逗号（对应 U+1802 ᠂）",
        ),
        0xE237 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Full Stop (≡ U+1803 ᠃) / 蒙科立私用区蒙古文句号（对应 U+1803 ᠃）",
        ),
        0xE238 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Colon (≡ U+1804 ᠄) / 蒙科立私用区蒙古文冒号（对应 U+1804 ᠄）",
        ),
        0xE239 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Four Dots (≡ U+1805 ᠅) / 蒙科立私用区四点章末符（对应 U+1805 ᠅）",
        ),
        0xE23A => MenkPuaPreset::passthrough(
            true,
            "Menk PUA Todo Soft Hyphen (≡ U+1806 ᠆; review if used as long Nirugu) / 蒙科立私用区托忒软连字符（对应 U+1806 ᠆；若语料借作长延音符可改为 Nirugu）",
        ),
        0xE23B => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Sibe Syllable Boundary Marker (≡ U+1807 ᠇) / 蒙科立私用区锡伯音节界标（对应 U+1807 ᠇）",
        ),
        0xE23C => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Manchu Comma (≡ U+1808 ᠈) / 蒙科立私用区满文逗号（对应 U+1808 ᠈）",
        ),
        0xE23D => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Manchu Full Stop (≡ U+1809 ᠉) / 蒙科立私用区满文句号（对应 U+1809 ᠉）",
        ),
        0xE23E => MenkPuaPreset::control(
            "Nirugu",
            false,
            "Menk PUA Nirugu spine extender (≡ U+180A ᠊) / 蒙科立私用区延音符 Nirugu（对应 U+180A ᠊）",
        ),
        0xE23F => MenkPuaPreset::passthrough(
            true,
            "Menk PUA Double-Swirl Ornamental Birga (passthrough) / 蒙科立私用区双涡纹书头符（非 Nirugu，原样透传）",
        ),
        0xE240 => MenkPuaPreset::passthrough(
            true,
            "Menk PUA Rotated Ornamental Birga (passthrough) / 蒙科立私用区横置书头符（原样透传）",
        ),
        0xE241 => MenkPuaPreset::passthrough(
            true,
            "Menk PUA Triple-Swirl Ornamental Birga (passthrough) / 蒙科立私用区三涡纹书头符（原样透传）",
        ),
        0xE242 => MenkPuaPreset::passthrough(
            true,
            "Menk PUA Quadruple-Swirl Ornamental Birga (passthrough) / 蒙科立私用区四涡纹书头符（原样透传）",
        ),
        0xE243 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Middle Dot (≡ U+00B7 ·) / 蒙科立私用区间隔中点（对应 U+00B7 ·）",
        ),
        0xE244 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Zero (≡ U+1810 ᠐) / 蒙科立私用区蒙古文数字 0（对应 U+1810 ᠐）",
        ),
        0xE245 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit One (≡ U+1811 ᠑) / 蒙科立私用区蒙古文数字 1（对应 U+1811 ᠑）",
        ),
        0xE246 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Two (≡ U+1812 ᠒) / 蒙科立私用区蒙古文数字 2（对应 U+1812 ᠒）",
        ),
        0xE247 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Three (≡ U+1813 ᠓) / 蒙科立私用区蒙古文数字 3（对应 U+1813 ᠓）",
        ),
        0xE248 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Four (≡ U+1814 ᠔) / 蒙科立私用区蒙古文数字 4（对应 U+1814 ᠔）",
        ),
        0xE249 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Five (≡ U+1815 ᠕) / 蒙科立私用区蒙古文数字 5（对应 U+1815 ᠕）",
        ),
        0xE24A => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Six (≡ U+1816 ᠖) / 蒙科立私用区蒙古文数字 6（对应 U+1816 ᠖）",
        ),
        0xE24B => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Seven (≡ U+1817 ᠗) / 蒙科立私用区蒙古文数字 7（对应 U+1817 ᠗）",
        ),
        0xE24C => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Eight (≡ U+1818 ᠘) / 蒙科立私用区蒙古文数字 8（对应 U+1818 ᠘）",
        ),
        0xE24D => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Mongolian Digit Nine (≡ U+1819 ᠙) / 蒙科立私用区蒙古文数字 9（对应 U+1819 ᠙）",
        ),
        0xE24E => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Question-Exclamation Mark (≡ U+2048 ⁈) / 蒙科立私用区疑问惊叹号（对应 U+2048 ⁈）",
        ),
        0xE24F => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Exclamation-Question Mark (≡ U+2049 ⁉) / 蒙科立私用区惊叹疑问号（对应 U+2049 ⁉）",
        ),
        0xE250 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Vertical Exclamation Mark (≡ !) / 蒙科立私用区竖排感叹号（对应 !）",
        ),
        0xE251 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Vertical Question Mark (≡ ?) / 蒙科立私用区竖排问号（对应 ?）",
        ),
        0xE252 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Vertical Semicolon (≡ ;) / 蒙科立私用区竖排分号（对应 ;）",
        ),
        0xE253 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Opening Parenthesis (≡ () / 蒙科立私用区竖排左圆括号",
        ),
        0xE254 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Closing Parenthesis (≡ )) / 蒙科立私用区竖排右圆括号",
        ),
        0xE255 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Opening Angle Bracket (≡ U+3008 〈) / 蒙科立私用区竖排左单书名号（对应 〈）",
        ),
        0xE256 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Closing Angle Bracket (≡ U+3009 〉) / 蒙科立私用区竖排右单书名号（对应 〉）",
        ),
        0xE257 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Opening Tortoise Shell Bracket (≡ U+3014 〔) / 蒙科立私用区竖排左六角括号（对应 〔）",
        ),
        0xE258 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Closing Tortoise Shell Bracket (≡ U+3015 〕) / 蒙科立私用区竖排右六角括号（对应 〕）",
        ),
        0xE259 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Opening Double Angle Bracket (≡ U+300A 《) / 蒙科立私用区竖排左双书名号（对应 《）",
        ),
        0xE25A => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Closing Double Angle Bracket (≡ U+300B 》) / 蒙科立私用区竖排右双书名号（对应 》）",
        ),
        0xE25B => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Opening White Corner Bracket (≡ U+300E 『) / 蒙科立私用区竖排左空心引号（对应 『）",
        ),
        0xE25C => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Closing White Corner Bracket (≡ U+300F 』) / 蒙科立私用区竖排右空心引号（对应 』）",
        ),
        0xE25D => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Vertical Comma / Ideographic Comma (≡ , / 、) / 蒙科立私用区竖排顿号/逗号",
        ),
        0xE25E => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Multiplication / Cross Sign (≡ U+00D7 ×) / 蒙科立私用区乘号/叉号（对应 U+00D7 ×）",
        ),
        0xE25F => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Reference Mark (≡ U+203B ※) / 蒙科立私用区参考星标（对应 U+203B ※）",
        ),
        0xE260 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Short Vertical Dash (≡ -) / 蒙科立私用区竖排短破折号/连字符",
        ),
        0xE261 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Long Vertical Dash (≡ — / |) / 蒙科立私用区竖排长破折号",
        ),
        0xE262 => MenkPuaPreset::passthrough(
            true,
            "Menk PUA Zero-Ink / Narrow Space Slot (passthrough break; switch to control=Mvs if used as NNBSP) / 蒙科立私用区零宽/窄空格槽位（默认透传断词；若语料用作窄不换行空格可改为 control=Mvs）",
        ),
        0xE263 => MenkPuaPreset::passthrough(
            false,
            "Menk PUA Full Space (≡ U+0020) / 蒙科立私用区空格（对应 U+0020）",
        ),

        // ====================================================================
        // 2. U+E264..=U+E34F (236 codepoints): Hudum Letters & Multi-Unit Shapes
        // ====================================================================

        // --- 'a' (U+1820, U+E264..=U+E26F) ---
        0xE264 => MenkPuaPreset::units(
            u("A:init A:fina"),
            false,
            "Menk 'a' standalone (A:init + A:fina) / 蒙科立独立单字 a（冠 + 右收尾）",
        ),
        0xE265 => MenkPuaPreset::units(
            u("A:init Aa:fina"),
            false,
            "Menk 'a' standalone short tail (A:init + Aa:fina) / 蒙科立独立短尾 a（冠 + 左撇尾）",
        ),
        0xE266 => MenkPuaPreset::units(
            u("A:init A:medi"),
            false,
            "Menk 'a' initial double-tooth (A:init + A:medi) / 蒙科立词首双齿 a",
        ),
        0xE267 => MenkPuaPreset::units(
            u("A:init"),
            false,
            "Menk 'a' initial single crown before diphthong (A:init) / 蒙科立词首单冠 a（接双元音）",
        ),
        0xE268 => MenkPuaPreset::units(
            u("A:fina"),
            false,
            "Menk 'a' final right-sweeping tail (A:fina) / 蒙科立词尾右收笔 a",
        ),
        0xE269 => MenkPuaPreset::units(
            f("Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina"),
            true,
            "Menk 'a' connected left-sweeping tail (lsb=0; joins A/I/O as Aa:fina, else detaches as Chachlag Aa:isol) / 蒙科立连写左撇尾 a（lsb=0；接 A/I/O 连写为 Aa:fina，否则分写为 Aa:isol）",
        ),
        0xE26A => MenkPuaPreset::units(
            f("Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina"),
            true,
            "Menk 'a' detached Chachlag tail (built-in MVS gap lsb=206 -> Aa:isol) / 蒙科立分离式隔音词尾 Chachlag a（内置 MVS 间距 lsb=206 -> Aa:isol）",
        ),
        0xE26B => MenkPuaPreset::units(
            u("A:medi Aa:fina"),
            false,
            "Menk 'a' post-bow final tooth + left tail (A:medi + Aa:fina, e.g. ba/qa/ga) / 蒙科立弯弓辅音后词尾 a（齿 + 左撇尾）",
        ),
        0xE26C => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'a' medial tooth (A:medi) / 蒙科立词中单齿 a",
        ),
        0xE26D => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'a' post-bow medial tooth (A:medi) / 蒙科立弯弓辅音后词中单齿 a",
        ),
        0xE26E => MenkPuaPreset::units(
            u("A:medi A:medi"),
            false,
            "Menk 'a' medial double-tooth (A:medi + A:medi) / 蒙科立词中双齿 a",
        ),
        0xE26F => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'a' medial tooth variant (A:medi) / 蒙科立词中单齿 a 变体",
        ),

        // --- 'e' (U+1821, U+E270..=U+E278) ---
        0xE270 => MenkPuaPreset::units(
            u("A:init Aa:fina"),
            false,
            "Menk 'e' standalone (A:init + Aa:fina) / 蒙科立独立单字 e（冠 + 左撇尾）",
        ),
        0xE271 => MenkPuaPreset::units(
            u("A:init"),
            false,
            "Menk 'e' initial single crown (A:init) / 蒙科立词首单冠 e",
        ),
        0xE272 => MenkPuaPreset::units(
            u("A:init A:medi"),
            false,
            "Menk 'e' initial double-tooth (A:init + A:medi) / 蒙科立词首双齿 e",
        ),
        0xE273 => MenkPuaPreset::units(
            u("A:fina"),
            false,
            "Menk 'e' final right-sweeping tail (A:fina) / 蒙科立词尾右收笔 e",
        ),
        0xE274 => MenkPuaPreset::units(
            f("Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina"),
            true,
            "Menk 'e' detached Chachlag tail (built-in MVS gap lsb=206 -> Aa:isol) / 蒙科立分离式隔音词尾 Chachlag e（内置 MVS 间距 lsb=206 -> Aa:isol）",
        ),
        0xE275 => MenkPuaPreset::units(
            u("A:medi Aa:fina"),
            false,
            "Menk 'e' post-bow final tooth + left tail (A:medi + Aa:fina, e.g. be/ke/ge) / 蒙科立弯弓辅音后词尾 e（齿 + 左撇尾）",
        ),
        0xE276 => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'e' medial tooth (A:medi) / 蒙科立词中单齿 e",
        ),
        0xE277 => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'e' post-bow medial tooth (A:medi) / 蒙科立弯弓辅音后词中单齿 e",
        ),
        0xE278 => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'e' medial tooth variant (A:medi) / 蒙科立词中单齿 e 变体",
        ),

        // --- 'i' (U+1822, U+E279..=U+E282) ---
        0xE279 => MenkPuaPreset::units(
            f("A:init I:fina", "A:init G:medi", "A:init G:medi", "A:init I:fina"),
            true,
            "Menk 'i' standalone crown + bow (A:init + I:fina / G:medi) / 蒙科立独立单字 i（冠 + 弓尾）",
        ),
        0xE27A => MenkPuaPreset::units(
            u("A:init I:medi"),
            false,
            "Menk 'i' initial crown + shin (A:init + I:medi) / 蒙科立词首 i（冠 + 长胫）",
        ),
        0xE27B => MenkPuaPreset::units(
            f("I:isol", "I:isol", "I:fina", "I:fina"),
            true,
            "Menk 'i' final bow tail (I:isol / I:fina; closed bow variant of G) / 蒙科立词尾弓形 i（I:fina，闭合弓尾）",
        ),
        0xE27C => MenkPuaPreset::units(
            f("I:isol", "I:isol", "I:fina", "I:fina"),
            false,
            "Menk 'i' crownless final sweeping tail (I:isol / I:fina) / 蒙科立无冠词尾长尾 i（如格助词 -i）",
        ),
        0xE27D => MenkPuaPreset::units(
            u("A:medi I:medi"),
            false,
            "Menk 'i' medial tooth + shin (A:medi + I:medi) / 蒙科立词中齿+长胫 i",
        ),
        0xE27E => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            false,
            "Menk 'i' crownless shin (I:init / I:medi) / 蒙科立无冠长胫 i",
        ),
        0xE27F => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            false,
            "Menk 'i' post-bow medial shin (I:init / I:medi) / 蒙科立弯弓辅音后词中长胫 i",
        ),
        0xE280 => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            false,
            "Menk 'i' medial shin variant (I:init / I:medi) / 蒙科立词中长胫 i 变体",
        ),
        0xE281 => MenkPuaPreset::units(
            f("I:init I:medi", "I:init I:medi", "I:medi I:medi", "I:medi I:medi"),
            false,
            "Menk 'i' post-vowel double-shin diphthong (I + I) / 蒙科立元音后双长胫双元音 i",
        ),
        0xE282 => MenkPuaPreset::units(
            f("I:isol", "I:isol", "I:fina", "I:fina"),
            true,
            "Menk 'i' isolated/final bow variant (I:isol / I:fina) / 蒙科立独立/词尾弓形 i 变体",
        ),

        // --- 'o' (U+1823, U+E283..=U+E28A) ---
        0xE283 => MenkPuaPreset::units(
            f("A:init O:fina", "A:init O:medi", "A:init O:medi", "A:init O:fina"),
            true,
            "Menk 'o' standalone crown + belly (A:init + O:fina / O:medi) / 蒙科立独立单字 o（冠 + 圆肚）",
        ),
        0xE284 => MenkPuaPreset::units(
            f("A:init O:fina", "A:init O:medi", "A:init O:medi", "A:init O:fina"),
            false,
            "Menk 'o' initial crown + belly (A:init + O:medi) / 蒙科立词首 o（冠 + 圆肚）",
        ),
        0xE285 => MenkPuaPreset::units(
            f("U:isol", "U:isol", "U:fina", "U:fina"),
            true,
            "Menk 'o' crownless final round belly (U:isol / U:fina) / 蒙科立词尾大肚收笔 o（U:fina）",
        ),
        0xE286 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'o' final small round belly without bottom stem (O:fina, e.g. kino) / 蒙科立词尾小圆肚 o（O:fina，无底干）",
        ),
        0xE287 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'o' post-bow final small round belly (O:fina, tucked inside B/P/H/G/F/K) / 蒙科立弯弓辅音内嵌词尾小圆肚 o（O:fina）",
        ),
        0xE288 => MenkPuaPreset::units(
            f("A:medi O:fina", "A:medi O:medi", "A:medi O:medi", "A:medi O:fina"),
            false,
            "Menk 'o' medial tooth + belly (A:medi + O:medi) / 蒙科立词中齿+圆肚 o",
        ),
        0xE289 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'o' crownless open-bottom medial belly (O:init / O:medi) / 蒙科立无冠敞底词中圆肚 o",
        ),
        0xE28A => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'o' post-bow open-bottom medial belly (O:init / O:medi) / 蒙科立弯弓辅音内嵌敞底词中 o",
        ),

        // --- 'u' (U+1824, U+E28B..=U+E292) ---
        0xE28B => MenkPuaPreset::units(
            f("A:init O:fina", "A:init O:medi", "A:init O:medi", "A:init O:fina"),
            true,
            "Menk 'u' standalone crown + belly (A:init + O:fina / O:medi) / 蒙科立独立单字 u（冠 + 圆肚）",
        ),
        0xE28C => MenkPuaPreset::units(
            f("A:init O:fina", "A:init O:medi", "A:init O:medi", "A:init O:fina"),
            false,
            "Menk 'u' initial crown + belly (A:init + O:medi) / 蒙科立词首 u（冠 + 圆肚）",
        ),
        0xE28D => MenkPuaPreset::units(
            f("U:isol", "U:isol", "U:fina", "U:fina"),
            true,
            "Menk 'u' crownless final round belly (U:isol / U:fina) / 蒙科立无冠词尾大肚 u（U:fina）",
        ),
        0xE28E => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'u' final small round belly without bottom stem (O:fina) / 蒙科立词尾小圆肚 u（O:fina，无底干）",
        ),
        0xE28F => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'u' post-bow final small round belly (O:fina) / 蒙科立弯弓辅音内嵌词尾小圆肚 u（O:fina）",
        ),
        0xE290 => MenkPuaPreset::units(
            f("A:medi O:fina", "A:medi O:medi", "A:medi O:medi", "A:medi O:fina"),
            false,
            "Menk 'u' medial tooth + belly (A:medi + O:medi) / 蒙科立词中齿+圆肚 u",
        ),
        0xE291 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'u' crownless open-bottom medial/suffix belly (O:init / O:medi, e.g. -un) / 蒙科立无冠敞底圆肚 u（如格助词  ᠤᠨ 与词中 u）",
        ),
        0xE292 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'u' post-bow open-bottom medial belly (O:init / O:medi) / 蒙科立弯弓辅音内嵌敞底词中 u",
        ),

        // --- 'ɵ' / 'oe' (U+1825, U+E293..=U+E29F) ---
        0xE293 => MenkPuaPreset::units(
            u("A:init Ue:fina"),
            false,
            "Menk 'ɵ' standalone crown + tailed belly (A:init + Ue:fina) / 蒙科立独立长尾单字 ɵ",
        ),
        0xE294 => MenkPuaPreset::units(
            f("A:init U:fina", "A:init B:medi", "A:init B:medi", "A:init U:fina"),
            true,
            "Menk 'ɵ' standalone crown + round belly (A:init + U:fina) / 蒙科立独立大肚单字 ɵ",
        ),
        0xE295 => MenkPuaPreset::units(
            u("A:init O:medi I:medi"),
            false,
            "Menk 'ɵ' initial crown + belly + shin (A:init + O:medi + I:medi) / 蒙科立词首 ɵ（冠+肚+长胫）",
        ),
        0xE296 => MenkPuaPreset::units(
            f("U:isol", "U:isol", "U:fina", "U:fina"),
            true,
            "Menk 'ɵ' crownless final round belly (U:isol / U:fina) / 蒙科立词尾大肚 ɵ（U:fina）",
        ),
        0xE297 => MenkPuaPreset::units(
            u("Ue:fina"),
            false,
            "Menk 'ɵ' final tailed belly (Ue:fina) / 蒙科立词尾带尾圆肚 ɵ（Ue:fina）",
        ),
        0xE298 => MenkPuaPreset::units(
            u("Ue:fina"),
            true,
            "Menk 'ɵ' post-bow final tailed belly (Ue:fina) / 蒙科立弯弓辅音内嵌词尾带尾 ɵ（Ue:fina）",
        ),
        0xE299 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'ɵ' final small round belly (O:fina) / 蒙科立词尾小圆肚 ɵ（O:fina）",
        ),
        0xE29A => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'ɵ' post-bow final small round belly (O:fina) / 蒙科立弯弓辅音内嵌词尾小圆肚 ɵ（O:fina）",
        ),
        0xE29B => MenkPuaPreset::units(
            u("A:medi O:medi I:medi"),
            false,
            "Menk 'ɵ' medial tooth + belly + shin (A:medi + O:medi + I:medi) / 蒙科立词中齿+肚+长胫 ɵ",
        ),
        0xE29C => MenkPuaPreset::units(
            f("O:init I:medi", "O:init I:medi", "O:medi I:medi", "O:medi I:medi"),
            false,
            "Menk 'ɵ' first-syllable medial belly + shin (O + I) / 蒙科立第一音节词中圆肚+长胫 ɵ",
        ),
        0xE29D => MenkPuaPreset::units(
            f("O:init I:medi", "O:init I:medi", "O:medi I:medi", "O:medi I:medi"),
            false,
            "Menk 'ɵ' post-bow first-syllable medial belly + shin (O + I) / 蒙科立弯弓辅音后第一音节词中 ɵ",
        ),
        0xE29E => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'ɵ' non-first-syllable open-bottom medial belly (O:init / O:medi) / 蒙科立后续音节敞底词中 ɵ",
        ),
        0xE29F => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'ɵ' post-bow open-bottom medial belly (O:init / O:medi) / 蒙科立弯弓辅音后敞底词中 ɵ",
        ),

        // --- 'ʉ' / 'ue' (U+1826, U+E2A0..=U+E2AC) ---
        0xE2A0 => MenkPuaPreset::units(
            u("A:init Ue:fina"),
            false,
            "Menk 'ʉ' standalone crown + tailed belly (A:init + Ue:fina) / 蒙科立独立长尾单字 ʉ",
        ),
        0xE2A1 => MenkPuaPreset::units(
            f("A:init U:fina", "A:init B:medi", "A:init B:medi", "A:init U:fina"),
            true,
            "Menk 'ʉ' standalone crown + round belly (A:init + U:fina) / 蒙科立独立大肚单字 ʉ",
        ),
        0xE2A2 => MenkPuaPreset::units(
            u("A:init O:medi I:medi"),
            false,
            "Menk 'ʉ' initial crown + belly + shin (A:init + O:medi + I:medi) / 蒙科立词首 ʉ（冠+肚+长胫）",
        ),
        0xE2A3 => MenkPuaPreset::units(
            f("U:isol", "U:isol", "U:fina", "U:fina"),
            true,
            "Menk 'ʉ' crownless final round belly (U:isol / U:fina) / 蒙科立无冠词尾大肚 ʉ（U:fina）",
        ),
        0xE2A4 => MenkPuaPreset::units(
            u("Ue:fina"),
            false,
            "Menk 'ʉ' final tailed belly (Ue:fina) / 蒙科立词尾带尾圆肚 ʉ（Ue:fina）",
        ),
        0xE2A5 => MenkPuaPreset::units(
            u("Ue:fina"),
            true,
            "Menk 'ʉ' post-bow final tailed belly (Ue:fina) / 蒙科立弯弓辅音内嵌词尾带尾 ʉ（Ue:fina）",
        ),
        0xE2A6 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'ʉ' final small round belly (O:fina) / 蒙科立词尾小圆肚 ʉ（O:fina）",
        ),
        0xE2A7 => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:fina"),
            true,
            "Menk 'ʉ' post-bow small round belly (shared between O:medi and O:fina, e.g. dʉ) / 蒙科立弯弓辅音内嵌小圆肚 ʉ（词尾 O:fina 与词中 O:medi 通用）",
        ),
        0xE2A8 => MenkPuaPreset::units(
            u("A:medi O:medi I:medi"),
            false,
            "Menk 'ʉ' medial tooth + belly + shin (A:medi + O:medi + I:medi) / 蒙科立词中齿+肚+长胫 ʉ",
        ),
        0xE2A9 => MenkPuaPreset::units(
            f("O:init I:medi", "O:init I:medi", "O:medi I:medi", "O:medi I:medi"),
            false,
            "Menk 'ʉ' first-syllable medial/suffix belly + shin (O + I, e.g. -ʉn) / 蒙科立第一音节或格助词圆肚+长胫 ʉ",
        ),
        0xE2AA => MenkPuaPreset::units(
            f("O:init I:medi", "O:init I:medi", "O:medi I:medi", "O:medi I:medi"),
            false,
            "Menk 'ʉ' post-bow first-syllable medial belly + shin (O + I) / 蒙科立弯弓辅音后第一音节词中 ʉ",
        ),
        0xE2AB => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'ʉ' non-first-syllable open-bottom medial belly (O:init / O:medi) / 蒙科立后续音节敞底词中 ʉ",
        ),
        0xE2AC => MenkPuaPreset::units(
            f("O:init", "O:init", "O:medi", "O:medi"),
            false,
            "Menk 'ʉ' post-bow open-bottom medial belly (O:init / O:medi) / 蒙科立弯弓辅音后敞底词中 ʉ",
        ),

        // --- 'ë' / 'ee' (U+1827, U+E2AD..=U+E2B0) ---
        0xE2AD => MenkPuaPreset::units(
            u("A:init W:fina"),
            false,
            "Menk 'ë' standalone crown + tailed hook (A:init + W:fina) / 蒙科立独立单字 ë（ᠧ）",
        ),
        0xE2AE => MenkPuaPreset::units(
            f("A:init W:fina", "A:init W:medi", "A:init W:medi", "A:init W:fina"),
            false,
            "Menk 'ë' initial crown + hook (A:init + W:medi) / 蒙科立词首 ë（ᠧ）",
        ),
        0xE2AF => MenkPuaPreset::units(
            u("W:fina"),
            false,
            "Menk 'ë' final tailed hook (W:fina) / 蒙科立词尾长尾 ë（W:fina）",
        ),
        0xE2B0 => MenkPuaPreset::units(
            f("W:init", "W:init", "W:medi", "W:fina"),
            false,
            "Menk 'ë' medial hook (W:init / W:medi) / 蒙科立词中 ë（ᠧ）",
        ),

        // --- 'n' & 'ŋ' (U+1828 & U+1829, U+E2B1..=U+E2C0) ---
        0xE2B1 => MenkPuaPreset::units(
            u("N:init"),
            false,
            "Menk 'n' initial dotted crown (N:init) / 蒙科立词首带点 n",
        ),
        0xE2B2 => MenkPuaPreset::units(
            u("A:init"),
            false,
            "Menk 'n' initial dotless crown (A:init) / 蒙科立词首无点 n",
        ),
        0xE2B3 => MenkPuaPreset::units(
            u("N:init"),
            false,
            "Menk 'n' initial dotted crown variant (N:init) / 蒙科立词首带点 n 变体",
        ),
        0xE2B4 => MenkPuaPreset::units(
            u("A:init"),
            false,
            "Menk 'n' initial dotless crown variant (A:init) / 蒙科立词首无点 n 变体",
        ),
        0xE2B5 => MenkPuaPreset::units(
            u("A:fina"),
            false,
            "Menk 'n' final dotless right-sweeping tail (A:fina) / 蒙科立词尾无点右收笔 n（A:fina）",
        ),
        0xE2B6 => MenkPuaPreset::units(
            u("N:fina"),
            true,
            "Menk 'n' dotted pre-Chachlag final tail (N:fina, e.g. bain-a / an-a) / 蒙科立隔音尾前带点词尾 n（N:fina）",
        ),
        0xE2B7 => MenkPuaPreset::units(
            u("N:medi"),
            false,
            "Menk 'n' medial dotted tooth before vowel (N:medi) / 蒙科立元音前词中带点 n",
        ),
        0xE2B8 => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'n' medial dotless tooth before consonant (A:medi) / 蒙科立辅音前词中无点 n",
        ),
        0xE2B9 => MenkPuaPreset::units(
            u("N:medi"),
            false,
            "Menk 'n' post-bow medial dotted tooth (N:medi) / 蒙科立弯弓辅音后词中带点 n",
        ),
        0xE2BA => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'n' post-bow medial dotless tooth (A:medi) / 蒙科立弯弓辅音后词中无点 n",
        ),
        0xE2BB => MenkPuaPreset::units(
            u("A:medi G:fina"),
            false,
            "Menk 'ŋ' final ligature (A:medi + G:fina) / 蒙科立词尾昂音 ŋ（ᠩ）",
        ),
        0xE2BC => MenkPuaPreset::units(
            f("A:medi I:fina", "A:medi G:medi", "A:medi G:medi", "A:medi I:fina"),
            false,
            "Menk 'ŋ' medial tooth + bow before velar (A:medi + G:medi, e.g. monggol) / 蒙科立词中昂音 ŋ（如 monggol）",
        ),
        0xE2BD => MenkPuaPreset::units(
            f("A:medi I:fina", "A:medi G:medi", "A:medi G:medi", "A:medi I:fina"),
            false,
            "Menk 'ŋ' medial tooth + bow variant (A:medi + G:medi) / 蒙科立词中昂音 ŋ 变体",
        ),
        0xE2BE => MenkPuaPreset::units(
            f("A:medi I:fina", "A:medi G:medi", "A:medi G:medi", "A:medi I:fina"),
            false,
            "Menk 'ŋ' post-bow medial tooth + bow (A:medi + G:medi) / 蒙科立弯弓辅音后词中昂音 ŋ",
        ),
        0xE2BF => MenkPuaPreset::units(
            u("N:medi"),
            false,
            "Menk 'n' medial dotted tooth variant (N:medi) / 蒙科立词中带点 n 变体",
        ),
        0xE2C0 => MenkPuaPreset::units(
            u("A:medi"),
            false,
            "Menk 'n' medial dotless tooth variant (A:medi) / 蒙科立词中无点 n 变体",
        ),

        // --- 'b' (U+182A, U+E2C1..=U+E2C7) ---
        0xE2C1 => MenkPuaPreset::units(
            f("B:init", "B:init", "B:medi", "B:medi"),
            false,
            "Menk 'b' initial bow before a/e/i (B:init / B:medi) / 蒙科立词首弯弓 b（接 a/e/i）",
        ),
        0xE2C2 => MenkPuaPreset::units(
            f("B:init", "B:init", "B:medi", "B:medi"),
            false,
            "Menk 'b' initial wide bow before o/u/ɵ/ʉ (B:init / B:medi) / 蒙科立词首宽弓 b（内嵌圆唇元音 o/u/ɵ/ʉ）",
        ),
        0xE2C3 => MenkPuaPreset::units(
            u("B:fina"),
            false,
            "Menk 'b' final closed bow (B:fina) / 蒙科立词尾收笔 b（B:fina）",
        ),
        0xE2C4 => MenkPuaPreset::units(
            u("B2:fina"),
            true,
            "Menk 'b' archaic/alternate final ligature (B2:fina ≡ O + Aa) / 蒙科立词尾异体 b 合字（B2:fina ≡ O + Aa）",
        ),
        0xE2C5 => MenkPuaPreset::units(
            f("B:init", "B:init", "B:medi", "B:medi"),
            false,
            "Menk 'b' medial bow before a/e/i (B:init / B:medi) / 蒙科立词中弯弓 b（接 a/e/i）",
        ),
        0xE2C6 => MenkPuaPreset::units(
            f("B:init", "B:init", "B:medi", "B:medi"),
            false,
            "Menk 'b' medial wide bow before o/u/ɵ/ʉ (B:init / B:medi) / 蒙科立词中宽弓 b（内嵌 o/u/ɵ/ʉ）",
        ),
        0xE2C7 => MenkPuaPreset::units(
            f("B:init", "B:init", "B:medi", "B:medi"),
            false,
            "Menk 'b' medial bow before consonant (B:init / B:medi) / 蒙科立辅音前词中弯弓 b",
        ),

        // --- 'p' (U+182B, U+E2C8..=U+E2CD) ---
        0xE2C8 => MenkPuaPreset::units(
            f("P:init", "P:init", "P:medi", "P:medi"),
            false,
            "Menk 'p' initial hooked bow before a/e/i (P:init / P:medi) / 蒙科立词首弯耳弓 p（接 a/e/i）",
        ),
        0xE2C9 => MenkPuaPreset::units(
            f("P:init", "P:init", "P:medi", "P:medi"),
            false,
            "Menk 'p' initial wide hooked bow before o/u/ɵ/ʉ (P:init / P:medi) / 蒙科立词首宽弓 p（内嵌 o/u/ɵ/ʉ）",
        ),
        0xE2CA => MenkPuaPreset::units(
            u("P:fina"),
            false,
            "Menk 'p' final closed hooked bow (P:fina) / 蒙科立词尾收笔 p（P:fina）",
        ),
        0xE2CB => MenkPuaPreset::units(
            f("P:init", "P:init", "P:medi", "P:medi"),
            false,
            "Menk 'p' medial hooked bow before a/e/i (P:init / P:medi) / 蒙科立词中弯耳弓 p（接 a/e/i）",
        ),
        0xE2CC => MenkPuaPreset::units(
            f("P:init", "P:init", "P:medi", "P:medi"),
            false,
            "Menk 'p' medial wide hooked bow before o/u/ɵ/ʉ (P:init / P:medi) / 蒙科立词中宽弓 p（内嵌 o/u/ɵ/ʉ）",
        ),
        0xE2CD => MenkPuaPreset::units(
            f("P:init", "P:init", "P:medi", "P:medi"),
            false,
            "Menk 'p' medial hooked bow before consonant (P:init / P:medi) / 蒙科立辅音前词中弯耳弓 p",
        ),

        // --- 'h' / 'q' (U+182C, U+E2CE..=U+E2E0) ---
        0xE2CE => MenkPuaPreset::units(
            u("H:init"),
            false,
            "Menk 'h' masculine initial dotless head (H:init) / 蒙科立阳性词首无点 h（ᠬ）",
        ),
        0xE2CF => MenkPuaPreset::units(
            u("Hx:init"),
            false,
            "Menk 'h' masculine initial double-dotted head (Hx:init) / 蒙科立阳性词首双点 h",
        ),
        0xE2D0 => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'h' feminine initial bow before e/i (G:init / G:medi) / 蒙科立阴性词首弯弓 h（接 e/i）",
        ),
        0xE2D1 => MenkPuaPreset::units(
            f("Gx:init", "Gx:init", "Gx:medi", "Gx:medi"),
            true,
            "Menk 'h' feminine initial double-dotted bow before e/i (Gx:init / Gx:medi; rare Galik variant) / 蒙科立阴性词首双点弯弓 h（Gx，罕用扩展变体）",
        ),
        0xE2D2 => MenkPuaPreset::units(
            u("H:init"),
            false,
            "Menk 'h' masculine initial dotless head before o/u (H:init) / 蒙科立阳性词首无点 h（接 o/u）",
        ),
        0xE2D3 => MenkPuaPreset::units(
            u("Hx:init"),
            false,
            "Menk 'h' masculine initial double-dotted head before o/u (Hx:init) / 蒙科立阳性词首双点 h（接 o/u）",
        ),
        0xE2D4 => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'h' feminine initial wide bow before ɵ/ʉ (G:init / G:medi) / 蒙科立阴性词首宽弓 h（内嵌 ɵ/ʉ）",
        ),
        0xE2D5 => MenkPuaPreset::units(
            f("Gx:init", "Gx:init", "Gx:medi", "Gx:medi"),
            true,
            "Menk 'h' feminine initial double-dotted wide bow before ɵ/ʉ (Gx:init / Gx:medi; rare) / 蒙科立阴性词首双点宽弓 h（Gx，罕用）",
        ),
        0xE2D6 => MenkPuaPreset::units(
            u("H:fina"),
            false,
            "Menk 'h' masculine final / pre-Chachlag tail (H:fina, e.g. aq-a) / 蒙科立阳性词尾或隔音尾前 h（H:fina）",
        ),
        0xE2D7 => MenkPuaPreset::units(
            u("Hx:fina"),
            false,
            "Menk 'h' masculine double-dotted final / pre-Chachlag tail (Hx:fina) / 蒙科立阳性双点词尾 h（Hx:fina）",
        ),
        0xE2D8 => MenkPuaPreset::units(
            u("H:medi"),
            false,
            "Menk 'h' masculine medial dotless double-tooth (H:medi ≡ A + A) / 蒙科立阳性词中无点双齿 h（H:medi）",
        ),
        0xE2D9 => MenkPuaPreset::units(
            u("Hx:medi"),
            false,
            "Menk 'h' masculine medial double-dotted double-tooth (Hx:medi ≡ N + N) / 蒙科立阳性词中双点双齿 h（Hx:medi）",
        ),
        0xE2DA => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'h' feminine medial bow before e/i (G:init / G:medi) / 蒙科立阴性词中弯弓 h（接 e/i）",
        ),
        0xE2DB => MenkPuaPreset::units(
            f("Gx:init", "Gx:init", "Gx:medi", "Gx:medi"),
            true,
            "Menk 'h' feminine medial double-dotted bow before e/i (Gx:init / Gx:medi; rare) / 蒙科立阴性词中双点弯弓 h（Gx，罕用）",
        ),
        0xE2DC => MenkPuaPreset::units(
            u("H:medi"),
            false,
            "Menk 'h' masculine medial dotless double-tooth before consonant (H:medi) / 蒙科立阳性辅音前词中双齿 h（H:medi）",
        ),
        0xE2DD => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'h' feminine medial wide bow before ɵ/ʉ (G:init / G:medi) / 蒙科立阴性词中宽弓 h（内嵌 ɵ/ʉ）",
        ),
        0xE2DE => MenkPuaPreset::units(
            f("Gx:init", "Gx:init", "Gx:medi", "Gx:medi"),
            true,
            "Menk 'h' feminine medial double-dotted wide bow before ɵ/ʉ (Gx:init / Gx:medi; rare) / 蒙科立阴性词中双点宽弓 h（Gx，罕用）",
        ),
        0xE2DF => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'h' feminine medial bow before consonant (G:init / G:medi) / 蒙科立阴性辅音前词中弯弓 h",
        ),
        0xE2E0 => MenkPuaPreset::units(
            f("Gx:init", "Gx:init", "Gx:medi", "Gx:medi"),
            true,
            "Menk 'h' feminine medial double-dotted bow before consonant (Gx:init / Gx:medi; rare) / 蒙科立阴性辅音前双点弯弓 h（Gx，罕用）",
        ),

        // --- 'g' (U+182D, U+E2E1..=U+E2F0) ---
        0xE2E1 => MenkPuaPreset::units(
            u("Hx:init"),
            false,
            "Menk 'g' masculine initial double-dotted head before a (Hx:init) / 蒙科立阳性词首双点 g（接 a）",
        ),
        0xE2E2 => MenkPuaPreset::units(
            u("H:init"),
            false,
            "Menk 'g' masculine initial dotless head variant (H:init) / 蒙科立阳性词首无点 g 变体",
        ),
        0xE2E3 => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'g' feminine initial bow before e/i (G:init / G:medi) / 蒙科立阴性词首弯弓 g（接 e/i）",
        ),
        0xE2E4 => MenkPuaPreset::units(
            u("Hx:init"),
            false,
            "Menk 'g' masculine initial double-dotted head before o/u (Hx:init) / 蒙科立阳性词首双点 g（接 o/u）",
        ),
        0xE2E5 => MenkPuaPreset::units(
            u("H:init"),
            false,
            "Menk 'g' masculine initial dotless head before o/u (H:init) / 蒙科立阳性词首无点 g 变体（接 o/u）",
        ),
        0xE2E6 => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'g' feminine initial wide bow before ɵ/ʉ (G:init / G:medi) / 蒙科立阴性词首宽弓 g（内嵌 ɵ/ʉ）",
        ),
        0xE2E7 => MenkPuaPreset::units(
            u("H:fina"),
            false,
            "Menk 'g' masculine final tail (H:fina) / 蒙科立阳性词尾无点 g（H:fina）",
        ),
        0xE2E8 => MenkPuaPreset::units(
            u("G:fina"),
            true,
            "Menk 'g' feminine final bow + tail ligature (G:fina ≡ I + Aa, e.g. bicig) / 蒙科立阴性词尾 g 合字（G:fina，如 bicig）",
        ),
        0xE2E9 => MenkPuaPreset::units(
            u("Hx:fina"),
            false,
            "Menk 'g' masculine pre-Chachlag double-dotted final tail (Hx:fina, e.g. aug-a) / 蒙科立阳性隔音尾前双点词尾 g（Hx:fina）",
        ),
        0xE2EA => MenkPuaPreset::units(
            u("Hx:medi"),
            false,
            "Menk 'g' masculine medial double-dotted double-tooth before vowel (Hx:medi ≡ N + N) / 蒙科立阳性元音前词中双点 g（Hx:medi）",
        ),
        0xE2EB => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'g' feminine medial bow before e/i (G:init / G:medi) / 蒙科立阴性词中弯弓 g（接 e/i）",
        ),
        0xE2EC => MenkPuaPreset::units(
            u("Hx:medi"),
            false,
            "Menk 'g' masculine post-bow medial double-dotted double-tooth (Hx:medi) / 蒙科立弯弓后阳性词中双点 g（Hx:medi）",
        ),
        0xE2ED => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'g' feminine medial wide bow before ɵ/ʉ (G:init / G:medi) / 蒙科立阴性词中宽弓 g（内嵌 ɵ/ʉ）",
        ),
        0xE2EE => MenkPuaPreset::units(
            u("H:medi"),
            false,
            "Menk 'g' masculine medial dotless pre-consonantal double-tooth (H:medi ≡ A + A, e.g. bagsi) / 蒙科立阳性辅音前词中无点双齿 g（H:medi）",
        ),
        0xE2EF => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'g' feminine medial bow before consonant (G:init / G:medi) / 蒙科立阴性辅音前词中弯弓 g",
        ),
        0xE2F0 => MenkPuaPreset::units(
            f("G:init", "G:init", "G:medi", "G:medi"),
            false,
            "Menk 'g' feminine medial bow variant (G:init / G:medi) / 蒙科立阴性词中弯弓 g 变体",
        ),

        // --- 'm' (U+182E, U+E2F1..=U+E2F6) ---
        0xE2F1 => MenkPuaPreset::units(
            u("M:init"),
            false,
            "Menk 'm' initial crown + horn (M:init) / 蒙科立词首 m",
        ),
        0xE2F2 => MenkPuaPreset::units(
            u("M:init"),
            false,
            "Menk 'm' initial crown + horn variant (M:init) / 蒙科立词首 m 变体",
        ),
        0xE2F3 => MenkPuaPreset::units(
            u("M:fina"),
            false,
            "Menk 'm' final sweeping horn (M:fina) / 蒙科立词尾 m（M:fina）",
        ),
        0xE2F4 => MenkPuaPreset::units(
            u("M:medi"),
            false,
            "Menk 'm' medial horn (M:medi) / 蒙科立词中 m",
        ),
        0xE2F5 => MenkPuaPreset::units(
            u("M:medi"),
            false,
            "Menk 'm' post-bow medial horn (M:medi) / 蒙科立弯弓辅音后词中 m",
        ),
        0xE2F6 => MenkPuaPreset::units(
            u("M:medi"),
            false,
            "Menk 'm' medial horn variant (M:medi) / 蒙科立词中 m 变体",
        ),

        // --- 'l' (U+182F, U+E2F7..=U+E2FC) ---
        0xE2F7 => MenkPuaPreset::units(
            u("L:init"),
            false,
            "Menk 'l' initial crown + right horn (L:init) / 蒙科立词首 l",
        ),
        0xE2F8 => MenkPuaPreset::units(
            u("L:init"),
            false,
            "Menk 'l' initial crown + right horn variant (L:init) / 蒙科立词首 l 变体",
        ),
        0xE2F9 => MenkPuaPreset::units(
            u("L:fina"),
            false,
            "Menk 'l' final right horn + tail (L:fina, e.g. monggol) / 蒙科立词尾 l（L:fina）",
        ),
        0xE2FA => MenkPuaPreset::units(
            u("L:medi"),
            false,
            "Menk 'l' medial right horn (L:medi) / 蒙科立词中 l",
        ),
        0xE2FB => MenkPuaPreset::units(
            u("L:medi"),
            false,
            "Menk 'l' post-bow medial right horn (L:medi) / 蒙科立弯弓辅音后词中 l",
        ),
        0xE2FC => MenkPuaPreset::units(
            u("L:medi"),
            false,
            "Menk 'l' medial right horn variant (L:medi) / 蒙科立词中 l 变体",
        ),

        // --- 's' (U+1830, U+E2FD..=U+E302) ---
        0xE2FD => MenkPuaPreset::units(
            f("S:init", "S:init", "S:medi", "S:fina"),
            false,
            "Menk 's' initial triangle tooth (S:init / S:medi / S:fina) / 蒙科立词首三角齿 s",
        ),
        0xE2FE => MenkPuaPreset::units(
            f("S:init", "S:init", "S:medi", "S:fina"),
            false,
            "Menk 's' initial triangle tooth variant (S:init / S:medi / S:fina) / 蒙科立词首三角齿 s 变体",
        ),
        0xE2FF => MenkPuaPreset::units(
            u("S:fina"),
            false,
            "Menk 's' final sweeping tail (S:fina, e.g. ulus) / 蒙科立词尾长尾 s（S:fina）",
        ),
        0xE300 => MenkPuaPreset::units(
            u("A:fina"),
            true,
            "Menk 's' archaic short final tail variant (A:fina; 0 hits in standard corpus) / 蒙科立罕用古体短尾 s 变体（形同 A:fina，请核对是否映射为 Sz:fina 或 A:fina）",
        ),
        0xE301 => MenkPuaPreset::units(
            f("S:init", "S:init", "S:medi", "S:fina"),
            false,
            "Menk 's' medial triangle tooth (S:medi; also pre-Chachlag S:fina) / 蒙科立词中三角齿 s（亦用于隔音尾前）",
        ),
        0xE302 => MenkPuaPreset::units(
            f("S:init", "S:init", "S:medi", "S:fina"),
            false,
            "Menk 's' post-bow medial triangle tooth (S:medi / S:fina) / 蒙科立弯弓辅音后词中 s",
        ),

        // --- 'š' / 'sh' (U+1831, U+E303..=U+E307) ---
        0xE303 => MenkPuaPreset::units(
            f("Sh:init", "Sh:init", "Sh:medi", "Sh:fina"),
            false,
            "Menk 'š' initial double-dotted tooth (Sh:init / Sh:medi / Sh:fina) / 蒙科立词首双点 š",
        ),
        0xE304 => MenkPuaPreset::units(
            f("Sh:init", "Sh:init", "Sh:medi", "Sh:fina"),
            false,
            "Menk 'š' initial double-dotted tooth variant (Sh:init / Sh:medi / Sh:fina) / 蒙科立词首双点 š 变体",
        ),
        0xE305 => MenkPuaPreset::units(
            u("Sh:fina"),
            false,
            "Menk 'š' final sweeping tail (Sh:fina) / 蒙科立词尾长尾 š（Sh:fina）",
        ),
        0xE306 => MenkPuaPreset::units(
            f("Sh:init", "Sh:init", "Sh:medi", "Sh:fina"),
            false,
            "Menk 'š' medial double-dotted tooth (Sh:medi / Sh:fina) / 蒙科立词中双点 š",
        ),
        0xE307 => MenkPuaPreset::units(
            f("Sh:init", "Sh:init", "Sh:medi", "Sh:fina"),
            false,
            "Menk 'š' post-bow medial double-dotted tooth (Sh:medi / Sh:fina) / 蒙科立弯弓辅音后词中双点 š",
        ),

        // --- 't' & 'd' (U+1832 & U+1833, U+E308..=U+E314) ---
        0xE308 => MenkPuaPreset::units(
            f("T:init", "T:init", "T:medi", "T:fina"),
            false,
            "Menk 't' initial upper loop (T:init / T:medi / T:fina) / 蒙科立词首 t",
        ),
        0xE309 => MenkPuaPreset::units(
            f("T:init", "T:init", "T:medi", "T:fina"),
            false,
            "Menk 't' initial/suffix upper loop variant (T:init / T:medi, e.g. -tu) / 蒙科立词首或格助词 -tu 变体 t",
        ),
        0xE30A => MenkPuaPreset::units(
            u("T:fina"),
            false,
            "Menk 't' final tailed upper loop (T:fina) / 蒙科立词尾 t（T:fina）",
        ),
        0xE30B => MenkPuaPreset::units(
            f("D:init", "D:init", "D:medi", "D:fina"),
            false,
            "Menk 't' medial pre-vocalic belly+tooth form (D:medi, e.g. batu) / 蒙科立词中元音前 t（D:medi 形）",
        ),
        0xE30C => MenkPuaPreset::units(
            f("T:init", "T:init", "T:medi", "T:fina"),
            false,
            "Menk 't' medial upper-loop variant (T:medi, loanwords) / 蒙科立外来词词中 t（T:medi 形）",
        ),
        0xE30D => MenkPuaPreset::units(
            f("T:init", "T:init", "T:medi", "T:fina"),
            false,
            "Menk 't' post-bow medial upper-loop variant (T:medi) / 蒙科立弯弓辅音后词中 t（T:medi 形）",
        ),
        0xE30E => MenkPuaPreset::units(
            f("T:init", "T:init", "T:medi", "T:fina"),
            false,
            "Menk 'd' initial upper-loop form (T:init, standard word-initial d) / 蒙科立词首常规 d（T:init 形）",
        ),
        0xE30F => MenkPuaPreset::units(
            f("T:init", "T:init", "T:medi", "T:fina"),
            false,
            "Menk 'd' initial/suffix upper-loop variant (T:init, e.g. -du) / 蒙科立词首或格助词 -du 变体 d（T:init 形）",
        ),
        0xE310 => MenkPuaPreset::units(
            f("D:init", "D:init", "D:medi", "D:fina"),
            true,
            "Menk 'd' initial belly+tooth FVS1 form (D:init, e.g. dʉ) / 蒙科立词首圆腹齿形 d（D:init，对应 ᠳ᠋）",
        ),
        0xE311 => MenkPuaPreset::units(
            u("Dd:fina"),
            true,
            "Menk 'd' final belly + right tail (Dd:fina ≡ O + A, e.g. arad) / 蒙科立词尾圆肚右尾 d（Dd:fina）",
        ),
        0xE312 => MenkPuaPreset::units(
            u("D:fina"),
            false,
            "Menk 'd' final left-loop + tail (D:fina) / 蒙科立词尾长尾 d（D:fina）",
        ),
        0xE313 => MenkPuaPreset::units(
            f("D:init", "D:init", "D:medi", "D:fina"),
            false,
            "Menk 'd' medial pre-vocalic belly+tooth (D:medi, e.g. uenduesuen) / 蒙科立元音前词中 d（D:medi）",
        ),
        0xE314 => MenkPuaPreset::units(
            u("Dd:medi"),
            true,
            "Menk 'd' medial pre-consonantal belly+tooth (Dd:medi ≡ O + A, e.g. odbo) / 蒙科立辅音前词中圆肚+齿 d（Dd:medi）",
        ),

        // --- 'c' / 'ch' (U+1834, U+E315..=U+E317) ---
        0xE315 => MenkPuaPreset::units(
            f("Ch:init", "Ch:init", "Ch:medi", "Ch:fina"),
            false,
            "Menk 'c' initial fork (Ch:init / Ch:medi / Ch:fina) / 蒙科立词首 c（ᠴ）",
        ),
        0xE316 => MenkPuaPreset::units(
            u("Ch:fina"),
            false,
            "Menk 'c' final tailed fork (Ch:fina) / 蒙科立词尾 c（Ch:fina）",
        ),
        0xE317 => MenkPuaPreset::units(
            f("Ch:init", "Ch:init", "Ch:medi", "Ch:fina"),
            false,
            "Menk 'c' medial fork (Ch:medi / Ch:fina, e.g. bicig) / 蒙科立词中 c（如 bicig）",
        ),

        // --- 'z' / 'j' (U+1835, U+E318..=U+E31D) ---
        0xE318 => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            false,
            "Menk 'z' initial straight shin (I:init / I:medi, e.g. zʉil) / 蒙科立词首长胫 z（ᠵ -> I:init）",
        ),
        0xE319 => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            false,
            "Menk 'z' initial straight shin variant (I:init / I:medi) / 蒙科立词首长胫 z 变体",
        ),
        0xE31A => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            false,
            "Menk 'z' initial straight shin variant 2 (I:init / I:medi) / 蒙科立词首长胫 z 变体 2",
        ),
        0xE31B => MenkPuaPreset::units(
            u("J:fina"),
            false,
            "Menk 'z' final tailed upright shin (J:fina) / 蒙科立词尾长尾 z（J:fina）",
        ),
        0xE31C => MenkPuaPreset::units(
            f("I:isol", "I:isol", "I:fina", "I:fina"),
            true,
            "Menk 'z' alternate final bow tail (I:isol / I:fina) / 蒙科立词尾弓形异体 z（I:fina）",
        ),
        0xE31D => MenkPuaPreset::units(
            u("J:medi"),
            false,
            "Menk 'z' medial upright shin (J:medi, e.g. gajar) / 蒙科立词中立胫 z（J:medi）",
        ),

        // --- 'y' (U+1836, U+E31E..=U+E321) ---
        0xE31E => MenkPuaPreset::units(
            f("Y:init", "Y:init", "Y:medi", "Y:medi"),
            false,
            "Menk 'y' initial hooked shin (Y:init / Y:medi) / 蒙科立词首勾胫 y（ᠶ）",
        ),
        0xE31F => MenkPuaPreset::units(
            f("I:isol", "I:isol", "I:fina", "I:fina"),
            true,
            "Menk 'y' final / pre-Chachlag bow tail (I:fina, e.g. bey-e / aniy-a) / 蒙科立词尾或隔音尾前弓形 y（I:fina，如 bey-e）",
        ),
        0xE320 => MenkPuaPreset::units(
            f("Y:init", "Y:init", "Y:medi", "Y:medi"),
            false,
            "Menk 'y' medial hooked shin (Y:init / Y:medi, e.g. bayar) / 蒙科立词中勾胫 y",
        ),
        0xE321 => MenkPuaPreset::units(
            f("I:init", "I:init", "I:medi", "I:medi"),
            true,
            "Menk 'y' straight-shin suffix/variant (I:init / I:medi, e.g. -yin) / 蒙科立直胫变体 y（如附加成分 -yin）",
        ),

        // --- 'r' (U+1837, U+E322..=U+E328) ---
        0xE322 => MenkPuaPreset::units(
            f("R:init", "R:init", "R:medi", "R:medi"),
            false,
            "Menk 'r' initial crossed horn (R:init / R:medi) / 蒙科立词首 r",
        ),
        0xE323 => MenkPuaPreset::units(
            f("R:init", "R:init", "R:medi", "R:medi"),
            false,
            "Menk 'r' initial crossed horn variant (R:init / R:medi) / 蒙科立词首 r 变体",
        ),
        0xE324 => MenkPuaPreset::units(
            f("R:init", "R:init", "R:medi", "R:medi"),
            false,
            "Menk 'r' initial crossed horn variant 2 (R:init / R:medi) / 蒙科立词首 r 变体 2",
        ),
        0xE325 => MenkPuaPreset::units(
            u("R:fina"),
            true,
            "Menk 'r' final / pre-Chachlag horned bow (R:fina, e.g. ger / sar-a) / 蒙科立词尾或隔音尾前刺弓形 r（R:fina）",
        ),
        0xE326 => MenkPuaPreset::units(
            f("R:init", "R:init", "R:medi", "R:medi"),
            false,
            "Menk 'r' medial crossed horn (R:init / R:medi) / 蒙科立词中 r",
        ),
        0xE327 => MenkPuaPreset::units(
            f("R:init", "R:init", "R:medi", "R:medi"),
            false,
            "Menk 'r' post-bow medial crossed horn (R:init / R:medi) / 蒙科立弯弓辅音后词中 r",
        ),
        0xE328 => MenkPuaPreset::units(
            f("R:init", "R:init", "R:medi", "R:medi"),
            false,
            "Menk 'r' pre-consonantal medial crossed horn (R:init / R:medi) / 蒙科立辅音前词中 r",
        ),

        // --- 'w' (U+1838, U+E329..=U+E32C) ---
        0xE329 => MenkPuaPreset::units(
            f("W:init", "W:init", "W:medi", "W:fina"),
            false,
            "Menk 'w' initial hook (W:init / W:medi) / 蒙科立词首勾形 w（ᠸ）",
        ),
        0xE32A => MenkPuaPreset::units(
            u("W:fina"),
            false,
            "Menk 'w' final tailed hook (W:fina) / 蒙科立词尾长尾 w（W:fina）",
        ),
        0xE32B => MenkPuaPreset::units(
            f("U:isol", "U:isol", "U:fina", "U:fina"),
            true,
            "Menk 'w' pre-Chachlag / final round belly variant (U:fina) / 蒙科立隔音尾前大肚变体 w（U:fina）",
        ),
        0xE32C => MenkPuaPreset::units(
            f("W:init", "W:init", "W:medi", "W:fina"),
            false,
            "Menk 'w' medial hook (W:init / W:medi) / 蒙科立词中勾形 w",
        ),

        // --- 'f' (U+1839, U+E32D..=U+E332) ---
        0xE32D => MenkPuaPreset::units(
            f("F:init", "F:init", "F:medi", "F:medi"),
            false,
            "Menk 'f' initial flagged bow before a/e/i (F:init / F:medi) / 蒙科立词首带耳弓 f（接 a/e/i）",
        ),
        0xE32E => MenkPuaPreset::units(
            f("F:init", "F:init", "F:medi", "F:medi"),
            false,
            "Menk 'f' initial wide flagged bow before o/u/ɵ/ʉ (F:init / F:medi) / 蒙科立词首宽弓 f（内嵌 o/u/ɵ/ʉ）",
        ),
        0xE32F => MenkPuaPreset::units(
            u("F:fina"),
            false,
            "Menk 'f' final closed flagged bow (F:fina) / 蒙科立词尾收笔 f（F:fina）",
        ),
        0xE330 => MenkPuaPreset::units(
            f("F:init", "F:init", "F:medi", "F:medi"),
            false,
            "Menk 'f' medial flagged bow before a/e/i (F:init / F:medi) / 蒙科立词中带耳弓 f（接 a/e/i）",
        ),
        0xE331 => MenkPuaPreset::units(
            f("F:init", "F:init", "F:medi", "F:medi"),
            false,
            "Menk 'f' medial wide flagged bow before o/u/ɵ/ʉ (F:init / F:medi) / 蒙科立词中宽弓 f（内嵌 o/u/ɵ/ʉ）",
        ),
        0xE332 => MenkPuaPreset::units(
            f("F:init", "F:init", "F:medi", "F:medi"),
            false,
            "Menk 'f' medial flagged bow before consonant (F:init / F:medi) / 蒙科立辅音前词中 f",
        ),

        // --- 'k' Series 1: Inner Mongolia KA (U+183A ᠺ = K2, U+E333..=U+E338) ---
        0xE333 => MenkPuaPreset::units(
            f("K2:init", "K2:init", "K2:medi", "K2:medi"),
            false,
            "Menk 'k' (U+183A ᠺ K2) initial bow before a/e/i (e.g. kino) / 蒙科立词首 k（ᠺ K2，接 a/e/i）",
        ),
        0xE334 => MenkPuaPreset::units(
            f("K2:init", "K2:init", "K2:medi", "K2:medi"),
            false,
            "Menk 'k' (U+183A ᠺ K2) initial wide bow before o/u/ɵ/ʉ / 蒙科立词首宽弓 k（ᠺ K2，内嵌 o/u/ɵ/ʉ）",
        ),
        0xE335 => MenkPuaPreset::units(
            u("K2:fina"),
            false,
            "Menk 'k' (U+183A ᠺ K2) final closed horned bow (K2:fina) / 蒙科立词尾 k（ᠺ K2:fina）",
        ),
        0xE336 => MenkPuaPreset::units(
            f("K2:init", "K2:init", "K2:medi", "K2:medi"),
            false,
            "Menk 'k' (U+183A ᠺ K2) medial bow before a/e/i / 蒙科立词中 k（ᠺ K2，接 a/e/i）",
        ),
        0xE337 => MenkPuaPreset::units(
            f("K2:init", "K2:init", "K2:medi", "K2:medi"),
            false,
            "Menk 'k' (U+183A ᠺ K2) medial wide bow before o/u/ɵ/ʉ / 蒙科立词中宽弓 k（ᠺ K2，内嵌 o/u/ɵ/ʉ）",
        ),
        0xE338 => MenkPuaPreset::units(
            f("K2:init", "K2:init", "K2:medi", "K2:medi"),
            false,
            "Menk 'k' (U+183A ᠺ K2) medial bow before consonant / 蒙科立辅音前词中 k（ᠺ K2）",
        ),

        // --- 'k' Series 2: KHA (U+183B ᠻ = K, U+E339..=U+E33E) ---
        0xE339 => MenkPuaPreset::units(
            f("K:init", "K:init", "K:medi", "K:medi"),
            true,
            "Menk 'k' Series 2 (U+183B ᠻ K) initial bow before a/e/i / 蒙科立第二套词首 k（对应 U+183B ᠻ K，接 a/e/i）",
        ),
        0xE33A => MenkPuaPreset::units(
            f("K:init", "K:init", "K:medi", "K:medi"),
            true,
            "Menk 'k' Series 2 (U+183B ᠻ K) initial wide bow before o/u/ɵ/ʉ / 蒙科立第二套词首宽弓 k（对应 U+183B ᠻ K）",
        ),
        0xE33B => MenkPuaPreset::units(
            u("K:fina"),
            true,
            "Menk 'k' Series 2 (U+183B ᠻ K) final closed horned bow (K:fina) / 蒙科立第二套词尾 k（对应 U+183B ᠻ K:fina）",
        ),
        0xE33C => MenkPuaPreset::units(
            f("K:init", "K:init", "K:medi", "K:medi"),
            true,
            "Menk 'k' Series 2 (U+183B ᠻ K) medial bow before a/e/i / 蒙科立第二套词中 k（对应 U+183B ᠻ K）",
        ),
        0xE33D => MenkPuaPreset::units(
            f("K:init", "K:init", "K:medi", "K:medi"),
            true,
            "Menk 'k' Series 2 (U+183B ᠻ K) medial wide bow before o/u/ɵ/ʉ / 蒙科立第二套词中宽弓 k（对应 U+183B ᠻ K）",
        ),
        0xE33E => MenkPuaPreset::units(
            f("K:init", "K:init", "K:medi", "K:medi"),
            true,
            "Menk 'k' Series 2 (U+183B ᠻ K) medial bow before consonant / 蒙科立第二套辅音前词中 k（对应 U+183B ᠻ K）",
        ),

        // --- Galik Hudum Letters: 'č', 'ž', 'ħ', 'ř', 'ł', 'ẑ', 'ĉ' (U+183C..=U+1842, U+E33F..=U+E34F) ---
        0xE33F => MenkPuaPreset::units(
            f("C:init", "C:init", "C:medi", "C:fina"),
            false,
            "Menk 'č' (U+183C ᠼ) initial form (C:init / C:medi / C:fina) / 蒙科立词首 č（ᠼ）",
        ),
        0xE340 => MenkPuaPreset::units(
            u("C:fina"),
            false,
            "Menk 'č' (U+183C ᠼ) final tailed form (C:fina) / 蒙科立词尾长尾 č（C:fina）",
        ),
        0xE341 => MenkPuaPreset::units(
            f("C:init", "C:init", "C:medi", "C:fina"),
            false,
            "Menk 'č' (U+183C ᠼ) medial form (C:medi / C:fina) / 蒙科立词中 č（ᠼ）",
        ),
        0xE342 => MenkPuaPreset::units(
            f("Z:init", "Z:init", "Z:medi", "Z:fina"),
            false,
            "Menk 'ž' (U+183D ᠽ) initial form (Z:init / Z:medi / Z:fina) / 蒙科立词首 ž（ᠽ）",
        ),
        0xE343 => MenkPuaPreset::units(
            u("Z:fina"),
            false,
            "Menk 'ž' (U+183D ᠽ) final tailed form (Z:fina) / 蒙科立词尾长尾 ž（Z:fina）",
        ),
        0xE344 => MenkPuaPreset::units(
            f("Z:init", "Z:init", "Z:medi", "Z:fina"),
            false,
            "Menk 'ž' (U+183D ᠽ) medial form (Z:medi / Z:fina) / 蒙科立词中 ž（ᠽ）",
        ),
        0xE345 => MenkPuaPreset::units(
            f("A:init Hr:fina", "A:init Hr:medi", "A:init Hr:medi", "A:init Hr:fina"),
            true,
            "Menk 'ħ' (U+183E ᠾ) initial crown + loop (A:init + Hr:medi / Hr:fina) / 蒙科立词首哈音 ħ（ᠾ）",
        ),
        0xE346 => MenkPuaPreset::units(
            u("Hr:fina"),
            true,
            "Menk 'ħ' (U+183E ᠾ) final tailed loop (Hr:fina) / 蒙科立词尾哈音 ħ（Hr:fina）",
        ),
        0xE347 => MenkPuaPreset::units(
            f("Zr:init", "Zr:init", "Hr:medi", "Hr:fina"),
            true,
            "Menk 'ħ' (U+183E ᠾ) medial loop (Zr:init / Hr:medi / Hr:fina) / 蒙科立词中哈音 ħ（Hr:medi）",
        ),
        0xE348 => MenkPuaPreset::units(
            f("Rh:init", "Rh:init", "Rh:medi", "Rh:fina"),
            true,
            "Menk 'ř' (U+183F ᠿ) initial form (Rh:init / Rh:medi / Rh:fina) / 蒙科立词首日音 ř（ᠿ）",
        ),
        0xE349 => MenkPuaPreset::units(
            f("Rh:init", "Rh:init", "Rh:medi", "Rh:fina"),
            true,
            "Menk 'ř' (U+183F ᠿ) medial form (Rh:medi / Rh:fina) / 蒙科立词中日音 ř（ᠿ）",
        ),
        0xE34A => MenkPuaPreset::units(
            u("Rh:fina"),
            true,
            "Menk 'ř' (U+183F ᠿ) final tailed form (Rh:fina) / 蒙科立词尾日音 ř（Rh:fina）",
        ),
        0xE34B => MenkPuaPreset::units(
            f("L:init Hr:fina", "L:init Hr:medi", "L:init Hr:medi", "L:init Hr:fina"),
            true,
            "Menk 'ł' (U+1840 ᡀ) initial ligature (L:init + Hr:medi / Hr:fina) / 蒙科立词首拉哈音 ł（ᡀ）",
        ),
        0xE34C => MenkPuaPreset::units(
            f("L:medi Hr:fina", "L:medi Hr:medi", "L:medi Hr:medi", "L:medi Hr:fina"),
            true,
            "Menk 'ł' (U+1840 ᡀ) medial ligature (L:medi + Hr:medi / Hr:fina) / 蒙科立词中拉哈音 ł（ᡀ）",
        ),
        0xE34D => MenkPuaPreset::units(
            f("L:medi Hr:fina", "L:medi Hr:medi", "L:medi Hr:medi", "L:medi Hr:fina"),
            true,
            "Menk 'ł' (U+1840 ᡀ) medial ligature variant (L:medi + Hr:medi / Hr:fina) / 蒙科立词中拉哈音 ł 变体（ᡀ）",
        ),
        0xE34E => MenkPuaPreset::units(
            f("Zr:init", "Zr:init", "Hr:medi", "Hr:fina"),
            true,
            "Menk 'ẑ' (U+1841 ᡁ) loop form (Zr:init / Hr:medi / Hr:fina) / 蒙科立知音 ẑ（ᡁ）",
        ),
        0xE34F => MenkPuaPreset::units(
            u("Cr:init"),
            true,
            "Menk 'ĉ' (U+1842 ᡂ) double-belly form (Cr:init ≡ O + O) / 蒙科立痴音 ĉ（ᡂ，Cr:init）",
        ),

        _ => return None,
    };

    Some(preset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{parse_control_unit_token, parse_letter_slot_units};

    #[test]
    fn all_284_menk_pua_presets_cover_e234_to_e34f_and_parse_cleanly() {
        let mut units_count = 0usize;
        let mut control_count = 0usize;
        let mut passthrough_count = 0usize;

        for cp in 0xE234..=0xE34F {
            let preset = lookup_menk_pua_preset(cp)
                .unwrap_or_else(|| panic!("missing Menk PUA preset for U+{cp:04X}"));
            match preset.kind {
                RuleKind::Units => {
                    units_count += 1;
                    let forms = preset
                        .forms
                        .as_ref()
                        .unwrap_or_else(|| panic!("U+{cp:04X} missing forms"));
                    assert!(
                        forms.is_all_non_empty(),
                        "U+{cp:04X} must have all 4 slots non-empty"
                    );
                    for (slot_name, spec) in [
                        ("isol", &forms.isol),
                        ("init", &forms.init),
                        ("medi", &forms.medi),
                        ("fina", &forms.fina),
                    ] {
                        parse_letter_slot_units(spec, slot_name).unwrap_or_else(|e| {
                            panic!("U+{cp:04X} invalid {slot_name}='{spec}': {e}")
                        });
                    }
                }
                RuleKind::Control => {
                    control_count += 1;
                    parse_control_unit_token(preset.control)
                        .unwrap_or_else(|e| panic!("U+{cp:04X} invalid control: {e}"));
                }
                RuleKind::Passthrough => {
                    passthrough_count += 1;
                }
                other => panic!("unexpected RuleKind {other:?} on U+{cp:04X}"),
            }
            assert!(
                !preset.note.is_empty(),
                "U+{cp:04X} must carry bilingual note"
            );
        }

        assert_eq!(units_count, 236);
        assert_eq!(control_count, 1);
        assert_eq!(passthrough_count, 47);
        assert_eq!(units_count + control_count + passthrough_count, 284);
        assert!(lookup_menk_pua_preset(0xE233).is_none());
        assert!(lookup_menk_pua_preset(0xE350).is_none());
    }
}
