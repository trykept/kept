include!("../../lang/split.rs");

fn main() {
    println!("cargo:rerun-if-changed=../kept-library/ui/parts.slint");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations(languages("kept-setup"));
    if let Err(e) = slint_build::compile_with_config("ui/setup.slint", config) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
