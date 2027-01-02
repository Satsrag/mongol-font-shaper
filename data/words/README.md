# Built-in Canonical Mongolian Shape Wordlists (`data/words/*.txt`)
# 内置标准蒙古文字形词表（`data/words/*.txt`）

## Overview / 概览

This directory contains **62,880** pure single-word canonical Mongolian `WrittenUnit` shapes partitioned across **31** per-initial shard files (`*.txt`), paired with the sibling UTN #57 nominal particle table [`../particles.txt`](../particles.txt) (**35** unique canonical particle shapes).

When the default `lexicon` Cargo feature is enabled, the zero-dependency [`build.rs`](../../build.rs) script reads only the `*.txt` shard files in this directory together with `../particles.txt` and packs them at compile time into a compact zero-copy binary index (`$OUT_DIR/shape_lexicon.bin`) powering `ShapeLexicon::builtin()`.

本目录包含按首字形分片的 **31** 个纯单词词形文件（`*.txt`，共 **62,880** 条），并与同级 UTN #57 附着助词表 [`../particles.txt`](../particles.txt)（**35** 条标准助词字形）配合使用。启用默认 `lexicon` 特性时，零依赖的 [`build.rs`](../../build.rs) 在编译期仅扫描本目录下的 `*.txt` 文件与 `../particles.txt`，将其打包为 `$OUT_DIR/shape_lexicon.bin` 供 `ShapeLexicon::builtin()` 零拷贝查询。

---

## Line Format / 行格式（`<shape>\t<preview>`）

Every entry uses a two-column tab-separated layout (`<shape>\t<preview>`), sorted deterministically within each file:

每条词项采用以单个 ASCII 制表符（`<TAB>`）分隔的两列格式，各分片文件内按第一列有序去重排列：

```text
M+O+A+G+N+N+O+L	ᠮᠣᠠᠭ᠌ᠨ᠋ᠨ᠋ᠣᠯ
T+A+L+Mvs+Aa	ᠲᠠᠯ᠎ᠠ
```

- **Column 1 (`<shape>`)** — Authoritative `+`-joined `WrittenUnit` names matching `Shaper::shape_units_str()` (e.g. `T+A+L+Mvs+Aa`). This is the **only** column parsed by `build.rs`.
- **Column 2 (`<preview>`, optional)** — `<TAB>`-separated `mongol-norm` normalized Unicode Mongolian string provided purely as a visual rendering preview in editors and diffs. Automated tests (`cargo test`) verify every single line across all 31 word shards and `../particles.txt` so Column 2 cannot drift out of sync with Column 1.
- Blank lines and `#`-prefixed comment lines are ignored. Hand-added lines with only Column 1 (`<shape>`) also compile cleanly in `build.rs`.

- **第一列（`<shape>`）**：以 `+` 连接的标准 `WrittenUnit` 名称序列（与 `Shaper::shape_units_str()` 一致），是 `build.rs` 唯一读取的权威键值。
- **第二列（`<preview>`，可选）**：以 `<TAB>` 分隔的 `mongol-norm` 规范化蒙古文文本，仅用于编辑器与 Git Diff 中的视觉渲染预览；`cargo test` 会逐行校验全部 31 个单词分片及 `../particles.txt` 的两列往返一致性，防止手工编辑漂移。
- 空行与 `#` 开头注释行会被忽略；仅填写第一列 `<shape>` 的行同样可被 `build.rs` 正常编译。

---

## Sharding Convention / 分片规则

Words are partitioned by their leading `WrittenUnit` (`b.txt`..`z.txt`) so individual files stay compact and diff-friendly. High-volume `A`-initial words are further subdivided by their second (and third) `WrittenUnit`:

词表按首个 `WrittenUnit` 划分至对应小写文件名（`b.txt`..`z.txt`），其中数量最多的 `A` 开头词按后续单元细分为 5 组：

| Shard | Pattern / 起始字形模式 |
| :--- | :--- |
| `aa.txt` | `A+A...`, `A+Aa...`, or standalone `Aa...` |
| `ai.txt` | `A+I...` |
| `ao.txt` | `A+O...` (not followed by `I`) |
| `aoi.txt` | `A+O+I...` |
| `a.txt` | Remaining `A`-initial words (`A` + consonant or lone `A`) |
| `<unit>.txt` | All other leading `WrittenUnit`s (`b.txt`, `ch.txt`, `g.txt`, `h.txt`, `hx.txt`, `k2.txt`, `s.txt`, `sh.txt`, `t.txt`, etc.) |

`build.rs` merges and deduplicates all `data/words/*.txt` files at compile time regardless of shard placement.

`build.rs` 在编译期会自动合并并去重所有 `data/words/*.txt` 文件。

---

## Inclusion Rules / 收录规范

1. **Pure complete single words & intrinsic chachlag words only / 仅收录完整单词与固有隔音尾词**  
   Keep only standalone words and intrinsic `…+Mvs+Aa` chachlag words (such as `T+A+L+Mvs+Aa`).
2. **No `NNBSP`-joined compounds or stem+particle forms / 不收录 `NNBSP` 连接的复合词或词干+后缀组合**  
   `Mvs`-joined forms are matched dynamically at runtime by `ShapeLexicon::matches()` with two-level priority (`word + Mvs + particle` prioritized over `word + Mvs + word`).
3. **No `Nirugu`, `ZWJ`, or `ZWNJ` affix/stem fragments / 不收录带延音符或连接符的词缀/词干片段**  
   Do not add grammar fragments containing `Nirugu` (`᠊`), `ZWJ`, or `ZWNJ`. Calligraphic spine-stretching `Nirugu` strictly inside a word (e.g. `ᠡ᠊ᠨᠳᠡ`) is ignored automatically during lookup, while leading/trailing `Nirugu` affix edges are rejected.
4. **UTN #57 nominal particles belong in `../particles.txt` / UTN #57 附着助词归入 `../particles.txt`**  
   Post-`Mvs` reshaped particles and standalone particles defined by UTN #57 Particle Mapping live in [`../particles.txt`](../particles.txt). Non-particle suffixes whose shape does not change after `Mvs` (such as ` ᠪᠠᠷ`, ` ᠲᠠᠢ`, ` ᠨᠠᠷ`, ` ᠯᠤᠭ᠎ᠠ`) keep their ordinary word forms in `data/words/*.txt`.
