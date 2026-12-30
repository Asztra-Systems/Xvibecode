use floem::text::FONT_CONTEXT;

/// The packaged font, and the system's own for what it lacks.
pub const INTERFACE: &str = "eXposition Sans, Segoe UI, Segoe UI Symbol, sans-serif";
pub const CODE: &str = "Cascadia Code, Cascadia Mono, Consolas, monospace";

/// Makes the packaged font known, before the first text is laid out.
pub fn register_fonts() {
    let mut fonts = FONT_CONTEXT.lock();
    for font in [
        include_bytes!("../assets/fonts/eXpositionSans-Regular.ttf").as_slice(),
        include_bytes!("../assets/fonts/eXpositionSans-Medium.ttf").as_slice(),
        include_bytes!("../assets/fonts/eXpositionSans-Semibold.ttf").as_slice(),
    ] {
        fonts.collection.register_fonts(font.to_vec().into(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packaged_font_is_there_in_three_weights() {
        register_fonts();
        let mut fonts = FONT_CONTEXT.lock();
        let family = fonts.collection.family_by_name("eXposition Sans").expect("the packaged font");
        assert_eq!(family.fonts().len(), 3);
    }
}
