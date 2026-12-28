//! Windows reads the icon, the version and the application manifest from the executable itself.
use rune_update::win_install::resources::{Resources, embed};
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=ZACK_UPDATE_PUBLIC_KEY");
    println!("cargo:rerun-if-env-changed=ZACK_UPDATE_FEED");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let resources = Resources::new(
        Path::new("assets/icon/zack.ico"),
        Path::new("assets/zack-app.manifest"),
        "zack-app.exe",
        env!("CARGO_PKG_VERSION"),
    )
    .names("Zack", "Zack", "Zack");
    if let Err(e) = embed(&resources) {
        panic!("{e}");
    }
}
