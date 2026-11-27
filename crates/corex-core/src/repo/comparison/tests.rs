use super::*;

#[test]
fn parses_renames_and_plain_changes() {
    let parsed = parse_name_status("M\0a.rs\0R100\0old.rs\0new.rs\0D\0gone.rs\0");
    let summary: Vec<_> = parsed
        .iter()
        .map(|item| (item.path.as_str(), item.old_path.as_deref(), item.status))
        .collect();
    assert_eq!(
        summary,
        [
            ("a.rs", None, FileStatus::Modified),
            ("new.rs", Some("old.rs"), FileStatus::Renamed),
            ("gone.rs", None, FileStatus::Deleted),
        ]
    );
}
