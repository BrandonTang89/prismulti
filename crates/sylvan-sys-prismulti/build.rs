use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=wrapper/CMakeLists.txt");
    println!("cargo:rerun-if-changed=wrapper/src/sylvan-wrapper.h");
    println!("cargo:rerun-if-changed=wrapper/src/sylvan-wrapper.c");
    println!("cargo:rerun-if-env-changed=CMAKE_TOOLCHAIN_FILE");

    if env::var_os("CARGO_FEATURE_BUILD_SYLVAN").is_none() {
        return;
    }

    let dst = cmake::Config::new("wrapper")
        .define("CMAKE_INSTALL_LIBDIR", "lib")
        .build();

    let lib_dir = PathBuf::from(&dst).join("lib");
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=wrapper");
    println!("cargo:rustc-link-lib=static=sylvan");
    println!("cargo:rustc-link-lib=static=lace");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "linux" || target_os == "freebsd" {
        println!("cargo:rustc-link-lib=m");
    }
}
