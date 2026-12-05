//! What the repository's workflows keep to, because installed copies run any update signed
//! with the maintainer's key. A workflow is only run once it is on GitHub, the release one
//! only for a version tag: these are read here instead.

use std::path::PathBuf;

/// The workflows: their file name and their text, without the lines that only comment.
fn workflows() -> Vec<(String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows");
    let found: Vec<(String, String)> = std::fs::read_dir(folder)
        .expect("the repository has workflows")
        .map(|entry| {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let kept: Vec<&str> = text.lines().filter(|line| !line.trim_start().starts_with('#')).collect();
            (path.file_name().unwrap().to_string_lossy().into_owned(), kept.join("\n"))
        })
        .collect();
    assert!(found.iter().any(|(name, _)| name == "release.yml"));
    found
}

/// The actions a piece of workflow uses, as written.
fn actions(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.trim_start().trim_start_matches("- ").strip_prefix("uses:"))
        .map(|used| used.split('#').next().unwrap_or_default().trim())
        .collect()
}

/// A workflow cut into what comes before its jobs, and each job with its lines.
fn jobs(text: &str) -> (&str, Vec<(&str, String)>) {
    let (head, body) = text.split_once("\njobs:\n").expect("a workflow has jobs");
    let mut jobs: Vec<(&str, String)> = Vec::new();
    for line in body.lines() {
        match line.strip_prefix("  ").filter(|rest| !rest.starts_with(' ')).and_then(|rest| rest.strip_suffix(':')) {
            Some(name) => jobs.push((name, String::new())),
            None => {
                if let Some((_, lines)) = jobs.last_mut() {
                    lines.push_str(line);
                    lines.push('\n');
                }
            }
        }
    }
    (head, jobs)
}

/// An action named by a tag or a branch is whatever its owner moves that name to.
#[test]
fn every_action_is_pinned_to_a_commit() {
    for (name, text) in workflows() {
        for used in actions(&text) {
            let pinned = used.split_once('@').is_some_and(|(_, at)| at.len() == 40 && at.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(pinned || used.starts_with("./"), "{name}: {used} is not pinned to a commit");
        }
    }
}

#[test]
fn only_the_publishing_job_is_given_the_key_or_may_write() {
    let (_, release) = workflows().into_iter().find(|(name, _)| name == "release.yml").unwrap();
    let (head, jobs) = jobs(&release);
    assert!(head.contains("contents: read") && !head.contains("write"), "the default is to read only");
    assert_eq!(jobs.iter().map(|(name, _)| *name).collect::<Vec<_>>(), ["key", "build", "publish"]);

    for (job, lines) in &jobs {
        let secrets: Vec<&str> = lines.lines().filter(|line| line.contains("secrets")).collect();
        match *job {
            "publish" => {
                // GitHub's own actions, and no cache: nothing else runs beside the key.
                for used in actions(lines) {
                    assert!(used.starts_with("actions/") && !used.starts_with("actions/cache"), "publish uses {used}");
                }
            }
            "key" => {
                assert!(actions(lines).is_empty() && !lines.contains("write"), "the first job only asks");
                // It learns whether the key is there, never the key.
                assert!(secrets.iter().all(|line| line.contains("!= ''") || line.contains("echo ")), "{secrets:?}");
            }
            _ => {
                assert!(secrets.is_empty(), "{job} is given a secret: {secrets:?}");
                assert!(!lines.contains("write"), "{job} may write");
            }
        }
    }
}
