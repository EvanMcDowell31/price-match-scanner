//! Test-only helpers: an EAN/UPC encoder built from the GS1 tables, image
//! degradations, a Y4M writer for Chromium's fake camera, and a fixture loader.

#[cfg(test)]
mod tests {
    #[test]
    fn builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "pms-testkit");
    }
}
