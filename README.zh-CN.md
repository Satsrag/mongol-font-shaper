# mongol-font-shaper

> [!WARNING]
> **AI 生成且未经人工验证，请谨慎使用**  
> 本项目（包括源代码、字形映射配置、多字体判别规则及说明文档）由 AI 生成，**尚未经过全面的人工核对与蒙古文语言学专家验证**。复杂词缀变形、特殊字体映射或边缘编码转换中可能存在偏差，在生产系统、辞书校勘或正式语料归档中使用前请务必人工抽检核实、谨慎使用。

**通用外部字体驱动的传统蒙古文（胡都木文）塑形器、UTN #57 规范化器与多字体逐词字形收敛引擎**

[English](./README.md) | 简体中文

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

---

## 项目背景与核心定位

传统蒙古文（胡都木文，Hudum）电子语料在过去三十余年间经历了多次编码演进与厂商各自为政的字体实现——涵盖 **Unicode UTN #57**、**GB/T 25914-2023（2023 新国标）**、**GB/T 25914-2010（旧国标）**、**蒙科立 Menksoft（v1.x / v2.0）**、**奥云 Oyun（v1.x / v2.002+）**、**德力海 Delehi（v1.x / v3.0）**、**微软 Mongolian Baiti**、**蒙科立 PUA 私用区（`U+E234..`）**、**昭乌达 ZvvnMod 私用区（`U+E000..`）**以及 **Z52 编码**。

在实际语料清洗、电子词典整理与搜索引擎构建中，**同一串 Unicode 码位在不同字体下往往呈现出截然不同的视觉字形**（例如 `U+202F + ᠶᠢᠨ` 属格后缀 `-yin` 在 UTN #57 / GB2010 下为直胫 `I`，在 GB2023 下为弯钩 `Y`；`U+202F + ᠤᠨ` 领格后缀 `-un` 是否带字冠；阴性词辅音前的 `GA` 变形及 `FVS1..FVS3` 含义等）。因此，**直接调用真实字体自身的排版表还原作者录入时看到的视觉字形**，是实现无损 UTN #57 规范化的唯一可靠途径。

---

## 核心特性

1. **纯 Rust 任意外部 Unicode 字体塑形与内置塑形器 (`Shaper`)**  
   基于 `harfrust`（纯 Rust 版 HarfBuzz，零 C/C++ 依赖）直接执行任意外部 Unicode 蒙古文 `.ttf` / `.otf` / `.ttc` 字体的 OpenType `GSUB` 与 Apple `AAT/morx` 状态机；UTN #57 标准流派开箱即用（`Shaper::builtin_utn57()`，严格绑定 `mongol-norm 0.5.2` 内置 30 KB 无轮廓 `hudum.otf`）；蒙科立私用区（Menk PUA）与 ZCode/Z52 则由内置免字体码表引擎（`Shaper::builtin_menk_pua()`、`Shaper::builtin_zcode()`）直接处理。
2. **三种标准输出形态 (`mongol-norm 0.5.2`)**（以 `default-features = false, features = ["font"]` 依赖 `mongol-norm 0.5.2`，复用其内置 OFL-1.1 `hudum.otf` 参考塑形字体）：
   - **输出 1 (`Shaper::shape_positioned`)**：`Vec<PositionedWrittenUnit>` —— 带 `isol` / `init` / `medi` / `fina` / `control`（`Mvs` / `Nirugu`）位置标记的精确字形单元序列；严格遵循 `mongol-norm 0.5.2` 契约，不在带位置记录中输出显式 `Zwj`/`Zwnj`，由位置槽位与词内子链边界隐式表达连断关系；
   - **输出 2 (`Shaper::shape_units`)**：`Vec<WrittenUnit>` —— 直接经 `mongol_norm::Shaper::canonical_positioned_units` 位置规则折叠的标准书面单元序列（与 `mongol_norm::Shaper::shape` 对齐）；
   - **输出 3 (`Shaper::normalize_text`)**：标准 **UTN #57** 蒙古文 Unicode `String` —— 经 `normalize_positioned_written_units` 根据位置槽位自动隐式合成必要的 `ZWJ`/`ZWNJ`，同时原样保留空格、数字、标点符号以及中文、英文、西里尔文等混排文本，并支持词典中带显式 `ZWJ`（`U+200D`）的词缀词条（如 `‍ᠤᠨ`、`ᠪ‍`）；
   - **单次合并输出 (`Shaper::shape_all`)**：`ShapedAll` —— 一次底层塑形同时产出 `positioned`、`units`、`normalized` 与 `diagnostics`，无需重复塑形。
3. **告别 SHA-256 的家族级四槽位可编辑配置 (`FontProfile`)**  
   针对同一厂商数十款字重/美术体共享同一套字形架构的特点，采用人类可读可改的 `*.profile.json`（每条 `units` 规则均具备 `isol`/`init`/`medi`/`fina` 四个非空位置槽位，彻底移除旧版 `Join` / `joining` 标记），支持 **4 级动态字形绑定**：
   - `glyph_names`（字形名称匹配，自动兼容 `uni1820.` 与 `u1820.` 等家族别名）；
   - `codepoints`（`cmap` Unicode 码位直连，如控制符 `U+180A`、`U+180E`、`U+202F`）；
   - `probes`（字符簇锚定的动态塑形探针 `ShapingProbe`，**原生通吃剥离了全部字形名的 `post v3.0` `.otf` / `.ttf` 黑盒字体**，如 Noto OTF、`DraftNew-Regular.otf`、`monbaiti.ttf`）；
   - `gid` 兜底与 `overrides` 单字体微调覆盖。
4. **多字体池逐词字形收敛与内置词形消歧 (`ShaperPool`, `ShapeLexicon`)**  
   面对单词、短句、整篇文章或混排多编码/多标准文本，直接逐词收敛至标准 UTN #57 字形：
   - **混合编码直通与零错码字形去重**：自动将蒙科立 PUA 与 ZCode 词段路由至内置引擎（保留标点 1:1 映射），对 Unicode 词段每字体仅塑形一次即完成零错码过滤与标准 `WrittenUnit` 去重；
   - **零风险词内剪枝、最终字形软先验与双层上下文保护**：对 UTN #57 专有变体与多家族一致反对的单字体缺陷字形执行零风险剪枝，其余多候选词结合最终字形 FVS 响应度、校准正字法先验与滑动窗口/篇章上下文排序（对全字体同形的孤立错标 FVS 零投票，且在多款严格配置互报硬错码时自动切换至 `±3` 局部窗口），并通过对称 API（`shape_positioned`、`shape_units`、`shape_units_str`、`normalize_text`、`shape_all`）及逐词 `shape_words`（`WordShape::alt_units`）输出结果；
   - **可选保守 `ShapeLexicon` 词形消歧（默认特性 `default = ["lexicon"]`）**：编译期由零依赖 `build.rs` 将纯文本、可人工直接增删编辑的两列格式（`<shape>\t<preview>`）31 个纯单词分片词表 `data/words/*.txt`（详见 [`data/words/README.md`](./data/words/README.md)）与 35 条 UTN #57 附着助词表 `data/particles.txt` 打包为零拷贝紧凑 `WrittenUnit` 集合（`ShapeLexicon::builtin()`）；查询时自动忽略词内拉长字干的书法延音符 `Nirugu`（`U+180A`），不剥离词首/词尾的词缀连接符。仅对上下文收敛后仍存多候选的词（`candidates.len() >= 2`）执行两级保守消歧：单词/固有隔音尾词/附着助词组合（`LexiconMatchKind::WordOrParticle`）优先于 `Mvs` 连接的普通词复合形式（`LexiconMatchKind::MvsCompound`），多词形同形异义词保持上下文排序，单候选词与未登录词原样不动；支持通过 `--no-default-features`、`ShaperPool::without_lexicon()`、`ShaperPool::set_lexicon(...)` 或 CLI `--no-lexicon` 灵活关闭或替换自定义词表。
5. **全字形审计预生成与本地交互式竖排标定台 (`init-map`)**  
   基于 `Shaper::shape_detailed_raw` 标准探针词库与全字体 `0..num_glyphs` 四分类对账（`audit_font_gids`），按 GID 严格升序一键生成家族 `*.profile.json` 与离线竖排 SVG 标定网页（2×2 四槽位编辑器、`localStorage` 实时自动保存、`⌘S` / `Ctrl+S` 拦截保存），并内置零外部依赖的 `127.0.0.1` 本地直写服务器（`--serve` / `--port`）。

---

## 内置家族配置与免字体直转器（Built-in Profiles & Shapers）

| 配置 ID | 实现方式 | 编码类别 | 规则数 | 说明与适配字体 |
| :--- | :--- | :--- | :---: | :--- |
| `utn57` | `profiles/utn57.profile.json` + 内置 `hudum.otf`（`mongol-norm 0.5.2`） | `unicode` | 644（`616` units、`22` silent、`6` invalid） | 内置（`Shaper::builtin_utn57()` / `FontProfile::builtin_utn57()`）—— **严格指纹锁定**（`required_font_fingerprint`）至 `mongol-norm` 内置 `hudum.otf`（`mongfontbuilder 0.15.4`，976 字形，OFL-1.1），拒绝其他任意字体 |
| `noto-1x` | `profiles/noto-1x.profile.json` | `unicode` | 517 | 内置、人工逐条核验（`FontProfile::builtin_noto_1x()`）—— 适配旧版 UTN #57 之前 Noto Sans Mongolian 1.x（已基于 `Noto Sans Mongolian` Version 1.04 uh 核验） |
| `baiti` | `profiles/baiti.profile.json` | `unicode` | 542 | 内置、人工逐条核验（`FontProfile::builtin_baiti()`）—— 适配微软 `Mongolian Baiti`（白体）家族（已基于 Win10/11 `v5.53` 无字形名版与 Win7 `v5.01` 具名版双重核验） |
| `menk-gb2010` | `profiles/menk-gb2010.profile.json` | `unicode` | 334 | 内置、人工逐条核验（`FontProfile::builtin_menk_gb2010()`）—— 适配蒙科立 GB/T 25914-2010 系列字体（已基于 `Menk Qagan Tig` v1.02 与 `MQG8103` v1.03 双重核验） |
| `delehi-gb2010` | `profiles/delehi-gb2010.profile.json` | `unicode` | 741 | 内置、人工逐条核验（`FontProfile::builtin_delehi_gb2010()`）—— 适配德力海 GB/T 25914-2010 系列字体（已基于 `Mongolian White` v1.1 / v1.2.0 OpenType `GSUB` 与 Apple `AAT/morx` 及无字形名 `post v3.0` `Mongolian Art` v1.00 核验） |
| `oyun-gb2010` | `profiles/oyun-gb2010.profile.json` | `unicode` | 643 | 内置、人工逐条核验（`FontProfile::builtin_oyun_gb2010()`）—— 适配奥云 GB/T 25914-2010 系列字体（已基于 `Oyun Qagan Tig` v1.020 核验） |
| `menk-pua` | 纯 Rust 代码直转（`src/shaper/menk_pua.rs`，免字体、免 JSON） | `pua` | 284 码位（`45` `MenkShape` + `45` 标点/数字） | 内置免字体塑形器（`Shaper::builtin_menk_pua()`）—— 蒙科立私用区 `U+E234..=U+E34F`（45 个非字母码位全量 1:1 映射为标准 Unicode；移植自 [`Satsrag/menk-to-utn57`](https://github.com/Satsrag/menk-to-utn57)） |
| `zcode`（`z52`） | 纯 Rust 代码直转（`src/shaper/zcode.rs`，免字体、免 JSON） | `z52` | 73 码位（`52` `ZCodeShape` + `21` 标点） | 内置免字体塑形器（`Shaper::builtin_zcode()`）—— 1 对 1 ZCode/Z52 `U+1865..=U+18AA` 及 21 标点 `U+184F..=U+1863` |

`utn57`、`menk-pua` 与 `zcode`（`z52`）均**无需传入外部字体文件**即可直接通过 `Shaper::builtin_utn57()` / `Shaper::builtin_menk_pua()` / `Shaper::builtin_zcode()`、`ShaperPool::push_utn57` / `ShaperPool::push_menk_pua` / `ShaperPool::push_zcode` 或 CLI `--profile utn57|menk-pua|zcode|z52` / `--pool utn57|menk-pua|zcode|z52` 运行；其余外部家族配置（`noto-1x`、`baiti`、`menk-gb2010`、`delehi-gb2010`、`oyun-gb2010`）通过 `FontProfile::builtin_by_id(id)` 或 CLI `--profile <id>` 搭配 `--font <FILE>` 使用。注意 `profiles/utn57.profile.json` 通过 `required_font_fingerprint` 严格绑定 `mongol-norm` 内置 `hudum.otf`，若传入其他字体将返回 `Error::IncompatibleFont`。

---

## 四槽位家族配置结构（`forms` 与三分类 `RuleKind`）

`FontProfile` 中的每条字形规则仅使用 **`"units"`、`"silent"`、`"invalid"` 三种 `RuleKind`**。塑形时 `Shaper` 直接由 Unicode 输入 `U+180E` / `U+202F` 发出 `Mvs`、将 `ZWNJ` / `ZWJ` 折算为连写状态、跨可见 `Nirugu` 延续连写，并依当前字形的左右连接状态 `(connects_left, connects_right)` 从 `units` 的四个非空槽位中精确择取目标单元：

- **`kind: "units"`**：必填四槽位非空 `forms`（`isol` / `init` / `medi` / `fina`），允许带位置后缀的字母单元（如 `"Aa:isol"`、`"B:init A:fina"`）以及可见延音符 `Nirugu`（四槽位均填 `"Nirugu:control"`）；严格禁止写入 `Mvs`、`Zwj`、`Zwnj`、非 `Nirugu` 的 `:control` 或非 `:control` 位置的 `Nirugu`（对齐 `mongol-norm 0.5.1`）。
- **`kind: "silent"`**：零宽或已被消费的辅助/控制字形（生效 `FVS1–FVS4`、`ZWNJ`、`ZWJ`、`MVS`、`NNBSP`、内部 `marker.*`、`nirugu.extend`、`nirugu.ignored` 等）。
- **`kind: "invalid"`**：字体吐出的已知非法输入/错误占位字形（如 `U+25CC` 虚线圆圈、可见未消化 FVS/控制符方框），计入 `DiagnosticIssue::InvalidGlyph`（`invalid_glyph_count`）。

```json
{
  "schema": "mongol-font-shaper-profile-v1",
  "id": "utn57",
  "required_font_fingerprint": "d8b162c78952816a",
  "rules": [
    {
      "kind": "units",
      "forms": {
        "isol": "Aa:isol",
        "init": "Aa:isol",
        "medi": "Aa:isol",
        "fina": "Aa:isol"
      },
      "glyph_names": ["u1820.Aa.isol"],
      "gid": 333
    },
    {
      "kind": "units",
      "forms": {
        "isol": "Nirugu:control",
        "init": "Nirugu:control",
        "medi": "Nirugu:control",
        "fina": "Nirugu:control"
      },
      "glyph_names": ["nirugu"],
      "gid": 7
    },
    {
      "kind": "silent",
      "glyph_names": ["mvs.narrow"],
      "gid": 2
    },
    {
      "kind": "invalid",
      "glyph_names": ["fvs1"],
      "gid": 3
    }
  ]
}
```

---

## 命令行快速指南

### 1. 编译

```bash
cargo build --release
```

### 2. 塑形与标准转换 (`shape`)

```bash
# 1) 输出标准 UTN #57 蒙古文文本（默认 `-p utn57`，直接复用内置 `hudum.otf`，无需传 `-f`！）
mongol-font-shaper shape \
  -p utn57 \
  "《ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠢᠴᠢᠭ》 — 传统蒙古文规范化"

# 2) 输出与 mongol-norm 一致的 WrittenUnit 序列（--format units，默认 `-p utn57`）
mongol-font-shaper shape \
  --format units \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ"

# 3) 使用内置旧版 Noto Sans Mongolian 1.x 家族配置对本地 Noto 1.x 字体塑形（-p noto-1x）
mongol-font-shaper shape \
  -f "/path/to/noto-v1.04.ttf" \
  -p noto-1x \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ"

# 4) 使用内置微软 Mongolian Baiti（白体）家族配置对本地 Baiti 字体塑形（-p baiti，兼容 Win7 v5.01 与 Win10/11 v5.53）
mongol-font-shaper shape \
  -f "/path/to/monbaiti.ttf" \
  -p baiti \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ"

# 5) 使用内置蒙科立 GB/T 25914-2010 家族配置对本地蒙科立 2010 字体塑形（-p menk-gb2010）
mongol-font-shaper shape \
  -f "/path/to/MQG8103.ttf" \
  -p menk-gb2010 \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ"

# 6) 使用内置德力海 GB/T 25914-2010 家族配置对本地德力海 2010 字体塑形（-p delehi-gb2010）
mongol-font-shaper shape \
  -f "/path/to/mnglwhiteotf.ttf" \
  -p delehi-gb2010 \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ"

# 7) 使用内置奥云 GB/T 25914-2010 家族配置对本地奥云 2010 字体塑形（-p oyun-gb2010）
mongol-font-shaper shape \
  -f "/path/to/oyun-gb2010-qagan.ttf" \
  -p oyun-gb2010 \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ"

# 8) 内置免字体、免 JSON 的蒙科立私用区（U+E234..=U+E34F）直转标准 UTN #57（-p menk-pua，无需传 -f）
mongol-font-shaper shape \
  -p menk-pua \
  $'\uE2F1\uE291\uE2BD\uE2D9\uE291\uE2F9\u202F\uE291\uE2B5'

# 9) 内置免字体、免 JSON 的 ZCode / Z52（U+1865..=U+18AA）直转标准 UTN #57（-p zcode / -p z52，无需传 -f）
mongol-font-shaper shape \
  -p zcode \
  $'\u188C\u186D\u186A\u188A\u1871\u1871\u186D\u1890'

# 9) 使用任意外部字体（如奥云 v2.002、蒙科立 2023、德力海 2023、Baiti）实时自动推断并塑形（-p auto）
mongol-font-shaper shape \
  -f "/path/to/OyunQaganTig.ttf" \
  -p auto \
  --format positioned \
  "ᠠᠬ᠎ᠠ ᠶᠢᠨ"
```

### 3. 多字体逐词字形收敛 (`shape --pool`)

```bash
# 对未知标准或混排多编码文本直接逐词收敛为标准 UTN #57 文本（含免字体 menk-pua 与 zcode）
mongol-font-shaper shape \
  --pool "utn57" \
  --pool "menk-pua" \
  --pool "zcode" \
  --pool "menk2010=/path/to/MQG8103.ttf:menk-gb2010" \
  --pool "delehi2010=/path/to/mnglwhiteotf.ttf:delehi-gb2010" \
  --pool "baiti=/path/to/monbaiti.ttf:baiti" \
  --format text \
  "ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠰᠠᠶᠢᠨ"

# 查看逐词收敛结果与剩余备选字形 alt_units（支持 --format words 或 --format json）
mongol-font-shaper shape \
  --pool "utn57" \
  --pool "menk2010=/path/to/MQG8103.ttf:menk-gb2010" \
  --pool "baiti=/path/to/monbaiti.ttf:baiti" \
  --format json \
  -i "/path/to/article.txt"

# 关闭内置 ShapeLexicon 词形消歧，仅运行纯免词库收敛（--no-lexicon）
mongol-font-shaper shape \
  --pool "utn57" \
  --pool "menk2010=/path/to/MQG8103.ttf:menk-gb2010" \
  --pool "baiti=/path/to/monbaiti.ttf:baiti" \
  --no-lexicon \
  --format words \
  "ᠬᠠᠸᠳᠠᠰᠤ"
```

### 4. 字体结构体检、全字形审计与可视化标定台 (`inspect` & `init-map`)

```bash
# 检查字体 SFNT 表、具名字形比例及蒙古文/私用区码位分布
mongol-font-shaper inspect "/path/to/FontFile.ttf"

# 预生成可人工修改的 *.profile.json 家族配置，并输出本地离线 SVG 标定网页（注意：HTML 请仅保存在 gitignored 的 var/ 目录）
mongol-font-shaper init-map "/path/to/FontFile.ttf" \
  --id menk-gb2023 \
  -o profiles/menk-gb2023.profile.json \
  --html var/calibration/menk-gb2023.html

# 启动本地 127.0.0.1 直写标定服务器（若目标 *.profile.json 已存在则自动续接进度；浏览器按 ⌘S / Ctrl+S 直接落盘）
mongol-font-shaper init-map "/path/to/FontFile.ttf" \
  --id menk-gb2023 \
  -o profiles/menk-gb2023.profile.json \
  --html var/calibration/menk-gb2023.html \
  --serve --port 7878
```

> **可视化标定台核心能力**：
> - **全字体 `0..num_glyphs` 完整 GID 对账（`audit_font_gids`）**：按 GID 严格升序将全部字形无遗漏地划分为四个互斥分桶——`mapped_hudum`（已映射，含 `review` 待复核提示）、`unmapped_hudum`（胡都木 `cmap`、`GSUB` 闭包或胡都木字形名候选）、`pua_only` 与 `excluded_other`，页面提供实时对账总览、分桶筛选与分页浏览。
> - **2×2 四槽位编辑器**：直接在网页内编辑非空 `isol` / `init` / `medi` / `fina` 四槽位（含 `"Nirugu:control"`），或在 `units`、`silent`、`invalid`、`ignore` 之间切换。
> - **`localStorage` 实时自动保存与 `⌘S` / `Ctrl+S` 拦截**：所有修改即时缓存至 `localStorage`（`mongol-font-shaper:calib:v2:<id>`）并在重新打开时恢复；全局拦截 `⌘S` / `Ctrl+S` 防止浏览器误存静态网页，内置不跳页的 WebView 安全 JSON 复制/导入弹窗与适配 macOS WebKit `file://` 的 `data:` URI 文件下载。
> - **零依赖本地直写服务（`--serve` / `--port`）**：`CalibrationServer` 仅监听回环地址 `127.0.0.1`（默认端口 `7878`，传 `0` 自动分配空闲端口），内置 nonce CSP 与 CSRF/Host/Origin 校验；网页内按 `⌘S` 即可原子写入 `*.profile.json`、伴生 `*.state.json` 快照及可选的静态 `--html` 文件，重启服务时自动从已有 `*.profile.json` 续接标定进度。

---

## Rust 库调用示例

```rust
use mongol_font_shaper::{Shaper, ShaperPool};

fn main() -> Result<(), mongol_font_shaper::Error> {
    // 1. 内置 UTN #57 塑形器（严格绑定 `mongol-norm` 内置 `hudum.otf`，无需外部字体路径）
    //    外部厂商字体请搭配 `FontProfile::builtin_baiti()` / `builtin_menk_gb2010()` /
    //    `builtin_delehi_gb2010()` / `builtin_oyun_gb2010()` / `builtin_noto_1x()` 与 `Shaper::from_path`
    let shaper = Shaper::builtin_utn57();

    // 1. 带位置字形单元 (PositionedWrittenUnit)
    let pos = shaper.shape_positioned("ᠮᠣᠩᠭᠣᠯ ᠤᠨ")?;
    assert!(pos.diagnostics.is_clean());

    // 2. 标准字形单元 (Canonical WrittenUnit)
    let units = shaper.shape_units("ᠮᠣᠩᠭᠣᠯ ᠤᠨ")?;
    println!("Units: {:?}", units.value);

    // 3. 标准 UTN #57 文本（保留汉英标点透传）
    let text = shaper.normalize_text("《ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠢᠴᠢᠭ》 — UTN #57")?;
    println!("UTN #57: {}", text.value);

    // 或通过单次塑形一次性获取全部三种输出：
    let all = shaper.shape_all("ᠮᠣᠩᠭᠣᠯ ᠤᠨ")?;
    assert_eq!(all.value.positioned, pos.value);
    assert_eq!(all.value.units, units.value);

    // 多字体池逐词字形收敛（支持内置 `utn57`、免字体 `menk-pua` 与 `zcode` 及外部字体；
    // 默认启用内置 `ShapeLexicon` 消歧，可通过 `.without_lexicon()` 或 `.disable_lexicon()` 关闭）
    let mut pool = ShaperPool::new();
    pool.push_utn57("utn57");
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");
    let converged = pool.shape_all("ᠮᠣᠩᠭᠣᠯ")?;
    assert!(converged.diagnostics.is_clean());
    let words = pool.shape_words("ᠮᠣᠩᠭᠣᠯ")?;
    assert!(words.value[0].alt_units.is_empty());

    Ok(())
}
```

---

## 纯前端 WebAssembly 交互工作台 (`web/`)

仓库内置纯前端 WebAssembly（`wasm32-unknown-unknown`）多字体逐词收敛与词库消歧交互工作台（详见 [`web/README.md`](./web/README.md)）。开箱内置 4 款引擎（`utn57`、`noto-1x`、`menk-pua`、`zcode`），支持直接拖入本地 `.ttf` / `.otf` / `.ttc` 字体文件或整个 `fonts/` 字体文件夹（自动匹配家族配置、优选主字重并缓存于本地 `IndexedDB`），提供竖排点击逐词检视器、主备选字形对比与多引擎塑形矩阵：

```bash
sh web/build.sh
python3 -m http.server 4174 --bind 127.0.0.1 --directory web/public
```

随后在浏览器打开 `http://127.0.0.1:4174` 即可本地离线体验（所有字体解析与塑形计算均 100% 在浏览器本地完成）。

---

## 版权合规与数据隔离规范

1. **开源代码与功能性 JSON 配置（`MIT`）**：仓库内的所有 Rust 源代码及 `profiles/*.json` 家族映射配置仅记录字形名称/探针到 `WrittenUnit` 的功能性映射规则，**不含任何字体曲线轮廓、字形点阵或商业二进制数据**，采用 [MIT License](./LICENSE) 发布。
2. **开源测试与前端展示字体（`SIL OFL-1.1`）**：`tests/fonts/NotoSansMongolian-Regular.ttf` 与 `web/public/fonts/{hudum.otf,NotoSansMongolian-v1.04.ttf}` 均遵循 [SIL Open Font License 1.1](./web/public/fonts/OFL.txt) 提供（详见 [`web/public/fonts/NOTICE.txt`](./web/public/fonts/NOTICE.txt)）。
3. **商业字体与轮廓标定页严格本地隔离**：本地收集的第三方商业字体（`fonts/`）以及包含 SVG 矢量轮廓预览的离线标定网页（`var/`）均已在 `.gitignore` 中严格屏蔽，**严禁提交或分发任何受版权保护的第三方字体文件及轮廓网页**。
