fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if let Err(error) = pkg_config::Config::new()
        .atleast_version("6.0")
        .probe("raylib")
    {
        panic!("Raylib 6 is required. Use `nix develop`.\n{error}");
    }
}
