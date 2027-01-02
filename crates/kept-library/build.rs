include!("../../lang/split.rs");

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations(languages("kept-library"));
    if let Err(e) = slint_build::compile_with_config("ui/main.slint", config) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
