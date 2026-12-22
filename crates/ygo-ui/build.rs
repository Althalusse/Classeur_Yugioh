// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. src/lib.rs)

//! Pose l'icône dans l'exécutable Windows (`assets/app.rc`, `assets/icon.ico`).
//!
//! Sans compilateur de ressources (`rc.exe`, du SDK Windows), la compilation
//! va au bout : l'exécutable n'a pas d'icône, et un avertissement le dit.

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let pose = embed_resource::compile("assets/app.rc", embed_resource::NONE).manifest_required();
    if let Err(e) = pose {
        println!("cargo:warning=icône de l'exécutable non posée — {e}");
    }
}
