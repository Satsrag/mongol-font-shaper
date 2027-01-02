const $ = (id) => document.getElementById(id);

const USER_PROFILES = [
  { id: "menk-gb2010", label: "menk-gb2010 (蒙科立 2010)" },
  { id: "delehi-gb2010", label: "delehi-gb2010 (德力海 2010)" },
  { id: "oyun-gb2010", label: "oyun-gb2010 (奥云 2010)" },
  { id: "baiti", label: "baiti (微软白体)" },
  { id: "noto-1x", label: "noto-1x (Noto 1.x)" },
  { id: "auto", label: "auto (自动探针推断)" },
];

const SAMPLE_PRESETS = {
  menk2010: {
    label: "蒙科立 GB2010",
    text: "ᠮᠣᠩᠭᠣᠯ\u202Fᠤᠨ ᠰᠠᠶᠢᠨ ᠵᠦᠶᠯ ᠦᠶᠯᠡ ᠬᠠᠸᠳᠠᠰᠤ",
  },
  delehi2010: {
    label: "德力海 GB2010",
    text: "ᠪᠠᠢᠳᠠᠯ ᠵᠢᠱᠢᠶᠡᠯᠡᠪᠡᠯ ᠥᠭ\u180Dᠬᠦ",
  },
  baiti: {
    label: "微软白体 Baiti",
    text: "ᠮᠣᠩᠭᠣᠯ\u202Fᠤᠨ ᠪᠠᠶᠢᠭᠤᠯᠤᠯᠲᠠ\u202Fᠶᠢᠨ ᠦᠨᠳᠦᠰᠦᠨ ᠬᠠᠤᠯᠢ ᠳᠦᠷᠢᠮ",
  },
  utn57: {
    label: "UTN #57 标准",
    text: "ᠨᠠᠮᠤᠨ ᠪᠠᠶ\u180Bᠢᠭᠤᠯᠤᠯᠲᠠᠶᠢᠨ ᠮᠣᠩᠭᠣᠯ\u202Fᠤᠨ ᠪᠢᠴᠢᠭ",
  },
  mixed: {
    label: "多标准/多编码混排",
    text:
      "ᠮᠣᠩᠭᠣᠯ\u202Fᠤᠨ ᠰᠠᠶᠢᠨ ᠬᠠᠸᠳᠠᠰᠤ ᠂ ᠪᠠᠢᠳᠠᠯ ᠥᠭ\u180Dᠬᠦ ᠂ " +
      "\uE2F1\uE291\uE2BD\uE2D9\uE291\uE2F9\uE263\uE291\uE2B5 " +
      "\u188C\u186D\u186A\u188A\u1871\u1871\u186D\u1890",
  },
};

const DB_NAME = "mongol-font-shaper-workbench-v1";
const DB_VERSION = 1;
const STORE_FONTS = "imported_fonts";
const VSIZE_OPTIONS = ["18", "22", "26", "30"];

let workbench = null;
let engines = [];
let analysis = null;
let lastAnalyzedText = null;
let selectedWordIndex = 0;
let selectedInputFontFamily = "Hudum";
let verticalFontSize = "22";
let composing = false;
let calcTimer = null;
let clearConfirmArmed = false;
let clearConfirmTimer = null;
let nextOrderCounter = 1;

// Manual candidate overrides: Map<wordIndex, { spanKey: string, unitsStr: string }>
const manualOverrides = new Map();

// Fast O(1) cross-pane token lookup arrays for synchronized hover & selection
let rawWordTokenEls = [];
let convWordTokenEls = [];

// Floating Candidate Picker Popover state
let activePopoverWordIndex = null;
let activePopoverAnchorEl = null;

// Bidirectional scroll sync re-entrancy guard
let scrollSyncLeader = null;
let scrollSyncTimer = null;

const registeredFontFaces = new Set(["Hudum", "NotoSansMongolian1x"]);
const inMemoryFontBytes = new Map();

// ============================================================================
// Safe DOM Helper (Zero innerHTML / outerHTML)
// ============================================================================

function createEl(tag, opts = {}, ...children) {
  const node = document.createElement(tag);
  if (opts.className) node.className = opts.className;
  if (opts.text !== undefined) node.textContent = opts.text;
  if (opts.title) node.title = opts.title;
  if (opts.lang) node.lang = opts.lang;
  if (opts.type) node.type = opts.type;
  if (opts.value !== undefined) node.value = opts.value;
  if (opts.hidden !== undefined) node.hidden = opts.hidden;
  if (opts.disabled !== undefined) node.disabled = opts.disabled;
  if (opts.attrs) {
    for (const [k, v] of Object.entries(opts.attrs)) {
      if (v !== undefined && v !== null) {
        node.setAttribute(k, String(v));
      }
    }
  }
  for (const child of children) {
    if (child !== null && child !== undefined && child !== false) {
      node.append(child);
    }
  }
  return node;
}

// ============================================================================
// IndexedDB Persistence for Imported Fonts
// ============================================================================

function openWorkbenchDb() {
  return new Promise((resolve, reject) => {
    if (!("indexedDB" in window)) {
      resolve(null);
      return;
    }
    const req = window.indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_FONTS)) {
        db.createObjectStore(STORE_FONTS, { keyPath: "id" });
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function idbGetAllFonts() {
  try {
    const db = await openWorkbenchDb();
    if (!db) return [];
    return await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FONTS, "readonly");
      const req = tx.objectStore(STORE_FONTS).getAll();
      req.onsuccess = () => {
        const list = Array.isArray(req.result) ? req.result : [];
        list.sort((a, b) => (a.order || 0) - (b.order || 0));
        resolve(list);
      };
      req.onerror = () => reject(req.error);
    });
  } catch {
    return [];
  }
}

async function idbPutFontRecord(record) {
  try {
    const db = await openWorkbenchDb();
    if (!db) return;
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FONTS, "readwrite");
      tx.objectStore(STORE_FONTS).put(record);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
    });
  } catch {
    // Non-fatal in quota-restricted contexts
  }
}

async function idbUpdateFontMeta(id, patch) {
  try {
    const db = await openWorkbenchDb();
    if (!db) return;
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FONTS, "readwrite");
      const store = tx.objectStore(STORE_FONTS);
      const getReq = store.get(id);
      getReq.onsuccess = () => {
        if (getReq.result) {
          store.put({ ...getReq.result, ...patch });
        }
      };
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
    });
  } catch {
    // Ignore IDB update failure
  }
}

async function idbDeleteFont(id) {
  try {
    const db = await openWorkbenchDb();
    if (!db) return;
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FONTS, "readwrite");
      tx.objectStore(STORE_FONTS).delete(id);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
    });
  } catch {
    // Ignore IDB delete failure
  }
}

async function idbClearAllFonts() {
  try {
    const db = await openWorkbenchDb();
    if (!db) return;
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FONTS, "readwrite");
      tx.objectStore(STORE_FONTS).clear();
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
    });
  } catch {
    // Ignore IDB clear failure
  }
}

// ============================================================================
// Dynamic @font-face Registration, Input Font Binding & Vertical Font Size
// ============================================================================

async function registerFontFaceInDocument(cssFamily, uint8Bytes) {
  if (!cssFamily || registeredFontFaces.has(cssFamily)) return;
  try {
    const bufferCopy = uint8Bytes.slice().buffer;
    const face = new FontFace(cssFamily, bufferCopy);
    const loaded = await face.load();
    document.fonts.add(loaded);
    registeredFontFaces.add(cssFamily);
  } catch {
    // Some experimental SFNT files may be rejected by browser OTS sanitizer while still
    // shaping cleanly in pure-Rust harfrust WASM.
  }
}

function getFontDisplayName(cssFamily) {
  if (cssFamily === "Hudum") return "Hudum (UTN #57)";
  if (cssFamily === "NotoSansMongolian1x") return "Noto Sans Mongolian 1.04";
  const found = engines.find((e) => e.css_font_family === cssFamily);
  return found ? `${found.label} (${found.profile_id})` : "Hudum (UTN #57)";
}

function applyInputFontBinding() {
  const validFamilies = new Set([
    "Hudum",
    "NotoSansMongolian1x",
    ...engines.filter((e) => !e.builtin).map((e) => e.css_font_family),
  ]);
  if (!validFamilies.has(selectedInputFontFamily)) {
    selectedInputFontFamily = "Hudum";
  }

  const stack = `"${selectedInputFontFamily}", "Hudum", "PingFang SC", sans-serif`;
  // Bind selected font to BOTH the input textarea AND the raw vertical input preview (MEMORY.md rule).
  $("input").style.fontFamily = stack;
  $("raw-vertical-preview").style.fontFamily = stack;
  $("insp-raw-vertical").style.fontFamily = stack;

  const display = getFontDisplayName(selectedInputFontFamily);
  $("active-input-font-tag").textContent = `FONT: ${display}`;
  $("raw-preview-font-name").textContent = display;
  $("insp-raw-font-caption").textContent = display;

  const select = $("input-font-select");
  if (select.value !== selectedInputFontFamily) {
    select.value = selectedInputFontFamily;
  }
}

function applyVerticalFontSize(sizeStr) {
  if (!VSIZE_OPTIONS.includes(sizeStr)) return;
  verticalFontSize = sizeStr;
  for (const paneId of ["raw-vertical-preview", "converged-word-stream"]) {
    const el = $(paneId);
    for (const s of VSIZE_OPTIONS) {
      el.classList.toggle(`v-size-${s}`, s === sizeStr);
    }
  }
  document.querySelectorAll("[data-vsize]").forEach((btn) => {
    btn.classList.toggle("active-vsize", btn.dataset.vsize === sizeStr);
  });
  try {
    window.localStorage.setItem("mfs:vsize", sizeStr);
  } catch {
    // Ignore storage error
  }
  syncPaneScrollPosition($("raw-vertical-scroll"), $("converged-vertical-scroll"));
  if (activePopoverWordIndex !== null && activePopoverAnchorEl) {
    positionCandidatePopover(activePopoverAnchorEl);
  }
}

function rebuildInputFontSelect() {
  const select = $("input-font-select");
  const options = [
    createEl("option", {
      value: "Hudum",
      text: "Hudum (UTN #57 标准参考字体)",
    }),
    createEl("option", {
      value: "NotoSansMongolian1x",
      text: "Noto Sans Mongolian 1.04 (旧版 1.x)",
    }),
  ];

  for (const eng of engines) {
    if (eng.builtin) continue;
    options.push(
      createEl("option", {
        value: eng.css_font_family,
        text: `${eng.label} (${eng.filename}) [${eng.profile_id}]`,
      })
    );
  }

  select.replaceChildren(...options);
  applyInputFontBinding();
}

// ============================================================================
// Bidirectional Synchronized Vertical Pane Scrolling
// ============================================================================

function syncPaneScrollPosition(source, target) {
  if (!source || !target) return;
  const srcMax = source.scrollWidth - source.clientWidth;
  const dstMax = target.scrollWidth - target.clientWidth;
  if (srcMax <= 0 || dstMax <= 0) {
    target.scrollLeft = 0;
    return;
  }
  if (Math.abs(srcMax - dstMax) <= 8) {
    target.scrollLeft = Math.max(0, Math.min(dstMax, source.scrollLeft));
  } else {
    const ratio = source.scrollLeft / srcMax;
    target.scrollLeft = ratio * dstMax;
  }
}

function wireBidirectionalScrollSync() {
  const rawScroll = $("raw-vertical-scroll");
  const convScroll = $("converged-vertical-scroll");

  const handleScroll = (source, target) => {
    if (scrollSyncLeader && scrollSyncLeader !== source) {
      return;
    }
    scrollSyncLeader = source;
    if (scrollSyncTimer) clearTimeout(scrollSyncTimer);
    syncPaneScrollPosition(source, target);
    if (activePopoverWordIndex !== null && activePopoverAnchorEl) {
      updatePopoverOnScroll();
    }
    scrollSyncTimer = setTimeout(() => {
      scrollSyncLeader = null;
    }, 100);
  };

  rawScroll.addEventListener("scroll", () => handleScroll(rawScroll, convScroll), {
    passive: true,
  });
  convScroll.addEventListener("scroll", () => handleScroll(convScroll, rawScroll), {
    passive: true,
  });

  // Translate pure vertical mouse-wheel movement into horizontal column scroll when the pane
  // is horizontally scrollable and not at its edge (never traps page scroll at left/right edge).
  for (const paneScroll of [rawScroll, convScroll]) {
    paneScroll.addEventListener(
      "wheel",
      (ev) => {
        if (Math.abs(ev.deltaY) <= Math.abs(ev.deltaX)) return;
        const max = paneScroll.scrollWidth - paneScroll.clientWidth;
        if (max <= 1) return;
        const canScrollLeft = ev.deltaY < 0 && paneScroll.scrollLeft > 0;
        const canScrollRight = ev.deltaY > 0 && paneScroll.scrollLeft < max - 1;
        if (canScrollLeft || canScrollRight) {
          ev.preventDefault();
          paneScroll.scrollLeft += ev.deltaY;
        }
      },
      { passive: false }
    );
  }
}

// ============================================================================
// Drag-and-Drop Recursive File / Folder Traversal (Chromium >100 Entry Safe)
// ============================================================================

function isFontExtension(name) {
  return /\.(ttf|otf|ttc)$/i.test(name);
}

function isIgnorableSystemFile(name) {
  const base = name.split(/[/\\]/).pop() || "";
  return base === ".DS_Store" || base.startsWith("._");
}

async function readAllDirectoryEntries(dirReader) {
  const all = [];
  while (true) {
    const batch = await new Promise((resolve, reject) => {
      dirReader.readEntries(resolve, reject);
    });
    if (!batch || batch.length === 0) break;
    all.push(...batch);
  }
  return all;
}

async function collectFilesFromEntry(entry, outFiles) {
  if (!entry) return;
  if (entry.isFile) {
    if (!isFontExtension(entry.name) || isIgnorableSystemFile(entry.name)) {
      return;
    }
    try {
      const file = await new Promise((resolve, reject) => {
        entry.file(resolve, reject);
      });
      if (file) outFiles.push(file);
    } catch {
      // Skip unreadable file entry
    }
    return;
  }
  if (entry.isDirectory) {
    try {
      const reader = entry.createReader();
      const children = await readAllDirectoryEntries(reader);
      children.sort((a, b) => a.name.localeCompare(b.name));
      for (const child of children) {
        await collectFilesFromEntry(child, outFiles);
      }
    } catch {
      // Skip unreadable directory
    }
  }
}

async function extractFontFilesFromDropEvent(event) {
  const dt = event.dataTransfer;
  if (!dt) return [];

  const collected = [];
  if (dt.items && dt.items.length > 0) {
    const entries = [];
    for (const item of Array.from(dt.items)) {
      if (typeof item.webkitGetAsEntry === "function") {
        const entry = item.webkitGetAsEntry();
        if (entry) entries.push(entry);
      }
    }
    if (entries.length > 0) {
      for (const entry of entries) {
        await collectFilesFromEntry(entry, collected);
      }
      if (collected.length > 0) return collected;
    }
  }

  return Array.from(dt.files || []).filter(
    (f) => isFontExtension(f.name) && !isIgnorableSystemFile(f.name)
  );
}

// ============================================================================
// Font Import Pipeline & Pool UI Rendering
// ============================================================================

function showImportFeedback(summaryText, detailLines) {
  const box = $("import-feedback");
  $("import-feedback-summary").textContent = summaryText;
  const detailsEl = $("import-feedback-details");
  const listEl = $("import-feedback-list");

  if (detailLines && detailLines.length > 0) {
    $("import-feedback-details-summary").textContent =
      `查看导入与跳过明细（共 ${detailLines.length} 项）`;
    const items = detailLines.map((line) => createEl("li", { text: line }));
    listEl.replaceChildren(...items);
    detailsEl.hidden = false;
  } else {
    listEl.replaceChildren();
    detailsEl.hidden = true;
  }
  box.hidden = false;
}

async function handleFontFilesImport(fileList) {
  if (!workbench) return;
  const candidateFiles = Array.from(fileList || []).filter(
    (f) => isFontExtension(f.name) && !isIgnorableSystemFile(f.name)
  );

  if (candidateFiles.length === 0) {
    showImportFeedback(
      "未检测到 .ttf / .otf / .ttc 字体文件（非字体文件已自动忽略）。",
      []
    );
    return;
  }

  candidateFiles.sort((a, b) => a.name.localeCompare(b.name));
  showImportFeedback(`正在解析并编译 ${candidateFiles.length} 个字体文件…`, []);

  const newlyImportedIds = [];
  const detailLines = [];
  let skippedNonHudumCount = 0;
  let duplicateCount = 0;
  let errorCount = 0;

  for (const file of candidateFiles) {
    let bytes;
    try {
      const ab = await file.arrayBuffer();
      bytes = new Uint8Array(ab);
    } catch {
      errorCount += 1;
      detailLines.push(`${file.name} — 读取文件失败`);
      continue;
    }

    const rawJson = workbench.import_font(file.name, bytes, undefined, undefined);
    const outcome = JSON.parse(rawJson);

    if (outcome.status === "imported" && outcome.engine) {
      const eng = outcome.engine;
      newlyImportedIds.push(eng.id);
      inMemoryFontBytes.set(eng.id, bytes);
      await registerFontFaceInDocument(eng.css_font_family, bytes);
      detailLines.push(`✓ ${file.name} → ${eng.label} [${eng.profile_id}]`);
    } else if (outcome.status === "duplicate") {
      duplicateCount += 1;
      detailLines.push(`• ${file.name} — ${outcome.message_zh}`);
    } else if (outcome.status === "skipped") {
      skippedNonHudumCount += 1;
      detailLines.push(`⊘ ${file.name} — ${outcome.message_zh}`);
    } else {
      errorCount += 1;
      detailLines.push(`✕ ${file.name} — ${outcome.message_zh}`);
    }
  }

  if (newlyImportedIds.length > 0) {
    const updatedJson = workbench.apply_batch_enable_policy(
      JSON.stringify({ ids: newlyImportedIds })
    );
    engines = JSON.parse(updatedJson);

    const newSet = new Set(newlyImportedIds);
    for (const eng of engines) {
      if (!eng.builtin && newSet.has(eng.id)) {
        const bytes = inMemoryFontBytes.get(eng.id);
        if (bytes) {
          const order = nextOrderCounter++;
          await idbPutFontRecord({
            id: eng.id,
            filename: eng.filename,
            bytes,
            profileId: eng.profile_id,
            enabled: eng.enabled,
            order,
          });
        }
      }
    }
  } else {
    engines = JSON.parse(workbench.list_engines_json());
  }

  const enabledNewCount = engines.filter(
    (e) => newlyImportedIds.includes(e.id) && e.enabled
  ).length;

  const parts = [];
  if (newlyImportedIds.length > 0) {
    if (newlyImportedIds.length > enabledNewCount) {
      parts.push(
        `成功导入 ${newlyImportedIds.length} 款 Unicode 胡都木字体（已优选启用 ${enabledNewCount} 款白体/常规主字重，其余同族字重可一键开启）`
      );
    } else {
      parts.push(`成功导入并启用 ${newlyImportedIds.length} 款 Unicode 胡都木字体`);
    }
  }
  if (skippedNonHudumCount > 0) {
    parts.push(
      `跳过 ${skippedNonHudumCount} 款非 Unicode 胡都木字体（私用区/ZCode 已由内置引擎覆盖）`
    );
  }
  if (duplicateCount > 0) {
    parts.push(`跳过 ${duplicateCount} 款重复字体`);
  }
  if (errorCount > 0) {
    parts.push(`${errorCount} 款文件解析失败`);
  }

  showImportFeedback(parts.join("；") + "。", detailLines);
  resetClearConfirmState();
  renderEnginesList();
  rebuildInputFontSelect();
  runAnalysis();
}

function resetClearConfirmState() {
  clearConfirmArmed = false;
  if (clearConfirmTimer) {
    clearTimeout(clearConfirmTimer);
    clearConfirmTimer = null;
  }
  const btn = $("btn-clear-fonts");
  btn.textContent = "清空缓存字体";
  btn.classList.remove("confirming");
  $("btn-cancel-clear").hidden = true;
}

function renderEnginesList() {
  const builtinList = $("builtin-engines-list");
  const importedList = $("imported-engines-list");

  const builtinEngines = engines.filter((e) => e.builtin);
  const importedEngines = engines.filter((e) => !e.builtin);
  const activeCount = engines.filter((e) => e.enabled).length;

  $("active-engine-badge").textContent = `${activeCount} / ${engines.length} 启用`;
  $("imported-count-label").textContent = `(${importedEngines.length})`;
  $("imported-empty-hint").hidden = importedEngines.length > 0;
  $("btn-clear-fonts").hidden = importedEngines.length === 0;
  if (importedEngines.length === 0) {
    $("btn-cancel-clear").hidden = true;
  }

  const builtinNodes = builtinEngines.map((eng) => {
    const checkbox = createEl("input", { type: "checkbox" });
    checkbox.checked = eng.enabled;
    checkbox.addEventListener("change", () => {
      workbench.set_engine_enabled(eng.id, checkbox.checked);
      engines = JSON.parse(workbench.list_engines_json());
      renderEnginesList();
      runAnalysis();
    });

    const toggleLabel = createEl(
      "label",
      { className: "engine-toggle-label", title: eng.filename },
      checkbox,
      createEl("span", { className: "engine-name", text: eng.label })
    );

    const ruleUnit =
      eng.encoding === "unicode"
        ? `${eng.bound_rule_count} 规则`
        : `${eng.bound_rule_count} 码位`;

    return createEl(
      "div",
      { className: `engine-item ${eng.enabled ? "active" : "inactive"}` },
      createEl("div", { className: "engine-top" }, toggleLabel),
      createEl(
        "div",
        { className: "engine-meta-row" },
        createEl("span", { className: "profile-pill", text: eng.profile_id }),
        createEl("span", { className: "engine-submeta", text: ruleUnit })
      )
    );
  });
  builtinList.replaceChildren(...builtinNodes);

  const importedNodes = importedEngines.map((eng) => {
    const checkbox = createEl("input", { type: "checkbox" });
    checkbox.checked = eng.enabled;
    checkbox.addEventListener("change", async () => {
      workbench.set_engine_enabled(eng.id, checkbox.checked);
      engines = JSON.parse(workbench.list_engines_json());
      await idbUpdateFontMeta(eng.id, { enabled: checkbox.checked });
      renderEnginesList();
      runAnalysis();
    });

    const toggleLabel = createEl(
      "label",
      {
        className: "engine-toggle-label",
        title: `${eng.filename} · ${eng.version_string || "Unicode"}`,
      },
      checkbox,
      createEl(
        "span",
        { className: "engine-name-wrap" },
        createEl("span", { className: "engine-name", text: eng.label }),
        createEl("span", { className: "engine-filename", text: eng.filename })
      )
    );

    const removeBtn = createEl("button", {
      type: "button",
      className: "engine-remove-btn",
      text: "×",
      title: `移除字体 ${eng.label}`,
      attrs: { "aria-label": `移除字体 ${eng.label}` },
    });
    removeBtn.addEventListener("click", async () => {
      workbench.remove_engine(eng.id);
      inMemoryFontBytes.delete(eng.id);
      await idbDeleteFont(eng.id);
      engines = JSON.parse(workbench.list_engines_json());
      renderEnginesList();
      rebuildInputFontSelect();
      runAnalysis();
    });

    const profileSelect = createEl("select", {
      className: "engine-profile-select",
      attrs: { "aria-label": `${eng.label} 家族配置` },
    });
    for (const p of USER_PROFILES) {
      const isRec = p.id === eng.recommended_profile;
      const opt = createEl("option", {
        value: p.id,
        text: isRec ? `${p.id} ★` : p.id,
      });
      if (p.id === eng.profile_id) opt.selected = true;
      profileSelect.append(opt);
    }
    profileSelect.addEventListener("change", async () => {
      try {
        workbench.set_engine_profile(eng.id, profileSelect.value);
        engines = JSON.parse(workbench.list_engines_json());
        await idbUpdateFontMeta(eng.id, { profileId: profileSelect.value });
        renderEnginesList();
        rebuildInputFontSelect();
        runAnalysis();
      } catch (err) {
        showPoolError(String(err));
      }
    });

    const useAsInputBtn = createEl("button", {
      type: "button",
      className: "text-button",
      text:
        selectedInputFontFamily === eng.css_font_family
          ? "当前输入字体"
          : "设为输入预览",
    });
    useAsInputBtn.addEventListener("click", () => {
      selectedInputFontFamily = eng.css_font_family;
      applyInputFontBinding();
      renderEnginesList();
    });

    const inactiveHint = !eng.enabled
      ? createEl("span", {
          className: "sibling-hint",
          text: eng.profile_id === "auto" ? "自动推断备选" : "同族字重备选",
        })
      : null;

    return createEl(
      "div",
      { className: `engine-item ${eng.enabled ? "active" : "inactive"}` },
      createEl("div", { className: "engine-top" }, toggleLabel, removeBtn),
      createEl(
        "div",
        { className: "engine-meta-row" },
        profileSelect,
        inactiveHint,
        createEl("span", {
          className: "engine-submeta",
          text: `${eng.num_glyphs} 字形 · ${eng.bound_rule_count} 规则`,
        }),
        useAsInputBtn
      )
    );
  });
  importedList.replaceChildren(...importedNodes);
}

// ============================================================================
// Candidate Resolution & Manual Override Helpers
// ============================================================================

function getAllWordCandidates(word) {
  const primary = {
    isDefaultPrimary: true,
    altIndex: null,
    pruned_by_lexicon: false,
    roleLabel: "默认收敛",
    units: word.units,
    units_str: word.units_str,
    positioned_str: word.positioned_str,
    normalized: word.normalized,
    lexicon_match: word.lexicon_match,
    supporting_engines: word.supporting_engines || [],
  };
  const alts = (word.alternatives || []).map((alt, idx) => ({
    isDefaultPrimary: false,
    altIndex: idx,
    pruned_by_lexicon: false,
    roleLabel: `备选 #${idx + 1}`,
    units: alt.units,
    units_str: alt.units_str,
    positioned_str: alt.positioned_str || "",
    normalized: alt.normalized,
    lexicon_match: alt.lexicon_match,
    supporting_engines: alt.supporting_engines || [],
  }));
  const lexPruned = (word.lexicon_pruned_alternatives || []).map((alt, idx) => ({
    isDefaultPrimary: false,
    altIndex: null,
    prunedIndex: idx,
    pruned_by_lexicon: true,
    roleLabel: "词库过滤备选",
    units: alt.units,
    units_str: alt.units_str,
    positioned_str: alt.positioned_str || "",
    normalized: alt.normalized,
    lexicon_match: alt.lexicon_match,
    supporting_engines: alt.supporting_engines || [],
  }));
  return [primary, ...alts, ...lexPruned];
}

function getEffectiveWordCandidate(word) {
  const all = getAllWordCandidates(word);
  const override = manualOverrides.get(word.word_index);
  if (!override) return all[0];
  return all.find((c) => c.units_str === override.unitsStr) || all[0];
}

function isWordManuallyOverridden(word) {
  const override = manualOverrides.get(word.word_index);
  return Boolean(override && override.unitsStr !== word.units_str);
}

function reconcileManualOverrides() {
  if (!analysis || manualOverrides.size === 0) return;
  for (const [wordIdx, entry] of Array.from(manualOverrides.entries())) {
    const word = analysis.words[wordIdx];
    if (!word || `${word.char_start}:${word.char_end}` !== entry.spanKey) {
      manualOverrides.delete(wordIdx);
      continue;
    }
    const all = getAllWordCandidates(word);
    if (
      entry.unitsStr === word.units_str ||
      !all.some((c) => c.units_str === entry.unitsStr)
    ) {
      manualOverrides.delete(wordIdx);
    }
  }
}

function computeEffectivePassageOutputs() {
  if (!analysis) {
    return { normalized: "", unitsStr: "", totalUnits: 0 };
  }
  if (manualOverrides.size === 0) {
    return {
      normalized: analysis.normalized,
      unitsStr: analysis.units_str,
      totalUnits: analysis.total_units,
    };
  }
  let normOut = "";
  let unitsOut = "";
  let totalUnits = 0;
  for (const seg of analysis.segments) {
    if (seg.kind === "passthrough") {
      const pass = seg.normalized ?? seg.text ?? "";
      normOut += pass;
      unitsOut += pass;
    } else {
      const word = analysis.words[seg.word_index];
      if (!word) continue;
      const chosen = getEffectiveWordCandidate(word);
      normOut += chosen.normalized;
      unitsOut += chosen.units_str;
      totalUnits += chosen.units.length;
    }
  }
  return { normalized: normOut, unitsStr: unitsOut, totalUnits };
}

function applyWordCandidateChoice(wordIndex, unitsStr) {
  if (!analysis) return;
  const word = analysis.words[wordIndex];
  if (!word) return;
  if (!unitsStr || unitsStr === word.units_str) {
    manualOverrides.delete(wordIndex);
  } else {
    manualOverrides.set(wordIndex, {
      spanKey: `${word.char_start}:${word.char_end}`,
      unitsStr,
    });
  }
  refreshRenderedOutputs();
  if (activePopoverWordIndex === wordIndex && activePopoverAnchorEl) {
    renderCandidatePopover(wordIndex, activePopoverAnchorEl);
  }
}

function resetAllManualOverrides() {
  if (manualOverrides.size === 0) return;
  manualOverrides.clear();
  closeCandidatePopover();
  refreshRenderedOutputs();
}

// ============================================================================
// Floating Candidate Picker Popover
// ============================================================================

function closeCandidatePopover() {
  const pop = $("candidate-popover");
  pop.hidden = true;
  pop.replaceChildren();
  activePopoverWordIndex = null;
  activePopoverAnchorEl = null;
}

function positionCandidatePopover(anchorEl) {
  const pop = $("candidate-popover");
  if (pop.hidden || !anchorEl) return;

  const anchorRect = anchorEl.getBoundingClientRect();
  const popRect = pop.getBoundingClientRect();
  const pad = 12;

  let left = anchorRect.right + 10;
  if (left + popRect.width > window.innerWidth - pad) {
    left = anchorRect.left - popRect.width - 10;
  }
  if (left < pad) {
    left = Math.max(pad, Math.min(left, window.innerWidth - popRect.width - pad));
  }

  let top = anchorRect.top - 6;
  if (top + popRect.height > window.innerHeight - pad) {
    top = window.innerHeight - popRect.height - pad;
  }
  if (top < pad) top = pad;

  pop.style.left = `${Math.round(left)}px`;
  pop.style.top = `${Math.round(top)}px`;
}

function updatePopoverOnScroll() {
  if (activePopoverWordIndex === null || !activePopoverAnchorEl) return;
  const paneRect = $("converged-vertical-scroll").getBoundingClientRect();
  const anchorRect = activePopoverAnchorEl.getBoundingClientRect();
  if (
    anchorRect.right < paneRect.left + 8 ||
    anchorRect.left > paneRect.right - 8
  ) {
    closeCandidatePopover();
    return;
  }
  positionCandidatePopover(activePopoverAnchorEl);
}

function renderCandidatePopover(wordIndex, anchorEl) {
  if (!analysis) return;
  const word = analysis.words[wordIndex];
  if (!word) return;
  const candidates = getAllWordCandidates(word);
  if (candidates.length < 2) {
    closeCandidatePopover();
    return;
  }

  const chosen = getEffectiveWordCandidate(word);
  const overridden = isWordManuallyOverridden(word);
  const pop = $("candidate-popover");

  const restoreBtn = overridden
    ? createEl("button", {
        type: "button",
        className: "popover-restore-btn",
        text: "恢复默认",
      })
    : null;
  if (restoreBtn) {
    restoreBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      applyWordCandidateChoice(wordIndex, word.units_str);
    });
  }

  const closeBtn = createEl("button", {
    type: "button",
    className: "popover-close-btn",
    text: "×",
    title: "关闭候选框 (Esc)",
    attrs: { "aria-label": "关闭候选框" },
  });
  closeBtn.addEventListener("click", (ev) => {
    ev.stopPropagation();
    closeCandidatePopover();
  });

  const head = createEl(
    "div",
    { className: "popover-head" },
    createEl(
      "div",
      { className: "popover-title-group" },
      createEl("span", {
        className: "popover-title",
        text: `词 #${wordIndex + 1} 候选字形选择`,
      }),
      createEl("span", {
        className: "mono-tag",
        text: `共 ${candidates.length} 种候选`,
      })
    ),
    createEl("div", { className: "popover-head-actions" }, restoreBtn, closeBtn)
  );

  const optionButtons = candidates.map((cand) => {
    const isActive = cand.units_str === chosen.units_str;
    const lexInfo = formatLexiconMatchLabel(cand.lexicon_match);

    const roleTagClass = cand.isDefaultPrimary
      ? "default-tag"
      : cand.pruned_by_lexicon
      ? "pruned-tag"
      : "alt-tag";

    const badges = createEl(
      "div",
      { className: "popover-badges" },
      isActive
        ? createEl("span", {
            className: "cand-state-tag selected-tag",
            text: "✓ 当前已选",
          })
        : null,
      createEl("span", {
        className: `cand-state-tag ${roleTagClass}`,
        text: cand.roleLabel,
      }),
      createEl("span", {
        className: `lex-status-pill ${lexInfo.cls}`,
        text: lexInfo.text,
      })
    );

    const enginesText =
      cand.supporting_engines && cand.supporting_engines.length > 0
        ? `支持引擎: ${cand.supporting_engines.join(" · ")}`
        : "支持引擎: 候选池推导";

    const btn = createEl(
      "button",
      {
        type: "button",
        className: `popover-cand-btn${isActive ? " is-active" : ""}`,
        attrs: {
          "aria-pressed": isActive ? "true" : "false",
          "data-cand-units": cand.units_str,
        },
      },
      createEl(
        "div",
        { className: "popover-glyph-col" },
        createEl("div", {
          className: "vertical-mongolian popover-cand-glyph",
          lang: "mn",
          text: cand.normalized,
        })
      ),
      createEl(
        "div",
        { className: "popover-meta-col" },
        badges,
        createEl("div", { className: "popover-units", text: cand.units_str }),
        createEl("div", { className: "popover-engines", text: enginesText })
      )
    );

    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      applyWordCandidateChoice(wordIndex, cand.units_str);
    });

    return btn;
  });

  const optionsRow = createEl(
    "div",
    { className: "popover-options-row" },
    ...optionButtons
  );

  pop.replaceChildren(head, optionsRow);
  pop.hidden = false;
  activePopoverWordIndex = wordIndex;
  activePopoverAnchorEl = anchorEl;
  positionCandidatePopover(anchorEl);
}

// ============================================================================
// Live ShaperPool Analysis, Dual-Pane Streams & Word Inspector Rendering
// ============================================================================

function showPoolError(msg) {
  const errEl = $("pool-error");
  errEl.textContent = msg;
  errEl.hidden = !msg;
}

function formatLexiconMatchLabel(matchCode) {
  if (matchCode === "word_or_particle") {
    return { text: "词头/助词命中", cls: "hit-word" };
  }
  if (matchCode === "mvs_compound") {
    return { text: "Mvs 组合词命中", cls: "hit-compound" };
  }
  return { text: "未登录词", cls: "hit-none" };
}

function formatEncodingLabel(enc) {
  if (enc === "menk-pua") return "Menksoft PUA (私用区直转)";
  if (enc === "zcode") return "ZCode / Z52 (52 码位直转)";
  return "Unicode 胡都木文 (多字体收敛)";
}

function updateLexiconImpactBadge() {
  const badge = $("lexicon-impact-badge");
  badge.classList.remove("changed", "off-diff");
  if (!analysis) {
    badge.textContent = "等待输入";
    return;
  }
  const count = analysis.lexicon_affected_word_count;
  if (analysis.lexicon_enabled) {
    if (count > 0) {
      badge.textContent = `✓ 词库消歧已收敛 ${count} 词`;
      badge.classList.add("changed");
    } else {
      badge.textContent = "当前开启（各词无多候选分歧）";
    }
  } else if (count > 0) {
    badge.textContent = `词库已关闭 · ${count} 词主形/备选发生变化`;
    badge.classList.add("off-diff");
  } else {
    badge.textContent = "词库已关闭（当前结果无差异）";
  }
}

function setCrossPaneWordHover(wordIndex, hovered) {
  const rawEl = rawWordTokenEls[wordIndex];
  const convEl = convWordTokenEls[wordIndex];
  if (rawEl) rawEl.classList.toggle("is-hovered", hovered);
  if (convEl) convEl.classList.toggle("is-hovered", hovered);
}

function updateCrossPaneWordSelection(prevIndex, nextIndex) {
  if (rawWordTokenEls[prevIndex]) {
    rawWordTokenEls[prevIndex].classList.remove("selected");
  }
  if (convWordTokenEls[prevIndex]) {
    convWordTokenEls[prevIndex].classList.remove("selected");
  }
  if (rawWordTokenEls[nextIndex]) {
    rawWordTokenEls[nextIndex].classList.add("selected");
  }
  if (convWordTokenEls[nextIndex]) {
    convWordTokenEls[nextIndex].classList.add("selected");
  }
}

function runAnalysis() {
  clearTimeout(calcTimer);
  const text = $("input").value;
  if (lastAnalyzedText !== null && text !== lastAnalyzedText) {
    manualOverrides.clear();
    closeCandidatePopover();
  }
  lastAnalyzedText = text;

  if (!workbench) return;
  showPoolError("");

  if (!text) {
    analysis = null;
    manualOverrides.clear();
    closeCandidatePopover();
    rawWordTokenEls = [];
    convWordTokenEls = [];
    $("input-char-stats").textContent = "0 码点 · 0 词";
    $("raw-vertical-preview").replaceChildren();
    $("converged-word-stream").replaceChildren();
    $("norm-text-output").textContent = "";
    $("units-text-output").textContent = "";
    $("btn-copy-norm").disabled = true;
    $("btn-copy-units").disabled = true;
    $("btn-reset-overrides").hidden = true;
    $("convergence-summary").textContent = "请输入或选择蒙古文示例文本";
    $("pool-diag-badge").textContent = "DIAGNOSTICS: —";
    updateLexiconImpactBadge();
    renderWordInspector();
    return;
  }

  try {
    const raw = workbench.analyze(text);
    analysis = JSON.parse(raw);
  } catch (err) {
    showPoolError(`收敛计算出错：${String(err)}`);
    return;
  }

  reconcileManualOverrides();
  closeCandidatePopover();

  if (analysis.word_count === 0) {
    selectedWordIndex = 0;
  } else if (selectedWordIndex >= analysis.word_count) {
    selectedWordIndex = analysis.word_count - 1;
  }

  updateLexiconImpactBadge();
  refreshRenderedOutputs();
}

function refreshRenderedOutputs() {
  if (!analysis) return;

  const text = $("input").value;
  const cpCount = Array.from(text).length;
  const effective = computeEffectivePassageOutputs();
  const overrideCount = manualOverrides.size;

  $("input-char-stats").textContent = `${cpCount} 码点 · ${analysis.word_count} 蒙古文词`;
  $("norm-text-output").textContent = effective.normalized;
  $("units-text-output").textContent = effective.unitsStr;
  $("btn-copy-norm").disabled = !effective.normalized;
  $("btn-copy-units").disabled = !effective.unitsStr;

  const resetBtn = $("btn-reset-overrides");
  if (overrideCount > 0) {
    resetBtn.textContent = `重置手动选择 (${overrideCount})`;
    resetBtn.hidden = false;
  } else {
    resetBtn.hidden = true;
  }

  $("convergence-summary").textContent =
    `${analysis.word_count} 词 · ${effective.totalUnits} 书写单元 · ` +
    `${analysis.active_engine_count} 活跃引擎 · ` +
    `多备选词 ${analysis.ambiguous_word_count} · ` +
    `词库消歧影响 ${analysis.lexicon_affected_word_count}` +
    (overrideCount > 0 ? ` · 手动选定 ${overrideCount} 词` : "");

  $("pool-diag-badge").textContent = analysis.diagnostics.is_clean
    ? "DIAGNOSTICS: CLEAN (0 DEFECTS)"
    : `DIAGNOSTICS: ${analysis.diagnostics.tags.join(", ")}`;

  renderDualVerticalStreams();
  renderWordInspector();
}

function selectWord(index, opts = {}) {
  if (!analysis || index < 0 || index >= analysis.word_count) return;
  const prev = selectedWordIndex;
  selectedWordIndex = index;
  updateCrossPaneWordSelection(prev, index);
  renderWordInspector();

  const word = analysis.words[index];
  const candidates = word ? getAllWordCandidates(word) : [];
  if (opts.openPopover && candidates.length >= 2 && opts.anchorEl) {
    renderCandidatePopover(index, opts.anchorEl);
  } else if (!opts.keepPopover) {
    closeCandidatePopover();
  }
}

function renderDualVerticalStreams() {
  const rawContainer = $("raw-vertical-preview");
  const convContainer = $("converged-word-stream");
  rawWordTokenEls = [];
  convWordTokenEls = [];

  if (!analysis) {
    rawContainer.replaceChildren();
    convContainer.replaceChildren();
    return;
  }

  const rawFrag = document.createDocumentFragment();
  const convFrag = document.createDocumentFragment();

  for (const seg of analysis.segments) {
    if (seg.kind === "passthrough") {
      rawFrag.append(document.createTextNode(seg.text ?? ""));
      convFrag.append(document.createTextNode(seg.normalized ?? seg.text ?? ""));
      continue;
    }
    const word = analysis.words[seg.word_index];
    if (!word) continue;
    const wIdx = word.word_index;

    // 1. Raw vertical pane word span (preserves exact raw text & natural column metrics)
    const rawSpan = createEl("span", {
      className: `raw-word-token${wIdx === selectedWordIndex ? " selected" : ""}`,
      text: word.raw_text,
      title: `原文词 #${wIdx + 1}: ${word.raw_text}`,
      attrs: { "data-word-index": wIdx },
    });
    rawSpan.addEventListener("mouseenter", () => setCrossPaneWordHover(wIdx, true));
    rawSpan.addEventListener("mouseleave", () => setCrossPaneWordHover(wIdx, false));
    rawSpan.addEventListener("click", () => {
      const targetConvEl = convWordTokenEls[wIdx];
      selectWord(wIdx, {
        openPopover: getAllWordCandidates(word).length >= 2,
        anchorEl: targetConvEl,
      });
    });
    rawWordTokenEls[wIdx] = rawSpan;
    rawFrag.append(rawSpan);

    // 2. Converged UTN #57 pane word span (no inline child badge boxes -> zero column overlap!)
    const altCount = word.alternatives.length;
    const allCands = getAllWordCandidates(word);
    const chosen = getEffectiveWordCandidate(word);
    const overridden = isWordManuallyOverridden(word);

    const classes = ["word-token"];
    if (overridden) {
      classes.push("manual-override");
    } else if (altCount > 0) {
      classes.push("ambiguous");
    } else {
      classes.push("unambiguous");
    }
    if (!overridden && word.lexicon_effect.affected) {
      classes.push(
        analysis.lexicon_enabled ? "lexicon-affected" : "lexicon-off-diff"
      );
    }
    if (wIdx === selectedWordIndex) {
      classes.push("selected");
    }

    let badgeText = null;
    if (overridden) {
      badgeText = "手";
    } else if (altCount > 0) {
      badgeText = `+${altCount}`;
    }

    const tooltipParts = [`词 #${wIdx + 1}: ${chosen.units_str}`];
    if (overridden) {
      tooltipParts.push(`(手动选定；默认: ${word.units_str})`);
    } else if (altCount > 0) {
      tooltipParts.push(`(+${altCount} 备选 · 点击选择字形)`);
    } else if (allCands.length >= 2) {
      tooltipParts.push("(词库消歧 · 点击可查看/切换候选)");
    }

    const convSpan = createEl("span", {
      className: classes.join(" "),
      text: chosen.normalized,
      title: tooltipParts.join(" "),
      attrs: {
        role: "button",
        tabindex: "0",
        "data-word-index": wIdx,
        "data-badge": badgeText,
      },
    });

    convSpan.addEventListener("mouseenter", () => setCrossPaneWordHover(wIdx, true));
    convSpan.addEventListener("mouseleave", () => setCrossPaneWordHover(wIdx, false));
    convSpan.addEventListener("click", (ev) => {
      ev.stopPropagation();
      if (
        activePopoverWordIndex === wIdx &&
        !$("candidate-popover").hidden
      ) {
        closeCandidatePopover();
        return;
      }
      selectWord(wIdx, {
        openPopover: allCands.length >= 2,
        anchorEl: convSpan,
      });
    });
    convSpan.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        selectWord(wIdx, {
          openPopover: allCands.length >= 2,
          anchorEl: convSpan,
        });
      }
    });

    convWordTokenEls[wIdx] = convSpan;
    convFrag.append(convSpan);
  }

  rawContainer.replaceChildren(rawFrag);
  convContainer.replaceChildren(convFrag);
  syncPaneScrollPosition($("raw-vertical-scroll"), $("converged-vertical-scroll"));
}

function buildInspectorCandidateCard(word, cand, chosenUnitsStr, isSelectable) {
  const isActive = cand.units_str === chosenUnitsStr;
  const lexInfo = formatLexiconMatchLabel(cand.lexicon_match);

  const glyphPreview = createEl("div", {
    className: "vertical-mongolian glyph-large",
    lang: "mn",
    text: cand.normalized,
  });

  const badgeLabel = isActive
    ? `✓ 当前已选 · ${cand.roleLabel}`
    : cand.roleLabel;

  const leftCol = createEl(
    "div",
    { className: "candidate-glyph-col" },
    createEl("span", { className: "candidate-role-tag", text: badgeLabel }),
    glyphPreview
  );

  const enginesLine =
    cand.supporting_engines && cand.supporting_engines.length > 0
      ? `支持引擎: ${cand.supporting_engines.join(" · ")}`
      : null;

  const rightCol = createEl(
    "div",
    { className: "candidate-details-col" },
    createEl(
      "div",
      { className: "cand-top-pills" },
      createEl("span", {
        className: `lex-status-pill ${lexInfo.cls}`,
        text: lexInfo.text,
      }),
      isSelectable && !isActive
        ? createEl("span", {
            className: "mono-tag",
            text: "点击选用",
          })
        : null
    ),
    createEl(
      "div",
      { className: "cand-field" },
      createEl("span", { className: "cand-field-label", text: "WRITTEN UNITS" }),
      createEl("div", { className: "cand-units", text: cand.units_str })
    ),
    cand.positioned_str
      ? createEl(
          "div",
          { className: "cand-field" },
          createEl("span", {
            className: "cand-field-label",
            text: "POSITIONED UNITS",
          }),
          createEl("div", { className: "cand-pos", text: cand.positioned_str })
        )
      : null,
    enginesLine
      ? createEl("div", { className: "cand-engines", text: enginesLine })
      : null,
    createEl(
      "div",
      { className: "cand-field" },
      createEl("span", {
        className: "cand-field-label",
        text: "UTN #57 NORMALIZED",
      }),
      createEl("div", {
        className: "cand-norm",
        lang: "mn",
        text: cand.normalized,
      })
    )
  );

  const classes = ["candidate-card"];
  if (!cand.isDefaultPrimary) classes.push("alt-card");
  if (isActive) classes.push("active-choice-card");
  if (isSelectable) classes.push("selectable-card");

  const cardTag = isSelectable ? "button" : "div";
  const card = createEl(
    cardTag,
    {
      type: isSelectable ? "button" : undefined,
      className: classes.join(" "),
      attrs: isSelectable
        ? {
            "aria-pressed": isActive ? "true" : "false",
            "data-insp-cand-units": cand.units_str,
          }
        : undefined,
    },
    leftCol,
    rightCol
  );

  if (isSelectable) {
    card.addEventListener("click", () => {
      applyWordCandidateChoice(word.word_index, cand.units_str);
    });
  }

  return card;
}

function renderWordInspector() {
  const strip = $("word-chip-strip");
  const emptyEl = $("inspector-empty");
  const contentEl = $("inspector-content");

  if (!analysis || analysis.word_count === 0) {
    strip.replaceChildren();
    emptyEl.hidden = false;
    contentEl.hidden = true;
    $("inspector-position").textContent = "词 — / —";
    $("btn-prev-word").disabled = true;
    $("btn-next-word").disabled = true;
    return;
  }

  emptyEl.hidden = true;
  contentEl.hidden = false;

  const chips = analysis.words.map((w) => {
    const chosen = getEffectiveWordCandidate(w);
    const overridden = isWordManuallyOverridden(w);
    const suffixParts = [`#${w.word_index + 1}`];
    if (overridden) {
      suffixParts.push("手动");
    } else if (w.alternatives.length > 0) {
      suffixParts.push(`+${w.alternatives.length}备选`);
    }
    if (w.lexicon_effect.affected) suffixParts.push("词库");

    const chip = createEl(
      "button",
      {
        type: "button",
        className:
          "word-chip" +
          (overridden
            ? " is-overridden"
            : w.alternatives.length > 0
            ? " has-alt"
            : "") +
          (w.word_index === selectedWordIndex ? " selected" : ""),
        attrs: {
          role: "tab",
          "aria-selected": w.word_index === selectedWordIndex ? "true" : "false",
        },
      },
      createEl("span", {
        className: "chip-mn",
        lang: "mn",
        text: chosen.normalized,
      }),
      createEl("span", { className: "chip-meta", text: suffixParts.join("·") })
    );
    chip.addEventListener("click", () => selectWord(w.word_index));
    return chip;
  });
  strip.replaceChildren(...chips);

  const word = analysis.words[selectedWordIndex];
  const chosen = getEffectiveWordCandidate(word);
  const overridden = isWordManuallyOverridden(word);
  const allCandidates = getAllWordCandidates(word);

  $("inspector-position").textContent = `词 #${word.word_index + 1} / ${analysis.word_count}`;
  $("btn-prev-word").disabled = word.word_index <= 0;
  $("btn-next-word").disabled = word.word_index >= analysis.word_count - 1;
  $("btn-insp-restore-default").hidden = !overridden;

  // 1. Raw input & codepoint breakdown
  $("insp-span-badge").textContent =
    `chars [${word.char_start}..${word.char_end}] · ${word.codepoints.length} 码点`;
  $("insp-raw-vertical").textContent = word.raw_text;
  applyInputFontBinding();
  $("insp-encoding-badge").textContent = formatEncodingLabel(word.encoding);

  const cpNodes = word.codepoints.map((cp) => {
    const showChar = !cp.tag || cp.category === "pua" || cp.category === "zcode";
    return createEl(
      "span",
      {
        className: `cp-badge cat-${cp.category}`,
        title: cp.tag ? `${cp.hex} (${cp.tag})` : `${cp.hex} ${cp.ch}`,
      },
      showChar && cp.category === "letter"
        ? createEl("span", { className: "cp-char", lang: "mn", text: cp.ch })
        : null,
      createEl("span", {
        text: cp.tag ? `${cp.hex} ${cp.tag}` : cp.hex,
      })
    );
  });
  $("insp-codepoints").replaceChildren(...cpNodes);

  // 2. Converged primary shape + clickable alternatives + lexicon diff banner
  const diffBanner = $("insp-lexicon-diff-banner");
  const eff = word.lexicon_effect;
  if (eff.affected) {
    if (analysis.lexicon_enabled) {
      if (eff.changed_primary) {
        diffBanner.textContent =
          `内置词库消歧已修正默认主字形：关闭词库时为 ${eff.without_lexicon_units_str}` +
          `（+${eff.without_lexicon_alt_count} 备选），开启词库后默认收敛为 ${eff.with_lexicon_units_str}。`;
      } else {
        diffBanner.textContent =
          `内置词库消歧已消除多候选歧义：将备选数从 +${eff.without_lexicon_alt_count} 收敛至 +${eff.with_lexicon_alt_count}。`;
      }
    } else {
      diffBanner.textContent =
        `当前已关闭词库：开启 ShapeLexicon 时，本词默认收敛为 ${eff.with_lexicon_units_str}` +
        (eff.with_lexicon_alt_count === 0
          ? "（唯一收敛）。"
          : `（+${eff.with_lexicon_alt_count} 备选）。`);
    }
    diffBanner.hidden = false;
  } else {
    diffBanner.hidden = true;
  }

  const isSelectable = allCandidates.length >= 2;
  const candCards = allCandidates.map((cand) =>
    buildInspectorCandidateCard(word, cand, chosen.units_str, isSelectable)
  );
  $("insp-candidates-grid").replaceChildren(...candCards);

  // 3. Per-Engine ShaperPool Matrix Table
  $("insp-matrix-count").textContent = `${word.engine_rows.length} 款活跃池引擎`;
  const rows = word.engine_rows.map((row) => {
    const engineCell = createEl(
      "td",
      {},
      createEl(
        "div",
        { className: "matrix-engine-cell" },
        createEl("span", { className: "matrix-engine-title", text: row.label }),
        createEl(
          "div",
          { className: "matrix-engine-tags" },
          createEl("span", { className: "profile-pill", text: row.profile_id }),
          createEl("span", {
            className: "mono-tag",
            text: row.builtin ? "内置" : "导入",
          })
        )
      )
    );

    if (!row.applicable) {
      return createEl(
        "tr",
        { className: "row-inapplicable" },
        engineCell,
        createEl("td", { text: "—" }),
        createEl("td", {
          text: `非 ${row.encoding} 编码词段（正向认领引擎原样透传）`,
        }),
        createEl(
          "td",
          {},
          createEl("span", { className: "match-pill filtered", text: "不适用" })
        ),
        createEl("td", { text: "—" })
      );
    }

    const glyphDiv = createEl("div", {
      className: "matrix-vertical-glyph",
      lang: "mn",
      text: row.preview_text,
    });
    glyphDiv.style.fontFamily = `"${row.css_font_family}", "Hudum", sans-serif`;

    const visualCell = createEl(
      "td",
      {},
      createEl(
        "div",
        { className: "matrix-glyph-wrap" },
        glyphDiv,
        row.preview_uses_normalized
          ? createEl("span", { className: "mono-tag", text: "Hudum 还原" })
          : null
      )
    );

    const unitsCell = createEl(
      "td",
      {},
      createEl("div", {
        className: "matrix-units-code",
        text: row.units_str || "(空)",
      }),
      row.positioned_str
        ? createEl("div", {
            className: "matrix-pos-code",
            text: row.positioned_str,
          })
        : null
    );

    const matchesChosen = row.units_str === chosen.units_str;
    let matchNode;
    if (matchesChosen && overridden) {
      matchNode = createEl("span", {
        className: "match-pill manual",
        text: "✓ 与手动选定一致",
      });
    } else if (row.matches_primary) {
      matchNode = createEl("span", {
        className: "match-pill primary",
        text: overridden ? "默认收敛" : "✓ 一致",
      });
    } else if (
      row.matches_alt_index !== null &&
      row.matches_alt_index !== undefined
    ) {
      matchNode = createEl("span", {
        className: "match-pill alt",
        text: `备选 #${row.matches_alt_index + 1}`,
      });
    } else {
      matchNode = createEl("span", {
        className: "match-pill filtered",
        text: row.diagnostics.is_clean ? "已剪枝" : "错码过滤",
      });
    }
    const matchCell = createEl("td", {}, matchNode);

    const diagFrag = document.createDocumentFragment();
    for (const tag of row.diagnostics.tags) {
      diagFrag.append(
        createEl("span", {
          className: `diag-pill ${row.diagnostics.is_clean ? "clean" : "defect"}`,
          text: row.diagnostics.is_clean ? "✓ Clean" : tag,
        })
      );
    }
    if (row.diagnostics.issues && row.diagnostics.issues.length > 0) {
      const ul = createEl(
        "ul",
        { className: "diag-issues-list" },
        ...row.diagnostics.issues.map((iss) => createEl("li", { text: iss }))
      );
      diagFrag.append(ul);
    }
    const diagCell = createEl("td", {}, diagFrag);

    return createEl(
      "tr",
      { className: matchesChosen ? "row-matches-primary" : "" },
      engineCell,
      visualCell,
      unitsCell,
      matchCell,
      diagCell
    );
  });

  $("insp-matrix-tbody").replaceChildren(...rows);
}

// ============================================================================
// Clipboard & Event Wiring
// ============================================================================

async function copyWithFeedback(button, text, defaultLabel) {
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    button.textContent = "已复制 ✓";
    $("announcement").textContent = "已复制到剪贴板";
  } catch {
    button.textContent = "复制失败";
    $("announcement").textContent = "无法访问剪贴板，请手动选中复制";
  }
  setTimeout(() => {
    button.textContent = defaultLabel;
  }, 1500);
}

function wireEvents() {
  const inputEl = $("input");

  wireBidirectionalScrollSync();

  // Vertical font size switcher (18 / 22 / 26 / 30 px)
  document.querySelectorAll("[data-vsize]").forEach((btn) => {
    btn.addEventListener("click", () => {
      applyVerticalFontSize(btn.dataset.vsize);
    });
  });

  // Global & per-word manual override reset buttons
  $("btn-reset-overrides").addEventListener("click", resetAllManualOverrides);
  $("btn-insp-restore-default").addEventListener("click", () => {
    if (!analysis) return;
    const word = analysis.words[selectedWordIndex];
    if (word) applyWordCandidateChoice(word.word_index, word.units_str);
  });

  // Close floating Candidate Picker Popover on outside click, Esc, or window resize
  document.addEventListener("click", (ev) => {
    const pop = $("candidate-popover");
    if (pop.hidden) return;
    if (pop.contains(ev.target)) return;
    if (activePopoverAnchorEl && activePopoverAnchorEl.contains(ev.target)) {
      return;
    }
    closeCandidatePopover();
  });
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && !$("candidate-popover").hidden) {
      closeCandidatePopover();
    }
  });
  window.addEventListener("resize", () => {
    if (activePopoverWordIndex !== null && activePopoverAnchorEl) {
      positionCandidatePopover(activePopoverAnchorEl);
    }
  });

  inputEl.addEventListener("compositionstart", () => {
    composing = true;
    clearTimeout(calcTimer);
  });
  inputEl.addEventListener("compositionend", () => {
    composing = false;
    runAnalysis();
  });
  inputEl.addEventListener("input", () => {
    clearTimeout(calcTimer);
    document.querySelectorAll("[data-preset]").forEach((b) => {
      b.classList.remove("active-preset");
    });
    if (!composing) {
      calcTimer = setTimeout(runAnalysis, 60);
    }
  });

  $("btn-clear-input").addEventListener("click", () => {
    inputEl.value = "";
    manualOverrides.clear();
    closeCandidatePopover();
    document.querySelectorAll("[data-preset]").forEach((b) => {
      b.classList.remove("active-preset");
    });
    runAnalysis();
    inputEl.focus();
  });

  // Sample presets
  document.querySelectorAll("[data-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.dataset.preset;
      const preset = SAMPLE_PRESETS[key];
      if (!preset) return;
      document.querySelectorAll("[data-preset]").forEach((b) => {
        b.classList.toggle("active-preset", b === btn);
      });
      manualOverrides.clear();
      closeCandidatePopover();
      inputEl.value = preset.text;
      selectedWordIndex = 0;
      $("raw-vertical-scroll").scrollLeft = 0;
      $("converged-vertical-scroll").scrollLeft = 0;
      runAnalysis();
    });
  });

  // Control character insertion buttons
  document.querySelectorAll("[data-insert]").forEach((btn) => {
    btn.addEventListener("mousedown", (ev) => ev.preventDefault());
    btn.addEventListener("click", () => {
      const cp = parseInt(btn.dataset.insert, 16);
      const ch = String.fromCodePoint(cp);
      const curLen =
        inputEl.value.length - (inputEl.selectionEnd - inputEl.selectionStart);
      if (curLen >= inputEl.maxLength) return;
      inputEl.setRangeText(
        ch,
        inputEl.selectionStart,
        inputEl.selectionEnd,
        "end"
      );
      runAnalysis();
      inputEl.focus();
    });
  });

  // Lexicon toggle
  $("lexicon-toggle").addEventListener("change", (ev) => {
    if (!workbench) return;
    workbench.set_use_lexicon(ev.currentTarget.checked);
    runAnalysis();
  });

  // Input font selector
  $("input-font-select").addEventListener("change", (ev) => {
    selectedInputFontFamily = ev.currentTarget.value;
    applyInputFontBinding();
    renderEnginesList();
  });

  // File & folder pickers + Drag & Drop
  const filePicker = $("file-picker");
  const folderPicker = $("folder-picker");

  $("btn-pick-files").addEventListener("click", () => filePicker.click());
  $("btn-pick-folder").addEventListener("click", () => folderPicker.click());

  filePicker.addEventListener("change", async () => {
    if (filePicker.files && filePicker.files.length > 0) {
      await handleFontFilesImport(filePicker.files);
      filePicker.value = "";
    }
  });
  folderPicker.addEventListener("change", async () => {
    if (folderPicker.files && folderPicker.files.length > 0) {
      await handleFontFilesImport(folderPicker.files);
      folderPicker.value = "";
    }
  });

  const dropzone = $("font-dropzone");
  const setDragActive = (active) => {
    dropzone.classList.toggle("drag-active", active);
  };

  window.addEventListener("dragover", (ev) => {
    ev.preventDefault();
    setDragActive(true);
  });
  window.addEventListener("dragleave", (ev) => {
    if (!ev.relatedTarget) setDragActive(false);
  });
  window.addEventListener("drop", async (ev) => {
    ev.preventDefault();
    setDragActive(false);
    const files = await extractFontFilesFromDropEvent(ev);
    await handleFontFilesImport(files);
  });

  $("btn-dismiss-feedback").addEventListener("click", () => {
    $("import-feedback").hidden = true;
  });

  // Non-blocking two-step inline confirmation for clearing cached fonts
  $("btn-clear-fonts").addEventListener("click", async () => {
    if (!workbench) return;
    if (!clearConfirmArmed) {
      clearConfirmArmed = true;
      const btn = $("btn-clear-fonts");
      btn.textContent = "确认清空全部导入字体？";
      btn.classList.add("confirming");
      $("btn-cancel-clear").hidden = false;
      clearConfirmTimer = setTimeout(resetClearConfirmState, 4500);
      return;
    }
    resetClearConfirmState();
    workbench.clear_imported_engines();
    inMemoryFontBytes.clear();
    await idbClearAllFonts();
    engines = JSON.parse(workbench.list_engines_json());
    $("import-feedback").hidden = true;
    renderEnginesList();
    rebuildInputFontSelect();
    runAnalysis();
  });

  $("btn-cancel-clear").addEventListener("click", resetClearConfirmState);

  // Copy buttons (always copy effective outputs including any manual word overrides!)
  $("btn-copy-norm").addEventListener("click", (ev) => {
    const eff = computeEffectivePassageOutputs();
    copyWithFeedback(ev.currentTarget, eff.normalized, "复制 UTN #57");
  });
  $("btn-copy-units").addEventListener("click", (ev) => {
    const eff = computeEffectivePassageOutputs();
    copyWithFeedback(ev.currentTarget, eff.unitsStr, "复制 Units");
  });
  $("btn-copy-word-norm").addEventListener("click", (ev) => {
    const word = analysis && analysis.words[selectedWordIndex];
    const chosen = word ? getEffectiveWordCandidate(word) : null;
    copyWithFeedback(
      ev.currentTarget,
      chosen ? chosen.normalized : "",
      "复制本词 UTN #57"
    );
  });

  // Inspector prev/next word navigation
  $("btn-prev-word").addEventListener("click", () =>
    selectWord(selectedWordIndex - 1)
  );
  $("btn-next-word").addEventListener("click", () =>
    selectWord(selectedWordIndex + 1)
  );
}

// ============================================================================
// Startup & IndexedDB Cache Restoration
// ============================================================================

async function restoreCachedFonts() {
  const cached = await idbGetAllFonts();
  if (!cached || cached.length === 0) return 0;

  let restored = 0;
  for (const rec of cached) {
    if (!rec || !rec.bytes) continue;
    const bytes =
      rec.bytes instanceof Uint8Array ? rec.bytes : new Uint8Array(rec.bytes);
    const raw = workbench.import_font(
      rec.filename || "cached.ttf",
      bytes,
      rec.profileId || undefined,
      typeof rec.enabled === "boolean" ? rec.enabled : true
    );
    const outcome = JSON.parse(raw);
    if (outcome.status === "imported" && outcome.engine) {
      inMemoryFontBytes.set(outcome.engine.id, bytes);
      await registerFontFaceInDocument(outcome.engine.css_font_family, bytes);
      if (typeof rec.order === "number" && rec.order >= nextOrderCounter) {
        nextOrderCounter = rec.order + 1;
      }
      restored += 1;
    }
  }
  return restored;
}

async function start() {
  try {
    const savedSize = window.localStorage.getItem("mfs:vsize");
    if (savedSize && VSIZE_OPTIONS.includes(savedSize)) {
      verticalFontSize = savedSize;
    }
  } catch {
    // Ignore storage read failure
  }

  wireEvents();
  applyVerticalFontSize(verticalFontSize);

  const hudumReady = document.fonts
    .load('32px "Hudum"', "ᠮᠣᠩᠭᠣᠯ")
    .then((f) => f.length > 0, () => false);
  const notoReady = document.fonts
    .load('32px "NotoSansMongolian1x"', "ᠮᠣᠩᠭᠣᠯ")
    .then((f) => f.length > 0, () => false);

  try {
    const [{ default: initWasm, WasmWorkbench }, notoResp] = await Promise.all([
      import("./pkg/mongol_font_shaper.js"),
      fetch("./fonts/NotoSansMongolian-v1.04.ttf"),
    ]);
    if (!notoResp.ok) {
      throw new Error(
        `无法加载内置 NotoSansMongolian-v1.04.ttf (HTTP ${notoResp.status})`
      );
    }
    const [, notoBuffer] = await Promise.all([
      initWasm(),
      notoResp.arrayBuffer(),
    ]);
    workbench = new WasmWorkbench(new Uint8Array(notoBuffer));

    const lexStats = JSON.parse(workbench.lexicon_stats_json());
    $("lexicon-counts").textContent =
      `${lexStats.word_count.toLocaleString("en-US")} 词头 + ${lexStats.particle_count} 助词`;
    $("lexicon-toggle").checked = Boolean(lexStats.enabled);

    const restoredCount = await restoreCachedFonts();
    engines = JSON.parse(workbench.list_engines_json());

    // Enable interactive controls
    $("input").disabled = false;
    $("lexicon-toggle").disabled = false;
    $("input-font-select").disabled = false;
    $("btn-pick-files").disabled = false;
    $("btn-pick-folder").disabled = false;
    $("btn-clear-input").disabled = false;
    document
      .querySelectorAll("[data-preset], [data-insert]")
      .forEach((btn) => {
        btn.disabled = false;
      });
    const firstPreset = document.querySelector('[data-preset="menk2010"]');
    if (firstPreset) firstPreset.classList.add("active-preset");

    renderEnginesList();
    rebuildInputFontSelect();
    runAnalysis();

    const [hudumOk, notoOk] = await Promise.all([hudumReady, notoReady]);
    const fontWarn = !hudumOk || !notoOk ? " · 部分参考字体加载异常" : "";
    const cacheNote =
      restoredCount > 0
        ? ` · 已从 IndexedDB 恢复 ${restoredCount} 款导入字体`
        : "";
    $("engine-status").textContent =
      `纯本地 WASM 运行 · mongol-font-shaper v${workbench.version()}${cacheNote}${fontWarn}`;
  } catch (err) {
    $("engine-status").textContent =
      "WASM 引擎加载失败 / Failed to load WASM engine";
    showPoolError(
      `无法加载 WebAssembly 塑形收敛引擎（请通过 HTTP 静态服务打开，不支持 file:// 直开）：${String(err)}`
    );
  }
}

start();
