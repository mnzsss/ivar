#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn an_opencode_layer_between_the_session_and_the_hall_root_is_refused() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let hall = dir.join("hall");
    let view = hall.join(".ivar/features/f/sessions/s");
    std::fs::create_dir_all(&view).unwrap();
    // The hall root's own config and the view's commands are never stray.
    std::fs::create_dir_all(hall.join(".opencode/plugins")).unwrap();
    std::fs::write(hall.join(".opencode/plugins/ivar.js"), "").unwrap();
    std::fs::write(hall.join("opencode.json"), "{}").unwrap();
    std::fs::create_dir_all(view.join(".opencode/commands")).unwrap();
    std::fs::create_dir_all(hall.join(".ivar/features/f/.opencode/plugins")).unwrap();
    preflight(&hall, &view).unwrap();

    for planted in [
        hall.join(".ivar/features/f/.opencode/plugin/x.ts"),
        hall.join(".ivar/features/f/.opencode/plugins/x.ts"),
        hall.join(".ivar/features/f/opencode.jsonc"),
        view.join(".opencode/package.json"),
        hall.join(".ivar/.opencode/opencode.json"),
    ] {
        std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
        std::fs::write(&planted, "").unwrap();
        let failure = preflight(&hall, &view).unwrap_err();
        assert_eq!(failure.code, "harness.opencode_stray_config_layer");
        assert!(failure.what.contains(".opencode") || failure.what.contains("opencode.json"));
        std::fs::remove_file(&planted).unwrap();
        preflight(&hall, &view).unwrap();
    }
}
