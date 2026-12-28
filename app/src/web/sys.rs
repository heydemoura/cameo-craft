//! The computer as a browser page sees it. Paths look like the desktop's, but
//! the files live in memory and are kept in IndexedDB. A path can stand for a
//! file the user picked on the computer; page.js passes writes on to it.
//!
//! There are no threads: `thread::spawn` runs its work at once.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

pub use web_time::Instant;

#[wasm_bindgen(module = "/src/web/page.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn page_open(callbacks: &JsValue) -> Result<JsValue, JsValue>;
    fn page_keep(path: &str, bytes: js_sys::Uint8Array, time: f64);
    fn page_forget(path: &str);
    fn page_lease(path: &str) -> bool;
    fn page_release(path: &str);
    fn page_unsaved(now: bool);
    async fn page_refresh(path: &str);
    fn page_bound(path: &str) -> bool;
    fn page_confirm(question: &str) -> bool;
    fn page_stopped(why: &str);
    fn page_persist();
    fn page_open_file(title: &str, extensions: &str) -> js_sys::Promise;
    fn page_save_file(title: &str, name: &str, kind: &str) -> js_sys::Promise;
    fn page_download(path: &str, bytes: js_sys::Uint8Array);
    fn page_written(path: &str, bytes: js_sys::Uint8Array);
    fn page_print(bytes: js_sys::Uint8Array);
    fn page_new_window() -> bool;
    fn page_reload();
    fn page_mode(light: bool);
    fn page_light() -> bool;
    fn page_title(title: &str);
    fn page_ready();
}

struct Entry {
    bytes: Rc<Vec<u8>>,
    time: SystemTime,
}

thread_local! {
    static FILES: RefCell<BTreeMap<PathBuf, Entry>> = const { RefCell::new(BTreeMap::new()) };
    static PROBLEMS: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
    static INCOMING: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
    static WAKE: RefCell<Option<craft::egui::Context>> = const { RefCell::new(None) };
    static UNSAVED: Cell<bool> = const { Cell::new(false) };
    static LIGHT: Cell<Option<bool>> = const { Cell::new(None) };
    static READY: Cell<bool> = const { Cell::new(false) };
}

/// Draw another frame.
pub fn wake() {
    WAKE.with_borrow(|ctx| if let Some(ctx) = ctx { ctx.request_repaint() });
}

fn at(ms: f64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms.max(0.0) as u64)
}

/// `SystemTime::now` panics in a page.
pub fn now() -> SystemTime {
    at(js_sys::Date::now())
}

fn text(e: &JsValue) -> String {
    e.dyn_ref::<js_sys::Error>().map_or_else(|| "The browser refused.".into(), |e| String::from(e.message()))
}

/// Load what the browser kept. Call once, before the app starts.
pub async fn start() -> Result<(), String> {
    std::panic::set_hook(Box::new(|panic| page_stopped(&panic.to_string())));
    let callbacks = js_sys::Object::new();
    let set = |name: &str, f: JsValue| { let _ = js_sys::Reflect::set(&callbacks, &name.into(), &f); };
    set("changed", Closure::<dyn FnMut(String, Option<Vec<u8>>, f64)>::new(|path: String, bytes: Option<Vec<u8>>, time| {
        FILES.with_borrow_mut(|files| match bytes {
            Some(bytes) => { files.insert(path.into(), Entry { bytes: Rc::new(bytes), time: at(time) }); }
            None => { files.remove(Path::new(&path)); }
        });
        wake();
    }).into_js_value());
    set("incoming", Closure::<dyn FnMut(Vec<String>)>::new(|paths: Vec<String>| {
        INCOMING.with_borrow_mut(|list| list.extend(paths.into_iter().map(PathBuf::from)));
        wake();
    }).into_js_value());
    set("problem", Closure::<dyn FnMut(String)>::new(|what| {
        PROBLEMS.with_borrow_mut(|list| list.push(what));
        wake();
    }).into_js_value());
    let kept = page_open(&callbacks).await.map_err(|e| text(&e))?;
    FILES.with_borrow_mut(|files| for item in js_sys::Array::from(&kept).iter() {
        let item = js_sys::Array::from(&item);
        if let Some(path) = item.get(0).as_string() {
            let bytes = js_sys::Uint8Array::new(&item.get(1)).to_vec();
            files.insert(path.into(), Entry { bytes: Rc::new(bytes), time: at(item.get(2).as_f64().unwrap_or(0.0)) });
        }
    });
    fonts::start();
    Ok(())
}

/// The window to wake when something arrives.
pub fn attach(ctx: &craft::egui::Context) {
    WAKE.with_borrow_mut(|slot| *slot = Some(ctx.clone()));
}

/// The first frame is on screen: take the loading screen away.
pub fn ready() {
    if !READY.replace(true) { page_ready(); }
}

/// What went wrong with a file after the app had moved on.
pub fn take_problem() -> Option<String> {
    PROBLEMS.with_borrow_mut(|list| (!list.is_empty()).then(|| list.remove(0)))
}

/// Files dropped on the page or opened with the installed app.
pub fn take_incoming() -> Vec<PathBuf> {
    INCOMING.with_borrow_mut(std::mem::take)
}

/// Open a project of the Recent list: the file on the computer may have
/// changed since, so the page looks at it first.
pub fn open_recent(path: PathBuf) {
    wasm_bindgen_futures::spawn_local(async move {
        let name = path.to_string_lossy().into_owned();
        if page_bound(&name) { page_refresh(&name).await; }
        INCOMING.with_borrow_mut(|list| list.push(path));
        wake();
    });
}

/// Ask before the tab closes while there is unsaved work.
pub fn unsaved(now: bool) {
    if UNSAVED.replace(now) != now { page_unsaved(now); }
}

/// Where a project lives, for people.
pub fn place(path: &Path) -> &'static str {
    if page_bound(&path.to_string_lossy()) { "On this computer" } else { "In this browser" }
}

/// Drop the browser's copy of a project. Asks first when there is no other.
pub fn discard(path: &Path) -> bool {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let sure = page_bound(&path.to_string_lossy()) || !exists(path)
        || page_confirm(&format!("Delete “{name}”? It’s kept only in this browser, and this can’t be undone."));
    if sure { let _ = fs::remove_file(path); }
    sure
}

pub fn print(pdf: &[u8]) {
    page_print(pdf.into());
}

pub fn new_window() -> bool {
    page_new_window()
}

pub fn reload() {
    page_reload();
}

pub fn remember_mode(light: bool) {
    if LIGHT.replace(Some(light)) != Some(light) { page_mode(light); }
}

pub fn title(title: &str) {
    thread_local!(static SHOWN: RefCell<String> = const { RefCell::new(String::new()) });
    SHOWN.with_borrow_mut(|shown| if shown != title {
        title.clone_into(shown);
        page_title(title);
    });
}

pub fn prefers_light() -> bool {
    page_light()
}

pub fn data_dir() -> Option<PathBuf> {
    Some("/Data".into())
}

pub fn exists(path: &Path) -> bool {
    fs::metadata(path).is_ok()
}

pub fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// A path as people should read it: the folders of the page mean nothing to them.
pub fn shown(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Every path of the page is absolute already.
pub fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    Ok(path.to_owned())
}

/// A file as it was when it was read or written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    len: usize,
    time: SystemTime,
}

impl FileStamp {
    pub fn at(path: &Path) -> Option<Self> {
        FILES.with_borrow(|files| files.get(path).map(|f| Self { len: f.bytes.len(), time: f.time }))
    }

    pub fn metadata_only_change(self, _: Self) -> bool {
        false
    }
}

#[path = "fonts.rs"]
pub mod fonts;

pub mod thread {
    use std::time::Duration;

    pub struct JoinHandle<T>(T);

    impl<T> JoinHandle<T> {
        pub fn is_finished(&self) -> bool {
            true
        }

        pub fn join(self) -> std::thread::Result<T> {
            Ok(self.0)
        }
    }

    pub fn spawn<T>(work: impl FnOnce() -> T) -> JoinHandle<T> {
        JoinHandle(work())
    }

    #[derive(Default)]
    pub struct Builder;

    impl Builder {
        pub fn new() -> Self {
            Self
        }

        pub fn name(self, _: String) -> Self {
            self
        }

        pub fn spawn<T>(self, work: impl FnOnce() -> T) -> std::io::Result<JoinHandle<T>> {
            Ok(spawn(work))
        }
    }

    #[expect(dead_code, reason = "the same names as std::thread")]
    pub fn sleep(_: Duration) {}
}

pub mod fs {
    use super::*;
    use std::io::{self, Read, Seek, SeekFrom, Write};

    pub use std::fs::TryLockError;

    fn missing() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "The file is no longer there.")
    }

    #[derive(Clone, Copy)]
    pub struct Metadata {
        len: Option<usize>,
        time: SystemTime,
    }

    impl Metadata {
        pub fn is_file(&self) -> bool {
            self.len.is_some()
        }

        pub fn is_dir(&self) -> bool {
            self.len.is_none()
        }

        pub fn modified(&self) -> io::Result<SystemTime> {
            Ok(self.time)
        }
    }

    pub fn metadata(path: &Path) -> io::Result<Metadata> {
        FILES.with_borrow(|files| {
            if let Some(file) = files.get(path) {
                return Ok(Metadata { len: Some(file.bytes.len()), time: file.time });
            }
            // Folders exist through the files in them.
            files.iter().find(|(p, _)| p.starts_with(path)).map(|(_, f)| Metadata { len: None, time: f.time }).ok_or_else(missing)
        })
    }

    pub fn symlink_metadata(path: &Path) -> io::Result<Metadata> {
        metadata(path)
    }

    pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
        FILES.with_borrow(|files| files.get(path.as_ref()).map(|f| f.bytes.to_vec()).ok_or_else(missing))
    }

    pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
        String::from_utf8(read(path)?).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
        put(path.as_ref(), bytes.as_ref().to_vec());
        Ok(())
    }

    pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        FILES.with_borrow_mut(|files| files.remove(path)).ok_or_else(missing)?;
        if !volatile(path) { page_forget(&path.to_string_lossy()); }
        Ok(())
    }

    pub fn remove_dir(_: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn create_dir_all(_: impl AsRef<Path>) -> io::Result<()> {
        Ok(())
    }

    #[derive(Default)]
    pub struct DirBuilder;

    impl DirBuilder {
        pub fn new() -> Self {
            Self
        }

        pub fn create(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }
    }

    pub struct DirEntry {
        path: PathBuf,
        folder: bool,
    }

    #[derive(Clone, Copy)]
    pub struct FileType(bool);

    impl FileType {
        pub fn is_dir(&self) -> bool {
            self.0
        }
    }

    impl DirEntry {
        pub fn path(&self) -> PathBuf {
            self.path.clone()
        }

        pub fn file_name(&self) -> std::ffi::OsString {
            self.path.file_name().unwrap_or_default().to_owned()
        }

        pub fn file_type(&self) -> io::Result<FileType> {
            Ok(FileType(self.folder))
        }
    }

    pub fn read_dir(dir: &Path) -> io::Result<std::vec::IntoIter<io::Result<DirEntry>>> {
        let mut found: Vec<io::Result<DirEntry>> = vec![];
        let mut last = None;
        FILES.with_borrow(|files| for path in files.keys() {
            let Ok(rest) = path.strip_prefix(dir) else { continue };
            let mut parts = rest.components();
            let Some(first) = parts.next() else { continue };
            let first = dir.join(first);
            if last.as_ref() == Some(&first) { continue; }
            found.push(Ok(DirEntry { path: first.clone(), folder: parts.next().is_some() }));
            last = Some(first);
        });
        if found.is_empty() { Err(missing()) } else { Ok(found.into_iter()) }
    }

    /// Lock files mean nothing once the page is gone.
    fn volatile(path: &Path) -> bool {
        path.extension().is_some_and(|ext| ext == "lock")
    }

    /// Every finished write ends here.
    pub(super) fn put(path: &Path, bytes: Vec<u8>) {
        let name = path.to_string_lossy();
        let js = || js_sys::Uint8Array::from(&bytes[..]);
        if path.starts_with("/Downloads") { return page_download(&name, js()); }
        if path.starts_with("/Files") {
            page_written(&name, js());
            // Exported drawings and sheets belong to the computer alone.
            if !crate::files::is_project(path) { return; }
            page_persist();
        }
        let time = js_sys::Date::now();
        if !volatile(path) { page_keep(&name, js(), time); }
        FILES.with_borrow_mut(|files| files.insert(path.to_owned(), Entry { bytes: Rc::new(bytes), time: at(time) }));
    }

    /// Reads from a copy. Writes reach the page when the file is dropped, or
    /// when `atomic` publishes them.
    pub struct File {
        path: Option<PathBuf>,
        bytes: Rc<Vec<u8>>,
        place: usize,
        dirty: bool,
        leased: Cell<bool>,
    }

    #[derive(Clone, Copy, Default)]
    pub struct OpenOptions {
        write: bool,
        create: bool,
        truncate: bool,
    }

    impl OpenOptions {
        pub fn read(&mut self, _: bool) -> &mut Self {
            self
        }

        pub fn write(&mut self, on: bool) -> &mut Self {
            self.write = on;
            self
        }

        pub fn create(&mut self, on: bool) -> &mut Self {
            self.create = on;
            self
        }

        pub fn truncate(&mut self, on: bool) -> &mut Self {
            self.truncate = on;
            self
        }

        pub fn open(&self, path: impl AsRef<Path>) -> io::Result<File> {
            let path = path.as_ref();
            if !super::is_file(path) {
                if !(self.write && self.create) { return Err(missing()); }
                put(path, vec![]);
            }
            let mut file = File::open(path)?;
            if self.truncate { file.bytes = Rc::default(); }
            Ok(file)
        }
    }

    impl File {
        pub fn options() -> OpenOptions {
            OpenOptions::default()
        }

        pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
            let path = path.as_ref();
            let bytes = FILES.with_borrow(|files| files.get(path).map(|f| f.bytes.clone())).ok_or_else(missing)?;
            Ok(Self { path: Some(path.to_owned()), bytes, place: 0, dirty: false, leased: Cell::new(false) })
        }

        /// In memory only, for `atomic` to publish.
        pub(super) fn scratch() -> Self {
            Self { path: None, bytes: Rc::default(), place: 0, dirty: false, leased: Cell::new(false) }
        }

        pub(super) fn into_bytes(mut self) -> Vec<u8> {
            Rc::unwrap_or_clone(std::mem::take(&mut self.bytes))
        }

        pub fn try_lock(&self) -> Result<(), TryLockError> {
            let Some(path) = &self.path else { return Ok(()) };
            if !page_lease(&path.to_string_lossy()) { return Err(TryLockError::WouldBlock); }
            self.leased.set(true);
            Ok(())
        }

        /// Pages can't wait for each other. Each change is short, and other
        /// tabs hear of it.
        pub fn lock(&self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let Some(path) = &self.path else { return };
            if self.leased.get() { page_release(&path.to_string_lossy()); }
            if self.dirty { put(path, self.bytes.to_vec()); }
        }
    }

    impl Read for File {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = (&self.bytes[self.place.min(self.bytes.len())..]).read(buf)?;
            self.place += n;
            Ok(n)
        }
    }

    impl Write for File {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let bytes = Rc::make_mut(&mut self.bytes);
            let end = self.place + buf.len();
            if bytes.len() < end { bytes.resize(end, 0); }
            bytes[self.place..end].copy_from_slice(buf);
            self.place = end;
            self.dirty = true;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let place = match to {
                SeekFrom::Start(n) => Some(n),
                SeekFrom::End(n) => (self.bytes.len() as u64).checked_add_signed(n),
                SeekFrom::Current(n) => (self.place as u64).checked_add_signed(n),
            };
            self.place = place.ok_or(io::ErrorKind::InvalidInput)? as usize;
            Ok(self.place as u64)
        }
    }
}

pub mod atomic {
    use super::*;
    use std::io;

    pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        fs::put(path, bytes.to_vec());
        Ok(())
    }

    pub fn atomic_write_checked(
        path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>, check: impl Fn(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        check(path)?;
        let mut file = fs::File::scratch();
        write(&mut file)?;
        fs::put(path, file.into_bytes());
        Ok(())
    }
}

/// The desktop's file dialogs, by the browser.
pub mod dialogs {
    use super::*;
    use std::collections::VecDeque;

    pub use craft::host::Wake;

    pub enum Answer {
        Cancelled,
        Paths(Vec<PathBuf>),
        Saved { path: PathBuf },
        Unavailable(String),
    }

    #[derive(Default)]
    pub struct FileDialog {
        save: bool,
        title: String,
        extensions: Vec<String>,
        name: String,
    }

    impl FileDialog {
        pub fn open() -> Self {
            Self::default()
        }

        pub fn save() -> Self {
            Self { save: true, ..Self::default() }
        }

        pub fn title(self, title: &str) -> Self {
            Self { title: title.into(), ..self }
        }

        pub fn filter(self, _: &str, extensions: &[&str]) -> Self {
            Self { extensions: extensions.iter().map(|e| (*e).to_owned()).collect(), ..self }
        }

        pub fn file_name(self, name: impl Into<String>) -> Self {
            Self { name: name.into(), ..self }
        }

        async fn show(self) -> Answer {
            let extensions = self.extensions.join(",");
            let shown = if self.save { page_save_file(&self.title, &self.name, &extensions) } else { page_open_file(&self.title, &extensions) };
            match JsFuture::from(shown).await {
                Err(e) => Answer::Unavailable(text(&e)),
                Ok(none) if none.is_null() || none.is_undefined() => Answer::Cancelled,
                Ok(path) if self.save => path.as_string().map_or(Answer::Cancelled, |path| Answer::Saved { path: path.into() }),
                Ok(file) => {
                    let file = js_sys::Array::from(&file);
                    let path = PathBuf::from(file.get(0).as_string().unwrap_or_default());
                    let entry = Entry { bytes: Rc::new(js_sys::Uint8Array::new(&file.get(1)).to_vec()), time: now() };
                    FILES.with_borrow_mut(|files| files.insert(path.clone(), entry));
                    Answer::Paths(vec![path])
                }
            }
        }
    }

    pub struct Dialogs<T> {
        wake: Wake,
        waiting: VecDeque<(FileDialog, T)>,
        open: Option<T>,
        answer: Rc<RefCell<Option<Answer>>>,
    }

    impl<T> Dialogs<T> {
        pub fn new(wake: Wake) -> Self {
            Self { wake, waiting: VecDeque::new(), open: None, answer: Rc::default() }
        }

        pub fn is_open(&self) -> bool {
            self.open.is_some()
        }

        pub fn queued(&self) -> usize {
            self.waiting.len()
        }

        pub fn ask(&mut self, dialog: FileDialog, then: T) {
            self.waiting.push_back((dialog, then));
        }

        pub fn show_pending(&mut self) {
            if self.open.is_some() { return; }
            let Some((dialog, then)) = self.waiting.pop_front() else { return };
            self.open = Some(then);
            let (answer, wake) = (self.answer.clone(), self.wake.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let got = dialog.show().await;
                *answer.borrow_mut() = Some(got);
                wake.wake();
            });
        }

        pub fn take_answers(&mut self) -> Vec<(T, Answer)> {
            let Some(answer) = self.answer.borrow_mut().take() else { return vec![] };
            self.open.take().map(|then| (then, answer)).into_iter().collect()
        }
    }
}
