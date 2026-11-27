use super::*;

#[test]
fn detects_generated_paths() {
    for path in [
        "Cargo.lock",
        "web/__snapshots__/a.txt",
        "dist/app.min.js",
        "api/x.pb.go",
        "a.js.map",
    ] {
        assert!(is_generated_path(path), "{path}");
    }
    for path in ["src/main.rs", "web/import.importmap", "generated/real.ts"] {
        assert!(!is_generated_path(path), "{path}");
    }
}

#[test]
fn attribute_true_wins_over_false() {
    let output = "a.rs\0linguist-generated\0false\0a.rs\0gitlab-generated\0true\0b.rs\0linguist-generated\0unset\0c.rs\0linguist-generated\0unspecified\0";
    let states = parse_attribute_states(output);
    assert_eq!(states.get("a.rs"), Some(&true));
    assert_eq!(states.get("b.rs"), Some(&false));
    assert_eq!(states.get("c.rs"), None);
}
