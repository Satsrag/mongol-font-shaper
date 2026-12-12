# mongol-font-shaper

> [!WARNING]
> **AI 生成且未经人工验证，请谨慎使用**  
> 本项目（包括源代码、字形映射配置、多字体判别规则及说明文档）由 AI 生成，**尚未经过全面的人工核对与蒙古文语言学专家验证**。复杂词缀变形、特殊字体映射或边缘编码转换中可能存在偏差，在生产系统、辞书校勘或正式语料归档中使用前请务必人工抽检核实、谨慎使用。

**通用外部字体驱动的传统蒙古文（胡都木文）塑形器、UTN #57 规范化器与多字体语料自动判别工具**

[English](./README.md) | 简体中文

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

---

## 项目背景与核心定位

传统蒙古文（胡都木文，Hudum）电子语料在过去三十余年间经历了多次编码演进与厂商各自为政的字体实现——涵盖 **Unicode UTN #57**、**GB/T 25914-2023（2023 新国标）**、**GB/T 25914-2010（旧国标）**、**蒙科立 Menksoft（v1.x / v2.0）**、**奥云 Oyun（v1.x / v2.002+）**、**德力海 Delehi（v1.x / v3.0）**、**微软 Mongolian Baiti**、**蒙科立 PUA 私用区（`U+E234..`）**、**昭乌达 ZvvnMod 私用区（`U+E000..`）**、**Z52 编码**以及 90 年代的 **ASCII 键盘映射字体**。

在实际语料清洗、电子词典整理与搜索引擎构建中，**同一串 Unicode 码位在不同字体下往往呈现出截然不同的视觉字形**（例如 `U+202F + ᠶᠢᠨ` 属格后缀 `-yin` 在 UTN #57 / GB2010 下为直胫 `I`，在 GB2023 下为弯钩 `Y`；`U+202F + ᠤᠨ` 领格后缀 `-un` 是否带字冠；阴性词辅音前的 `GA` 变形及 `FVS1..FVS3` 含义等）。因此，**直接调用真实字体自身的排版表还原作者录入时看到的视觉字形**，是实现无损 UTN #57 规范化的唯一可靠途径。

---

## 核心特性

1. **纯 Rust 任意外部字体加载与塑形 (`FontShaper`)**  
   基于 `harfrust`（纯 Rust 版 HarfBuzz，零 C/C++ 依赖）直接执行任意 `.ttf` / `.otf` / `.ttc` 字体的 OpenType `GSUB`、Apple `AAT/morx` 状态机或纯 `cmap` 映射表。
2. **三种标准输出形态 (`mongol-norm 0.5.0`)**（以 `default-features = false` 依赖 `mongol-norm 0.5.0`，不耦合内置硬编码字库）：
   - **输出 1 (`FontShaper::shape_positioned`)**：`Vec<PositionedWrittenUnit>` —— 带 `isol` / `init` / `medi` / `fina` / `control`（`Mvs` / `Nirugu`）位置标记的精确字形单元序列；严格遵循 `mongol-norm 0.5.0` 契约，不在带位置记录中输出显式 `Zwj`/`Zwnj`，由位置槽位与词内子链边界隐式表达连断关系；
   - **输出 2 (`FontShaper::shape_units`)**：`Vec<WrittenUnit>` —— 直接经 `mongol_norm::Shaper::canonical_positioned_units` 位置规则折叠的标准书面单元序列（与 `mongol_norm::Shaper::shape` 对齐）；
   - **输出 3 (`FontShaper::normalize_text`)**：标准 **UTN #57** 蒙古文 Unicode `String` —— 经 `normalize_positioned_written_units` 根据位置槽位自动隐式合成必要的 `ZWJ`/`ZWNJ`，同时原样保留空格、数字、标点符号以及中文、英文、西里尔文等混排文本，并支持词典中带显式 `ZWJ`（`U+200D`）的词缀词条（如 `‍ᠤᠨ`、`ᠪ‍`）。
3. **告别 SHA-256 的家族级四槽位可编辑配置 (`FontProfile`)**  
   针对同一厂商数十款字重/美术体共享同一套字形架构的特点，采用人类可读可改的 `*.profile.json`（每条 `units` 规则均具备 `isol`/`init`/`medi`/`fina` 四个非空位置槽位，彻底移除旧版 `Join` / `joining` 标记），支持 **4 级动态字形绑定**：
   - `glyph_names`（字形名称匹配，自动兼容 `uni1820.` 与 `u1820.` 等家族别名）；
   - `codepoints`（`cmap` 码位直连，专治 PUA 私用区、Z52 与老 ASCII 字体）；
   - `probes`（字符簇锚定的动态塑形探针 `ShapingProbe`，**原生通吃剥离了全部字形名的 `post v3.0` `.otf` / `.ttf` 黑盒字体**，如 Noto OTF、`DraftNew-Regular.otf`、`monbaiti.ttf`）；
   - `gid` 兜底与 `overrides` 单字体微调覆盖。
4. **多字体池错码筛查与整本词典语料投票 (`FontPool`)**  
   内置四维错码探针：缺字豆腐块（`NotDef`）、未消化的显式变体选择符虚线框（`VisibleFvs`）、词首/词中/词尾非预期连写齿断裂（`ChainPositionBreak`）与未映射笔墨字形（`UnmappedGlyph`）：
   - 单条文本判别（`FontPool::detect_text`）：自动区分 **`Exact`（零分歧共识或唯一无错码胜出）** 与 **`Ambiguous`（多字体均合法但字形分歧提醒）**；
   - `FontPool::detect_corpus` / `--corpus` 汇总整批语料的错码罚分。并列时 `winner_label` 沿用注册顺序。
   - `FontPool::infer_input` / `--infer` 从单词或段落推断可能的 Unicode 输入方案，保留合法歧义和并列候选。
5. **全字形审计预生成与本地交互式竖排标定台 (`init-map`)**  
   基于 `Shaper::shape_detailed_raw` 标准探针词库与全字体 `0..num_glyphs` 四分类对账（`audit_font_gids`），按 GID 严格升序一键生成家族 `*.profile.json` 与离线竖排 SVG 标定网页（2×2 四槽位编辑器、`localStorage` 实时自动保存、`⌘S` / `Ctrl+S` 拦截保存），并内置零外部依赖的 `127.0.0.1` 本地直写服务器（`--serve` / `--port`）。

---

## 内置家族配置与免字体直转器（Built-in Profiles & Shapers）

| 配置 ID | 实现方式 | 编码类别 | 规则数 | 说明与适配字体 |
| :--- | :--- | :--- | :---: | :--- |
| `utn57` | `profiles/utn57.profile.json` | `unicode` | 410 | 内置（`FontProfile::builtin_utn57()`）—— 适配 Noto Sans Mongolian v3.x（`.ttf` 及无字形名 `.otf`）、UTN #57 参考字体及 `mongfontbuilder` 字体 |
| `noto-1x` | `profiles/noto-1x.profile.json` | `unicode` | 521 | 内置、人工逐条核验（`FontProfile::builtin_noto_1x()`）—— 适配旧版 UTN #57 之前 Noto Sans Mongolian 1.x（已基于 `Noto Sans Mongolian` Version 1.04 uh 核验） |
| `baiti` | `profiles/baiti.profile.json` | `unicode` | 542 | 内置、人工逐条核验（`FontProfile::builtin_baiti()`）—— 适配微软 `Mongolian Baiti`（白体）家族（已基于 Win10/11 `v5.53` 无字形名版与 Win7 `v5.01` 具名版双重核验） |
| `menk-gb2010` | `profiles/menk-gb2010.profile.json` | `unicode` | 334 | 内置、人工逐条核验（`FontProfile::builtin_menk_gb2010()`）—— 适配蒙科立 GB/T 25914-2010 系列字体（已基于 `Menk Qagan Tig` v1.02 与 `MQG8103` v1.03 双重核验） |
| `delehi-gb2010` | `profiles/delehi-gb2010.profile.json` | `unicode` | 741 | 内置、人工逐条核验（`FontProfile::builtin_delehi_gb2010()`）—— 适配德力海 GB/T 25914-2010 系列字体（已基于 `Mongolian White` v1.1 / v1.2.0 OpenType `GSUB` 与 Apple `AAT/morx` 及无字形名 `post v3.0` `Mongolian Art` v1.00 核验） |
| `oyun-gb2010` | `profiles/oyun-gb2010.profile.json` | `unicode` | 643 | 内置、人工逐条核验（`FontProfile::builtin_oyun_gb2010()`）—— 适配奥云 GB/T 25914-2010 系列字体（已基于 `Oyun Qagan Tig` v1.020 核验） |
| `menk-pua` | 纯 Rust 代码直转（`src/menk_pua.rs`，免字体、免 JSON） | `pua` | 284 码位（`44` `MenkShape`） | 内置免字体塑形器（`FontShaper::builtin_menk_pua()` / `menk_word_to_utn57`）—— 蒙科立私用区 `U+E234..=U+E34F`（直接移植自 [`Satsrag/menk-to-utn57`](https://github.com/Satsrag/menk-to-utn57)） |
| `zcode`（`z52`） | 纯 Rust 代码直转（`src/zcode.rs`，免字体、免 JSON） | `z52` | 73 码位（`52` `ZCodeShape` + `21` 标点） | 内置免字体塑形器（`FontShaper::builtin_zcode()` / `zcode_word_to_utn57`）—— 1 对 1 ZCode/Z52 `U+1865..=U+18AA` 及 21 标点 `U+184F..=U+1863` |

内置 JSON 配置可通过 `FontProfile::builtin_by_id(id)` 或 CLI 参数 `--profile <id>` 加载；`menk-pua` 与 `zcode`（`z52`）则直接通过 `FontShaper::builtin_menk_pua()` / `FontShaper::builtin_zcode()`、`FontPool::push_menk_pua` / `FontPool::push_zcode` 或 CLI `--profile menk-pua|zcode|z52` / `--pool menk-pua|zcode|z52` **零字体文件、零 JSON 配置**运行。

---

## 四槽位家族配置结构（`forms` 与 `control`）

`FontProfile` 中的每条字母/合字映射（`kind: "units"`）均显式定义 **`isol`、`init`、`medi`、`fina` 四个非空位置槽位**（不再使用旧版单槽位 `units` + `Join` 开关）。塑形时 `FontShaper` 按 `Mvs` / `U+200C`（`ZWNJ`）切分子链、跨 `Nirugu` / `U+200D`（`ZWJ`）延续连写，并依当前字形的左右连接状态 `(connects_left, connects_right)` 精确择取对应槽位：

- **`kind: "units"`**：必填四槽位非空 `forms`（`isol` / `init` / `medi` / `fina`），槽位内仅允许带位置后缀的字母单元（如 `"Aa:isol"`、`"B:init A:fina"`），严格禁止写入 `Zwj`/`Zwnj` 或控制符（对齐 `mongol-norm 0.5.0`）。
- **`kind: "control"`**：非位置性结构控制符，必填 `control: "Mvs"` 或 `"Nirugu"`（牙床/甩尾 `Aa:isol` 前的冗余 `Mvs` 会自动规范化折叠；历史草稿中残留的 `"Zwnj"` 控制规则仅作为子链断连边界处理）。
- **`kind: "silent"` / `"visible_fvs"` / `"passthrough"` / `"not_def"`**：分别用于已消费的零宽辅助字形（生效 FVS、`zwj`、`zwnj`、`nirugu.extend`）、可见未消费 FVS 虚线圆圈、原样透传标点以及 `.notdef`。

```json
{
  "schema": "mongol-font-shaper-profile-v1",
  "id": "utn57",
  "encoding_class": "unicode",
  "language": "mn",
  "rules": [
    {
      "kind": "units",
      "forms": {
        "isol": "Aa:isol",
        "init": "Aa:isol",
        "medi": "Aa:fina",
        "fina": "Aa:fina"
      },
      "glyph_names": ["u1820.Aa.isol", "uni1820.Aa.isol"],
      "probes": [
        { "text": "ᠠᠨ᠎ᠠ", "glyph_index": 3, "cluster": 3, "end_cluster": 4 }
      ]
    },
    {
      "kind": "control",
      "control": "Mvs",
      "glyph_names": ["nnbsp"]
    },
    {
      "kind": "control",
      "control": "Nirugu",
      "glyph_names": ["nirugu"]
    },
    {
      "kind": "silent",
      "glyph_names": ["zwnj"]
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
# 1) 输出标准 UTN #57 蒙古文文本（默认格式 --format text）
mongol-font-shaper shape \
  -f tests/fonts/NotoSansMongolian-Regular.ttf \
  -p utn57 \
  "《ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠢᠴᠢᠭ》 — 传统蒙古文规范化"

# 2) 输出与 mongol-norm 一致的 WrittenUnit 序列（--format units）
mongol-font-shaper shape \
  -f tests/fonts/NotoSansMongolian-Regular.ttf \
  -p utn57 \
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

### 3. 多字体判别与整本词典投票 (`detect`)

```bash
# 单条文本多字体判别（含免字体的内置 menk-pua 与 zcode，及奥云/蒙科立/Baiti 多标准错码淘汰）
mongol-font-shaper detect \
  --pool "menk-pua" \
  --pool "zcode" \
  --pool "oyun2023=/path/to/OyunQaganTig.ttf:auto" \
  --pool "menk2010=/path/to/MQG8103.ttf:menk-gb2010" \
  --pool "baiti=/path/to/monbaiti.ttf:auto" \
  "ᠭᠡᠷ ᠲᠦ᠍"

# 整本词典或多行语料按错码统计排序
mongol-font-shaper detect \
  --corpus \
  --pool "utn57=tests/fonts/NotoSansMongolian-Regular.ttf:utn57" \
  --pool "oyun2023=/path/to/OyunQaganTig.ttf:auto" \
  --pool "menk2010=/path/to/MQG8103.ttf:menk-gb2010" \
  --pool "baiti=/path/to/monbaiti.ttf:auto" \
  -i "/path/to/corpus.txt"
```

#### 判别单词或段落的输入方案

请直接使用原始 Unicode 文本。给每个本地 Unicode 字体指定不同的标签。以下命令使用仓库里只有两个字形键的测试词表。

```bash
cargo run -- detect --infer --json \
  --pool "menk=fonts/menk-gb2010-qagan.ttf:menk-gb2010" \
  --pool "noto1=fonts/noto-v1.04.ttf:noto-1x" \
  --pool "noto3=tests/fonts/NotoSansMongolian-Regular.ttf:utn57" \
  --lexicon tests/fixtures/paired-shapes.txt "ᠰᠠᠶᠢᠬᠠᠨ ᠰᠠᠢᠢᠬᠠᠨ"
```

`--lexicon` 每行一个字形键，按大小写直接拼接标准 `WrittenUnit::as_str()` 名称。测试词表仅含 `SAIIAAAA` 和 `SAYIAAAA`。第一个词的两种读法均保留，第二个词支持 Menk 和 Noto 1.x 并列。实际使用时可用 `--menk-words /path/to/word.txt` 替换 `--lexicon …`，由内置塑形器在本机读取每行一个词的蒙科立 PUA 词典，跳过混排、空行和错码。词表只看是否收录，重复行不代表使用频率。省略两个词表选项时只用塑形诊断。

Rust 调用为 `pool.infer_input(text, &lexicon)?`。可以用 `menk_pua_lexicon(&std::fs::read_to_string(path)?)?` 构建词表、自备字形键集合，或传入空的 `ShapeLexicon::new()`。字体池和词表都可以复用。

- 每个不同的原词在各 Unicode 候选下只塑形一次。标点和其他文字划分边界，保留变体选择符、MVS、NNBSP、Nirugu 和连断控制符。`byte_offsets` 记录所有出现位置的 UTF-8 字节偏移。`outcomes` 按字形键和规范化文本分组，保留未收录的合法读法及每组的全部候选。
- 每组至少有一个零错码结果。仅有连写位置告警的候选，若字形键和规范化文本都与零错码结果相同，仍保留在该组并标注 `joining_warnings`。缺字或可见变体符仍会排除对应候选。
- 每词支持词表命中的所有组，全部未命中时支持所有保留组。若存在映射或规范化缺口（`coverage_gap`）、全部失败或全体同等，则该词不计票。往返转换成功、同形字体数量和注册顺序都不加分。
- `rankings` 按支持词数排序。`informative` 时 `supported_labels` 列出得到所有有效线索支持的方案，可能并列。`ambiguous` 表示多个结果无法取舍，或各词证据冲突（`conflicting_evidence`），可能涉及方案混用、词表缺项或字体配置问题。`no_evidence` 表示结果一致、无法解读或没有蒙文。后两种状态均不推荐方案。结果取决于候选和词表，无法据此确认作者实际使用的字体。
- 一个字形键命中词典时，仍可能有多套方案并列。即使只剩一个候选，也无法确认录入来源。对单独无法取舍的词，`context_labels` 标出**假设整段使用同一方案**时其他词支持的候选，不改写原文，也不重复计票。

### 4. 字体结构体检、全字形审计与可视化标定台 (`inspect` & `init-map`)

```bash
# 检查字体 SFNT 表、具名字形比例、PUA 码位区间与自动推断的编码类别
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
> - **2×2 四槽位编辑器**：直接在网页内编辑非空 `isol` / `init` / `medi` / `fina` 四槽位，或切换为 `control`（`Mvs` / `Nirugu`）、`silent`、`visible_fvs`、`passthrough`、`not_def` 规则（已移除旧版 `Join` 控件）。
> - **`localStorage` 实时自动保存与 `⌘S` / `Ctrl+S` 拦截**：所有修改即时缓存至 `localStorage`（`mongol-font-shaper:calib:v2:<id>`）并在重新打开时恢复；全局拦截 `⌘S` / `Ctrl+S` 防止浏览器误存静态网页，内置不跳页的 WebView 安全 JSON 复制/导入弹窗与适配 macOS WebKit `file://` 的 `data:` URI 文件下载。
> - **零依赖本地直写服务（`--serve` / `--port`）**：`CalibrationServer` 仅监听回环地址 `127.0.0.1`（默认端口 `7878`，传 `0` 自动分配空闲端口），内置 nonce CSP 与 CSRF/Host/Origin 校验；网页内按 `⌘S` 即可原子写入 `*.profile.json`、伴生 `*.state.json` 快照及可选的静态 `--html` 文件，重启服务时自动从已有 `*.profile.json` 续接标定进度。

---

## Rust 库调用示例

```rust
use mongol_font_shaper::{DetectionStatus, FontPool, FontProfile, FontShaper};

fn main() -> Result<(), mongol_font_shaper::Error> {
    // 加载内置家族配置（`builtin_utn57()`、`builtin_noto_1x()`、`builtin_baiti()`、`builtin_menk_gb2010()`、`builtin_delehi_gb2010()`、`builtin_oyun_gb2010()` 或 `builtin_by_id(...)`）与外部字体文件
    let profile = FontProfile::builtin_utn57();
    let shaper = FontShaper::from_path("tests/fonts/NotoSansMongolian-Regular.ttf", 0, &profile)?;

    // 1. 带位置字形单元 (PositionedWrittenUnit)
    let pos = shaper.shape_positioned("ᠮᠣᠩᠭᠣᠯ ᠤᠨ")?;
    assert!(pos.diagnostics.is_clean());

    // 2. 标准字形单元 (Canonical WrittenUnit)
    let units = shaper.shape_units("ᠮᠣᠩᠭᠣᠯ ᠤᠨ")?;
    println!("Units: {:?}", units.value);

    // 3. 标准 UTN #57 文本（保留汉英标点透传）
    let text = shaper.normalize_text("《ᠮᠣᠩᠭᠣᠯ ᠤᠨ ᠪᠢᠴᠢᠭ》 — UTN #57")?;
    println!("UTN #57: {}", text.value);

    // 多字体池判别（含免字体、免 JSON 的内置蒙科立私用区 menk-pua 与 zcode）
    let mut pool = FontPool::new();
    pool.push("utn57", shaper);
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");
    let detected = pool.detect_text("ᠮᠣᠩᠭᠣᠯ")?;
    assert_eq!(detected.status, DetectionStatus::Exact);

    Ok(())
}
```

---

## 版权合规与数据隔离规范

1. **开源代码与功能性 JSON 配置（`MIT`）**：仓库内的所有 Rust 源代码及 `profiles/*.json` 家族映射配置仅记录字形名称/探针到 `WrittenUnit` 的功能性映射规则，**不含任何字体曲线轮廓、字形点阵或商业二进制数据**，采用 [MIT License](./LICENSE) 发布。
2. **开源测试字体（`SIL OFL-1.1`）**：`tests/fonts/NotoSansMongolian-Regular.ttf` 遵循 [SIL Open Font License 1.1](./tests/fonts/OFL.txt) 随自动化测试提供。
3. **商业字体与轮廓标定页严格本地隔离**：本地收集的第三方商业字体（`fonts/`）以及包含 SVG 矢量轮廓预览的离线标定网页（`var/`）均已在 `.gitignore` 中严格屏蔽，**严禁提交或分发任何受版权保护的第三方字体文件及轮廓网页**。
