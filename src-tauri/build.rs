fn main() {
    let lib = pkg_config::Config::new()
        .atleast_version("0.20")
        .probe("libraw")
        .expect("LibRaw >= 0.20 is required to render CR2 files");
    let mut build = cc::Build::new();
    build.file("src/raw_render.c");
    // Arch makepkg may set GCC LTO flags. Rust's bundled lld cannot
    // consume GCC LTO objects, so keep this small C adapter as native code.
    // cc appends environment flags after explicit flags. Override LTO in
    // those flags as well, while retaining the distribution's other flags.
    let cflags: Vec<_> = std::env::vars_os()
        .filter(|(key, _)| {
            let key = key.to_string_lossy();
            key == "CFLAGS" || key.starts_with("CFLAGS_") || key.ends_with("_CFLAGS")
        })
        .collect();
    for (key, mut value) in cflags {
        value.push(" -fno-lto");
        std::env::set_var(key, value);
    }
    build.flag("-fno-lto");
    for path in lib.include_paths { build.include(path); }
    build.compile("canon_raw_render");
    println!("cargo:rerun-if-changed=src/raw_render.c");
    tauri_build::build()
}
