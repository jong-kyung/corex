use super::*;

#[test]
fn categorizes_by_role() {
    let cases = [
        ("src/main.rs", Category::Prod),
        ("crates/core/src/lib.rs", Category::Prod),
        ("src/locales/en.json", Category::Prod),
        ("tests/repo.rs", Category::Tests),
        ("src/app.test.tsx", Category::Tests),
        ("web/__snapshots__/a.txt", Category::Tests),
        ("src/view.snap", Category::Tests),
        ("README.md", Category::Other),
        ("Cargo.toml", Category::Other),
        ("Cargo.lock", Category::Other),
        ("scripts/build.ts", Category::Other),
        ("notes.txt", Category::Other),
    ];
    for (path, expected) in cases {
        assert_eq!(category(path), expected, "{path}");
    }
}
