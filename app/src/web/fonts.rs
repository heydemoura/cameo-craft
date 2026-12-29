//! A page can't read the computer's fonts, so the app brings some, and keeps
//! the ones the user adds.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use craft::font_catalog::{Catalog, Limits, Source};
use wasm_bindgen::prelude::*;

use super::fs;

macro_rules! bundled {
    ($($file:literal)+) => { [$(include_bytes!(concat!("../../../web/fonts/", $file)) as &[u8]),+] };
}

const BUNDLED: [&[u8]; 19] = bundled! {
    "AbrilFatface-Regular.ttf"
    "AlfaSlabOne-Regular.ttf"
    "Allura-Regular.ttf"
    "AmaticSC-Bold.ttf"
    "Anton-Regular.ttf"
    "BebasNeue-Regular.ttf"
    "Cookie-Regular.ttf"
    "CourierPrime-Regular.ttf"
    "GreatVibes-Regular.ttf"
    "KaushanScript-Regular.ttf"
    "Lobster-Regular.ttf"
    "LuckiestGuy-Regular.ttf"
    "Pacifico-Regular.ttf"
    "PermanentMarker-Regular.ttf"
    "Poppins-Bold.ttf"
    "Poppins-Regular.ttf"
    "Sacramento-Regular.ttf"
    "StardosStencil-Bold.ttf"
    "StardosStencil-Regular.ttf"
};

/// The family new text starts in.
pub const FIRST: &str = "Poppins";

const DIR: &str = "/Data/Cameo Craft/fonts";

#[wasm_bindgen(module = "/src/web/page.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn page_add_fonts() -> Result<JsValue, JsValue>;
}

fn add(bytes: Vec<u8>) -> Option<String> {
    Catalog::global().add_bytes(bytes, Source::User, &Limits::default()).ok()?.first().map(|face| face.family.clone())
}

pub fn start() {
    for font in BUNDLED { let _ = Catalog::global().add_static(font, Source::Bundled); }
    for file in fs::read_dir(Path::new(DIR)).into_iter().flatten().flatten() {
        if let Ok(bytes) = fs::read(file.path()) { add(bytes); }
    }
}

/// What came of the last `choose`: the family added.
#[derive(Clone, Default)]
pub struct Chosen(Rc<Cell<Option<Result<String, String>>>>);

impl Chosen {
    pub fn take(&self) -> Option<Result<String, String>> {
        self.0.take()
    }

    /// Ask for a font of this computer, or a font file, and keep it.
    pub fn choose(&self) {
        let slot = self.0.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let files = match page_add_fonts().await {
                Ok(files) => files,
                Err(error) => { slot.set(Some(Err(super::text(&error)))); return super::wake(); }
            };
            let mut family = None;
            let mut some = false;
            for file in js_sys::Array::from(&files).iter() {
                some = true;
                let file = js_sys::Array::from(&file);
                let name = file.get(0).as_string().unwrap_or_default().replace('/', "-");
                let bytes = js_sys::Uint8Array::new(&file.get(1)).to_vec();
                if let Some(added) = add(bytes.clone()) {
                    let _ = fs::write(Path::new(DIR).join(name), bytes);
                    family.get_or_insert(added);
                }
            }
            if some { slot.set(Some(family.ok_or_else(|| "That file isn’t a font Cameo Craft can read. Use a TTF or OTF file.".into()))); }
            super::wake();
        });
    }
}
