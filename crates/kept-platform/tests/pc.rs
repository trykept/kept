#![cfg(windows)]

#[test]
fn a_pc_has_all_its_parts() {
    let pc = kept_platform::pc::look(&std::env::temp_dir().join("not there yet"));
    println!("{pc:#?}");
    assert!(!pc.processor.is_empty());
    assert!(pc.threads > 0 && pc.memory > 1_000_000_000 && pc.free > 0 && pc.screen_height > 0);
}
