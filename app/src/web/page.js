// The page's side of Cameo Craft: files kept in the browser (IndexedDB), files
// the user picked on the computer, downloads, printing and other windows.
// src/web/sys.rs is the only caller.

const DB = "cameo-craft", FILES = "files", HANDLES = "handles";
const me = crypto.randomUUID?.() ?? String(Math.random()).slice(2);
const channel = "BroadcastChannel" in window ? new BroadcastChannel("cameo-craft") : null;
let db = null, app = null, unsaved = false;
// path → { handle, time }: the file on the computer behind a path of the app.
const handles = new Map();
const live = new Set([me]);

const done = (request) => new Promise((ok, no) => { request.onsuccess = () => ok(request.result); request.onerror = () => no(request.error); });
const problem = (text) => { app?.problem(text); };

function open_db() {
  return new Promise((ok, no) => {
    const request = indexedDB.open(DB, 1);
    request.onupgradeneeded = () => { request.result.createObjectStore(FILES); request.result.createObjectStore(HANDLES); };
    request.onsuccess = () => ok(request.result);
    request.onerror = () => no(request.error);
    request.onblocked = () => no(new Error("another tab holds an older version"));
  });
}

async function count_tabs() {
  const held = (await navigator.locks.query()).held ?? [];
  live.clear();
  live.add(me);
  for (const lock of held) if (lock.name.startsWith("cameo-tab-")) live.add(lock.name.slice(10));
}

// Everything the app kept, as [path, bytes, time] triples. Later changes are
// told to `callbacks`: changed(path, bytes or undefined, time), incoming(paths), problem(text).
export async function page_open(callbacks) {
  app = callbacks;
  if (navigator.locks) {
    navigator.locks.request(`cameo-tab-${me}`, () => new Promise(() => {}));
    await count_tabs().catch(() => {});
    setInterval(() => count_tabs().catch(() => {}), 2000);
  }
  addEventListener("beforeunload", (e) => { if (unsaved) { e.preventDefault(); e.returnValue = ""; } });
  let kept = [];
  try {
    db = await open_db();
    db.onversionchange = () => { db.close(); db = null; };
    const read = db.transaction([FILES, HANDLES]);
    const [keys, values, names, files] = await Promise.all([
      done(read.objectStore(FILES).getAllKeys()), done(read.objectStore(FILES).getAll()),
      done(read.objectStore(HANDLES).getAllKeys()), done(read.objectStore(HANDLES).getAll()),
    ]);
    kept = keys.map((path, i) => [path, values[i].bytes, values[i].time]);
    names.forEach((path, i) => handles.set(path, files[i]));
  } catch (e) {
    problem(`This browser isn’t keeping files for this page, so save your work as a file. ${e.message ?? ""}`.trim());
  }
  if (channel) channel.onmessage = async ({ data: path }) => {
    if (!db) return;
    const value = await done(db.transaction(FILES).objectStore(FILES).get(path)).catch(() => null);
    app.changed(path, value?.bytes, value?.time ?? 0);
  };
  return kept;
}

let told_full = false;
function change(store, work, then) {
  if (!db) return;
  try {
    const write = db.transaction(store, "readwrite");
    work(write.objectStore(store));
    write.oncomplete = () => then?.();
    write.onabort = () => {
      if (told_full) return;
      told_full = true;
      problem("This browser has no room left to keep your work. Save it as a file.");
    };
  } catch (e) { problem(`Couldn’t keep a file in this browser. ${e.message}`); }
}

export function page_keep(path, bytes, time) { change(FILES, (s) => s.put({ bytes, time }, path), () => channel?.postMessage(path)); }
export function page_forget(path) {
  change(FILES, (s) => s.delete(path), () => channel?.postMessage(path));
  if (handles.delete(path)) change(HANDLES, (s) => s.delete(path));
}

export function page_unsaved(now) { unsaved = now; }
export function page_stopped(why) { unsaved = false; window.cameoStopped?.(why); }
export function page_bound(path) { return handles.has(path); }
export function page_confirm(question) { return confirm(question); }
export function page_persist() { navigator.storage?.persist?.().catch(() => {}); }

// Leases between tabs. A tab that is gone gives up its own.
const key = (path) => `cameo.lease:${path}`;
export function page_lease(path) {
  try {
    const owner = localStorage.getItem(key(path));
    if (owner && (owner === me || live.has(owner))) return false;
    localStorage.setItem(key(path), me);
  } catch {}
  return true;
}
export function page_release(path) { try { if (localStorage.getItem(key(path)) === me) localStorage.removeItem(key(path)); } catch {} }

// --- Files on the computer ---

const accept = (extensions) => extensions.split(",").map((e) => `.${e}`);
const mime = { cameo: "application/x-cameo-craft", pdf: "application/pdf", svg: "image/svg+xml", gcode: "text/x-gcode" };
const extension = (name) => name.split(".").pop().toLowerCase();

async function same(handle) {
  for (const [path, known] of handles) if (await handle.isSameEntry(known.handle).catch(() => false)) return path;
  return null;
}

function bind(path, handle, time) {
  handles.set(path, { handle, time });
  if (path.endsWith(".cameo")) change(HANDLES, (s) => s.put({ handle, time }, path));
}

// The app's path for a file from the computer, and its bytes.
async function take(file, handle) {
  const name = file.name.replaceAll("/", "-") || "File";
  const path = (handle && await same(handle)) || `/Files/${crypto.randomUUID?.().slice(0, 8) ?? Date.now()}/${name}`;
  const bytes = new Uint8Array(await file.arrayBuffer());
  if (handle) bind(path, handle, file.lastModified);
  // Artwork is read once and lives on in the design. A project stays under Recent.
  if (extension(name) === "cameo") page_keep(path, bytes, Date.now());
  return [path, bytes];
}

function choose_with_input(extensions) {
  return new Promise((ok) => {
    const input = Object.assign(document.createElement("input"), { type: "file", hidden: true });
    // iOS greys out files whose extension it doesn't know, .cameo among them.
    if (!/iP(hone|ad|od)|Macintosh.*Mobile/.test(navigator.userAgent)) input.accept = accept(extensions).join();
    input.addEventListener("change", () => { ok(input.files[0] ?? null); input.remove(); });
    input.addEventListener("cancel", () => { ok(null); input.remove(); });
    document.body.append(input);
    input.click();
  });
}

const framed = (() => { try { return window.top !== window && !window.top.document; } catch { return true; } })();
const pickers = "showOpenFilePicker" in window && !framed;

export async function page_open_file(title, extensions) {
  let file, handle = null;
  if (pickers) {
    try {
      [handle] = await window.showOpenFilePicker({ types: [{ description: title, accept: { "application/octet-stream": accept(extensions) } }] });
      file = await handle.getFile();
    } catch (e) { if (e.name === "AbortError") return null; throw e; }
  } else file = await choose_with_input(extensions);
  return file && take(file, handle);
}

// Where a save goes: a path of the app, bound to a file on the computer, or a
// download, or null when the user backs out.
export async function page_save_file(title, name, kind) {
  const project = kind === "cameo";
  if (pickers) {
    try {
      const handle = await window.showSaveFilePicker({
        suggestedName: name, types: [{ description: title, accept: { [mime[kind] ?? "application/octet-stream"]: [`.${kind}`] } }],
      });
      const path = (await same(handle)) ?? `/Files/${crypto.randomUUID().slice(0, 8)}/${handle.name}`;
      bind(path, handle, null);
      return path;
    } catch (e) { if (e.name === "AbortError") return null; throw e; }
  }
  const answer = await ask_name(title, name, kind, project);
  if (!answer) return null;
  const folder = answer.keep ? "Files" : "Downloads";
  return `/${folder}/${crypto.randomUUID?.().slice(0, 8) ?? Date.now()}/${answer.name}`;
}

// Show a dialog of the page and return which button closed it.
function ask(dialog) {
  return new Promise((ok) => {
    // The app listens on the document for keys.
    for (const type of ["keydown", "keyup", "keypress", "paste", "copy", "cut"]) dialog.addEventListener(type, (e) => e.stopPropagation());
    dialog.addEventListener("close", () => { dialog.remove(); document.querySelector("canvas")?.focus(); ok(dialog.returnValue); });
    document.body.append(dialog);
    dialog.showModal();
  });
}

// Browsers without a save picker get this small one.
function ask_name(title, name, kind, project) {
  return new Promise((ok) => {
    const dialog = document.createElement("dialog");
    dialog.className = "ask";
    dialog.innerHTML = `<form method="dialog"><h2></h2><label for="ask-name">Name</label><input id="ask-name" autocomplete="off" spellcheck="false" required>
      <p></p><div><button value="" formnovalidate>Cancel</button><button value="file">Download</button><button value="keep">Save in this browser</button></div></form>`;
    dialog.querySelector("h2").textContent = title;
    const input = dialog.querySelector("input"), stem = name.replace(new RegExp(`\\.${kind}$`, "i"), "");
    input.value = stem;
    const keep = dialog.querySelector('[value="keep"]'), file = dialog.querySelector('[value="file"]');
    dialog.querySelector("p").textContent = project
      ? "Projects saved in this browser are listed under Recent. Download one to use it elsewhere." : "";
    if (project) keep.classList.add("main"); else { keep.remove(); file.classList.add("main"); }
    // Return presses the first button that sends the form.
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); (project ? keep : file).click(); } });
    ask(dialog).then((answer) => {
      const typed = input.value.trim().replace(/[/\\:]/g, "-");
      if (!answer || !typed) return ok(null);
      if (answer === "file" && project) next_download = true;
      ok({ name: typed.toLowerCase().endsWith(`.${kind}`) ? typed : `${typed}.${kind}`, keep: project });
    });
    input.select();
  });
}
let next_download = false;

export function page_download(path, bytes) {
  const name = path.split("/").pop();
  const url = URL.createObjectURL(new Blob([bytes], { type: mime[extension(name)] ?? "application/octet-stream" }));
  const link = Object.assign(document.createElement("a"), { href: url, download: name });
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

// Bring the app's copy of `path` up to date with the file on the computer.
// Without access to it, the copy is what there is.
export async function page_refresh(path) {
  const known = handles.get(path);
  try {
    const asked = { mode: "readwrite" };
    if (await known.handle.queryPermission(asked) !== "granted" && await known.handle.requestPermission(asked) !== "granted") return;
    const file = await known.handle.getFile();
    if (file.lastModified === known.time) return;
    const bytes = new Uint8Array(await file.arrayBuffer());
    bind(path, known.handle, file.lastModified);
    page_keep(path, bytes, Date.now());
    app.changed(path, bytes, Date.now());
  } catch {}
}

const writing = new Map();
// The app wrote `path`. Send it on to the file on the computer behind it.
export function page_written(path, bytes) {
  if (next_download) { next_download = false; page_download(path, bytes); }
  const known = handles.get(path);
  if (!known) return;
  const before = writing.get(path) ?? Promise.resolve();
  writing.set(path, before.then(async () => {
    const { handle } = known, name = handle.name;
    try {
      const asked = { mode: "readwrite" };
      if (await handle.queryPermission(asked) !== "granted" && await handle.requestPermission(asked) !== "granted")
        return problem(`${name} on this computer wasn’t changed: the browser wasn’t allowed to. Your work is kept in this browser.`);
      // Another program may have saved it meanwhile.
      if (known.time !== null && (await handle.getFile()).lastModified !== known.time)
        return problem(`${name} changed on this computer since you opened it, so it wasn’t replaced. Use Save As to keep your edits in a different file.`);
      const out = await handle.createWritable();
      await out.write(bytes);
      await out.close();
      bind(path, handle, (await handle.getFile()).lastModified);
    } catch (e) { problem(`Couldn’t write ${name} on this computer. ${e.message} Use Save As to try another place.`); }
  }));
}

// Files dropped on the page, or opened with the installed app.
async function arrive(items) {
  const paths = [];
  for (const [file, handle] of items) {
    try { const [path, bytes] = await take(file, handle); app.changed(path, bytes, Date.now()); paths.push(path); }
    catch (e) { problem(`Couldn’t read ${file.name}. ${e.message}`); }
  }
  if (paths.length) app.incoming(paths);
}
addEventListener("dragover", (e) => e.preventDefault());
addEventListener("drop", async (e) => {
  e.preventDefault();
  const items = [...(e.dataTransfer?.items ?? [])].filter((i) => i.kind === "file")
    .map((i) => [i.getAsFile(), i.getAsFileSystemHandle?.().catch(() => null)]);
  const files = [];
  for (const [file, handle] of items) {
    const kind = (await handle) ?? null;
    if (file && kind?.kind !== "directory") files.push([file, kind]);
  }
  arrive(files);
}, true);
window.launchQueue?.setConsumer(async ({ files }) => {
  if (files?.length) arrive(await Promise.all(files.map(async (handle) => [await handle.getFile(), handle])));
});

// --- The rest of the page ---

export function page_print(bytes) {
  const url = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
  // Phones and Safari don't print a framed PDF. A tab of its own has a print button.
  const own_tab = () => { if (!window.open(url, "_blank")) page_download("/print-sheet.pdf", bytes); };
  if (/Android|iP(hone|ad|od)/.test(navigator.userAgent) || navigator.pdfViewerEnabled === false || /^((?!chrome|android).)*safari/i.test(navigator.userAgent)) return own_tab();
  document.getElementById("print-sheet")?.remove();
  const frame = Object.assign(document.createElement("iframe"), { id: "print-sheet", src: url });
  frame.style.cssText = "position:fixed;right:0;bottom:0;width:1px;height:1px;border:0;opacity:0";
  frame.onload = () => { try { frame.contentWindow.focus(); frame.contentWindow.print(); } catch { own_tab(); } };
  document.body.append(frame);
}

export function page_new_window() { return !!window.open(location.pathname, "_blank"); }
export function page_reload() { unsaved = false; location.reload(); }
export function page_mode(light) { try { localStorage.setItem("cameo.tone", light ? "light" : "dark"); } catch {} document.documentElement.dataset.tone = light ? "light" : "dark"; }
export function page_light() { try { return localStorage.getItem("cameo.tone") === "light"; } catch { return false; } }
export function page_title(title) { document.title = title; }
export function page_ready() { document.getElementById("loading")?.remove(); }

// --- Fonts ---

const font_file = async (file) => [file.name, new Uint8Array(await file.arrayBuffer())];

// Chrome and Edge can list the computer's fonts once the user allows it.
// Elsewhere the user picks a font file. Returns [[name, bytes], …].
export async function page_add_fonts() {
  if (!("queryLocalFonts" in window) || framed) {
    const file = await choose_with_input("ttf,otf,ttc");
    return file ? [await font_file(file)] : [];
  }
  let fonts;
  try { fonts = await window.queryLocalFonts(); } catch { fonts = []; }
  const families = Map.groupBy(fonts, (font) => font.family);
  const dialog = document.createElement("dialog");
  dialog.className = "ask fonts";
  dialog.innerHTML = `<form method="dialog"><h2>Add a font</h2><label for="ask-font">Search this computer’s fonts</label>
    <input id="ask-font" type="search" autocomplete="off" spellcheck="false"><ul></ul><p role="status"></p>
    <div><button value="" formnovalidate>Cancel</button><button value="file">Choose a font file…</button></div></form>`;
  const input = dialog.querySelector("input"), list = dialog.querySelector("ul"), said = dialog.querySelector("p");
  const show = () => {
    const words = input.value.trim().toLowerCase();
    const found = [...families.keys()].filter((name) => name.toLowerCase().includes(words));
    list.replaceChildren(...found.slice(0, 200).map((name) => {
      const item = document.createElement("li"), button = Object.assign(document.createElement("button"), { value: `font:${name}`, textContent: name });
      button.style.fontFamily = JSON.stringify(name);
      item.append(button);
      return item;
    }));
    said.textContent = !families.size ? "The browser didn’t share this computer’s fonts. Choose a font file instead, or allow fonts for this page in its settings."
      : found.length ? "" : "No font matches.";
  };
  input.addEventListener("input", show);
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); list.querySelector("button")?.click(); } });
  show();
  const answer = await ask(dialog);
  if (answer === "file") {
    const file = await choose_with_input("ttf,otf,ttc");
    return file ? [await font_file(file)] : [];
  }
  if (!answer.startsWith("font:")) return [];
  return Promise.all(families.get(answer.slice(5)).map(async (font) => [`${font.postscriptName}.ttf`, new Uint8Array(await (await font.blob()).arrayBuffer())]));
}
