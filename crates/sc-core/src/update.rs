//! A newer Spark Commander: the highest version tag (`v1.2.3`) among the
//! repository's releases on GitHub; the add-ons' release has none.

use std::io::{self, Read};

const RELEASES: &str = "https://api.github.com/repos/remoxio/spark-commander/releases?per_page=30";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Its page on GitHub, with the downloads.
    pub page: String,
}

/// The newest release, if newer than this build; none before the first is out. Blocks.
pub fn newer() -> io::Result<Option<Release>> {
    let response = ureq::get(RELEASES).header("Accept", "application/vnd.github+json").call().map_err(io::Error::other)?;
    let mut body = String::new();
    response.into_body().into_reader().read_to_string(&mut body)?;
    let releases: Vec<serde_json::Value> = serde_json::from_str(&body)?;
    Ok(newest(&releases).filter(|release| numbers(&release.version) > numbers(env!("CARGO_PKG_VERSION"))))
}

fn newest(releases: &[serde_json::Value]) -> Option<Release> {
    let out = releases.iter().filter(|release| release["draft"] == false && release["prerelease"] == false);
    let versions = out.filter_map(|release| {
        let version = release["tag_name"].as_str()?.trim_start_matches('v');
        numbers(version)?;
        Some(Release { version: version.to_owned(), page: release["html_url"].as_str()?.to_owned() })
    });
    versions.max_by_key(|release| numbers(&release.version))
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_version_out_is_newest() {
        let releases = serde_json::json!([
            {"tag_name": "addons", "draft": false, "prerelease": false, "html_url": "a"},
            {"tag_name": "v0.9.2", "draft": false, "prerelease": false, "html_url": "b"},
            {"tag_name": "v0.10.0", "draft": false, "prerelease": false, "html_url": "c"},
            {"tag_name": "v0.11.0", "draft": false, "prerelease": true, "html_url": "d"},
            {"tag_name": "v0.12.0", "draft": true, "prerelease": false, "html_url": "e"},
        ]);
        let newest = newest(releases.as_array().unwrap()).unwrap();
        assert_eq!(newest, Release { version: "0.10.0".into(), page: "c".into() });
        assert!(numbers("0.10.0") > numbers("0.9.2"));
        assert_eq!(super::newest(&[serde_json::json!({"tag_name": "addons", "draft": false, "prerelease": false, "html_url": "a"})]), None);
    }
}
