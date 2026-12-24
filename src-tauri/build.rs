fn main() {
    tauri_build::build();
    println!("cargo:rerun-if-changed=../ui");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        println!("cargo:rerun-if-changed=src/shell.cpp");
        cc::Build::new()
            .cpp(true)
            .file("src/shell.cpp")
            .flag_if_supported("/std:c++17")
            .flag_if_supported("/utf-8")
            .compile("lumina_shell");
        for lib in [
            "gdiplus", "gdi32", "user32", "ole32", "oleaut32", "shell32", "uuid",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
