fn main() {
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    rune_i18n::codegen::generate(std::path::Path::new("locales"), std::path::Path::new(&out))
        .expect("catalogs in crates/zack-i18n/locales");
}
