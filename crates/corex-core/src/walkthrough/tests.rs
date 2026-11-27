use super::*;
use serde_json::json;

#[test]
fn cleans_text_like_codiff() {
    let value = json!("  two\n  lines\tand   spaces ...[TRUNCATED]");
    assert_eq!(clean_text(Some(&value), ""), "two lines and spaces");
    assert_eq!(clean_text(Some(&json!(42)), "Chapter"), "Chapter");
    assert_eq!(
        clean_rich(Some(&json!(format!("  {}  ", "a".repeat(4_001)))))
            .chars()
            .count(),
        4_001
    );
    assert_eq!(
        hunk_id_array(Some(&json!([" a ", "a", 3, "", "a  b.txt:unstaged:h1"]))),
        ["a", "a  b.txt:unstaged:h1"]
    );
}
