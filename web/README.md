# mongol-font-shaper Web Workbench (`web/`)

A self-contained, pure-frontend WebAssembly (`wasm32-unknown-unknown`) interactive workbench for **`ShaperPool`** multi-font Traditional Mongolian word-by-word shape convergence and **`ShapeLexicon`** disambiguation.

纯前端 WebAssembly（`wasm32-unknown-unknown`）传统蒙古文多字体逐词字形收敛（**`ShaperPool`**）与内置词形消歧（**`ShapeLexicon`**）交互式工作台。所有字体解析、OpenType/AAT 塑形、多引擎逐词收敛与 `IndexedDB` 缓存均 100% 在浏览器本地运行，任何字体与文本均不上传网络。

---

## Highlights / 核心特性

- **4 Out-of-the-Box Built-in Engines / 开箱即用内置 4 引擎**:
  1. `utn57` (`Shaper::builtin_utn57()`, displayed with bundled SIL OFL-1.1 `hudum.otf`);
  2. `noto-1x` (bundled SIL OFL-1.1 `NotoSansMongolian-v1.04.ttf` + `FontProfile::builtin_noto_1x()`);
  3. `menk-pua` (`Shaper::builtin_menk_pua()`, Menksoft PUA `U+E234..=U+E34F`);
  4. `zcode` (`Shaper::builtin_zcode()`, ZCode / Z52 `U+1865..=U+18AA`).
- **Drag-and-Drop Font Files or Entire Folders + `IndexedDB` Cache / 拖放字体文件或整个文件夹并持久化缓存**:
  - Drag `.ttf` / `.otf` / `.ttc` files or an entire nested `fonts/` directory onto the page (handles >100 entries cleanly via recursive `DirectoryReader.readEntries()`), or use the file/folder buttons.
  - Automatically inspects OpenType `name`/`cmap`/layout tables in WASM, skips non-Unicode Hudum fonts (pure PUA, pure Z52, Latin-mapped, or non-Mongolian fonts) with clear bilingual notices, auto-matches `menk-gb2010` / `delehi-gb2010` / `oyun-gb2010` / `baiti` / `noto-1x` / `auto`, prefers White / Qagan / Regular primary weights on multi-weight folders, registers each font in `document.fonts`, and persists everything in browser `IndexedDB` across reloads.
- **Live `ShapeLexicon` Toggle & Input Font Binding / 实时词库消歧对比与输入字体同步绑定**:
  - Toggle the built-in `ShapeLexicon` (`62,880` word shapes + `35` UTN #57 nominal particles) ON/OFF live to inspect exact words where lexicon disambiguation resolves ambiguity or flips primary shapes.
  - Bind any bundled or imported `@font-face` directly to both the input `<textarea>` and the raw vertical Mongolian preview (`writing-mode: vertical-lr; white-space: pre-line`).
- **Word-by-Word Interactive Inspector & Per-Engine Matrix / 逐词检视器与多引擎对照矩阵**:
  - Click any converged vertical word token to inspect its raw `U+XXXX` + control-character breakdown, primary vs alternative canonical shapes rendered vertically side-by-side in `Hudum`, `ShapeLexicon` match tier, and a full per-engine `ShaperPool` comparison table with authentic per-font vertical rendering and defect diagnostics.

---

## Build & Run Locally / 本地构建与启动

Prerequisites / 环境要求:
- Stable Rust (`1.85+`) with `wasm32-unknown-unknown` target
- `wasm-bindgen-cli` (`=0.2.125`)
- Python 3 (for static HTTP serving on `127.0.0.1`)

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.125 --locked
```

Build `web/public/pkg/` from the repository root / 在仓库根目录编译 WASM 产物:

```sh
sh web/build.sh
```

Serve `web/public/` locally on `http://127.0.0.1:4174` / 启动本地静态服务:

```sh
npm --prefix web run serve
# or build + serve together / 或一键编译并启动:
npm --prefix web run dev
```

Deploy by hosting `web/public/` (including generated `web/public/pkg/` and `web/public/fonts/`) on any static file host that serves `.wasm` with `application/wasm`. Opening `index.html` directly via `file://` is not supported by browser ES module + WASM security policies.

---

## Bundled Font Licensing / 内置字体版权说明

Only royalty-free **SIL Open Font License 1.1 (OFL-1.1)** fonts exist in `web/public/fonts/`:
- `hudum.otf` — unstripped UTN #57 display `@font-face` built from `Kushim-Jiang/mongolian` (`mongfontbuilder`, Noto outlines under SIL OFL-1.1, shaping rules under MIT);
- `NotoSansMongolian-v1.04.ttf` — Google `Noto Sans Mongolian` Version 1.04 uh under SIL OFL-1.1.

See [`public/fonts/NOTICE.txt`](./public/fonts/NOTICE.txt), [`public/fonts/OFL.txt`](./public/fonts/OFL.txt), and [`public/fonts/mongfontbuilder-LICENSE.txt`](./public/fonts/mongfontbuilder-LICENSE.txt) for complete copyright notices, SHA-256 checksums, and license texts.
