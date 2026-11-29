//! A repository's releases, as its tags say (SIG-8).

use std::path::Path;

use super::run;

/// The tags that look like a release (`v1.2.3`, `1.2.3`, with anything
/// after the third number), newest first, each with its own date in epoch
/// seconds: the tag's for an annotated tag, its commit's for a light one.
pub fn release_tags(dir: &Path) -> Vec<(String, i64)> {
    let out = run(
        dir,
        &["for-each-ref", "--sort=-creatordate", "--format=%(refname:short)%09%(creatordate:unix)", "refs/tags"],
    )
    .unwrap_or_default();
    out.lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(tag, _)| is_release(tag))
        .filter_map(|(tag, at)| Some((tag.to_string(), at.trim().parse().ok()?)))
        .collect()
}

/// `v1.2.3` or `1.2.3`, and whatever follows the third number
/// (`1.2.3-rc.1`).
fn is_release(tag: &str) -> bool {
    let rest = tag.strip_prefix('v').unwrap_or(tag);
    let mut parts = rest.splitn(3, '.');
    let number = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let (major, minor) = (parts.next(), parts.next());
    let patch = parts.next().map(|p| p.split(|c: char| !c.is_ascii_digit()).next().unwrap_or_default());
    number(major) && number(minor) && number(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_tag_has_three_numbers_with_or_without_a_v() {
        for tag in ["v1.2.3", "1.2.3", "v10.0.12", "2.14.0-rc.1"] {
            assert!(is_release(tag), "{tag}");
        }
        for tag in ["v1.2", "release-1.2.3", "latest", "v1.x.3", "1..3"] {
            assert!(!is_release(tag), "{tag}");
        }
    }
}
