mod support;

use corex_core::source::{Source, Target, parse_target};
use support::Repo;

fn parse(repo: &Repo, args: &[&str]) -> anyhow::Result<Target> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    parse_target(&args, repo.path())
}

fn source(repo: &Repo, args: &[&str]) -> Option<Source> {
    parse(repo, args).unwrap().source
}

#[test]
fn resolves_targets_like_codiff() {
    let repo = Repo::new();
    repo.write("a.txt", "one\n");
    let first = repo.commit_all("one");
    repo.git(&["branch", "topic"]);
    repo.write("a.txt", "two\n");
    repo.commit_all("two");
    std::fs::create_dir(repo.path().join("sub")).unwrap();

    assert_eq!(source(&repo, &[]), None);
    assert_eq!(
        source(&repo, &["HEAD~1"]),
        Some(Source::Commit("HEAD~1".into()))
    );
    assert_eq!(
        source(&repo, &[&first[..8]]),
        Some(Source::Commit(first[..8].into()))
    );
    assert_eq!(
        source(&repo, &["topic"]),
        Some(Source::Branch("topic".into()))
    );
    assert_eq!(
        source(&repo, &["topic...main"]),
        Some(Source::Range {
            base: "topic".into(),
            head: "main".into(),
            symmetric: true
        })
    );
    assert_eq!(
        source(&repo, &["topic..main"]),
        Some(Source::Range {
            base: "topic".into(),
            head: "main".into(),
            symmetric: false
        })
    );
    // An unknown name in a repository is treated as a branch, which fails later with a clear error.
    assert_eq!(
        source(&repo, &["nope"]),
        Some(Source::Branch("nope".into()))
    );

    let in_sub = parse(&repo, &["sub"]).unwrap();
    assert_eq!(
        (in_sub.repo, in_sub.source),
        (repo.path().join("sub"), None)
    );
    let range_in_sub = parse(&repo, &["HEAD~1..HEAD", "sub"]).unwrap();
    assert_eq!(range_in_sub.repo, repo.path().join("sub"));
    let explicit = parse(&repo, &["topic", "./sub"]).unwrap();
    assert_eq!(
        (explicit.repo, explicit.source),
        (
            repo.path().join("./sub"),
            Some(Source::Branch("topic".into()))
        )
    );
}

#[test]
fn unresolved_ranges_fail_unless_they_name_a_directory() {
    let repo = Repo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("one");
    assert!(parse(&repo, &["nope..HEAD"]).is_err());

    std::fs::create_dir(repo.path().join("v1..v2")).unwrap();
    let target = parse(&repo, &["v1..v2"]).unwrap();
    assert_eq!(
        (target.repo, target.source),
        (repo.path().join("v1..v2"), None)
    );
}

#[test]
fn rejects_review_requests_for_now() {
    let repo = Repo::new();
    for args in [
        &["#75"][..],
        &["pr", "75"],
        &["https://github.com/o/r/pull/1"],
    ] {
        assert!(parse(&repo, args).is_err(), "{args:?}");
    }
}
