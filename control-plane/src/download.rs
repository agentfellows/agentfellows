//! Downloading a folder of files from the web (RFC 0053): an archive at
//! one exact version, fetched with a size limit and unpacked with care, so
//! a plugin needs no `git` on the server's machine.
//!
//! Unpacking takes only plain files and folders: a link, a device or any
//! path that would land outside the folder is refused, as is an archive
//! with too many files or too many bytes.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::Error;
use crate::outbound::Outbound;

/// The most an archive may be, compressed, as downloaded.
pub const MAX_DOWNLOAD: usize = 25 << 20;
/// The most an archive may hold, unpacked.
pub const MAX_UNPACKED: u64 = 100 << 20;
/// The most redirects followed to an archive.
const MAX_REDIRECTS: usize = 5;
/// The most files an archive may hold.
pub const MAX_FILES: usize = 20_000;

/// The problem with an archive's address, if any: HTTPS, or plain HTTP to
/// this machine when `allow_local` is set, as tests serve archives.
pub fn address_problem(url: &str, allow_local: bool) -> Option<String> {
    if url.len() > 2000 {
        return Some("an archive's address is at most 2000 characters".into());
    }
    if url.starts_with("https://") && url.len() > "https://".len() {
        return None;
    }
    let local = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|p| url.starts_with(p));
    if allow_local && local {
        return None;
    }
    Some(format!("{url} is not an https:// address"))
}

/// Downloads `url`, refusing more than `max` bytes. A redirect is followed
/// to another HTTPS address, checked as the first was.
pub async fn fetch(http: &Outbound, url: &str, max: usize) -> Result<Vec<u8>, Error> {
    let bad = |why: String| Error::Invalid(format!("downloading {url}: {why}"));
    let mut here = reqwest::Url::parse(url).map_err(|e| bad(e.to_string()))?;
    let mut redirects = 0;
    let mut response = loop {
        let response = http
            .to(here.as_str())
            .await
            .map_err(bad)?
            .get(here.clone())
            .timeout(std::time::Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| bad(e.to_string()))?;
        if !response.status().is_redirection() {
            break response;
        }
        redirects += 1;
        let next = response
            .headers()
            .get("location")
            .and_then(|l| l.to_str().ok())
            .and_then(|l| here.join(l).ok())
            .filter(|n| n.scheme() == "https" && redirects <= MAX_REDIRECTS)
            .ok_or_else(|| bad("it redirects too often, or not to an https address".into()))?;
        here = next;
    };
    if !response.status().is_success() {
        return Err(Error::Invalid(format!(
            "downloading {url}: the server answered {}",
            response.status()
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| Error::Invalid(format!("downloading {url}: {e}")))?
    {
        if body.len() + chunk.len() > max {
            return Err(Error::Invalid(format!(
                "{url} is larger than {} MB",
                max >> 20
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Unpacks a `.tar.gz` into `into`, leaving out the one folder an archive
/// of a repository is wrapped in, as GitHub's `<repo>-<commit>/`. Only
/// plain files and folders; any other entry, or a path that is absolute or
/// climbs out, refuses the whole archive.
pub fn unpack_tar_gz(bytes: &[u8], into: &Path) -> Result<(), Error> {
    let bad = |why: String| Error::Invalid(format!("the download cannot be unpacked: {why}"));
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut files = 0;
    let mut total: u64 = 0;
    for entry in archive.entries().map_err(|e| bad(e.to_string()))? {
        let mut entry = entry.map_err(|e| bad(e.to_string()))?;
        let path = entry.path().map_err(|e| bad(e.to_string()))?.into_owned();
        let mut parts = Vec::new();
        for c in path.components() {
            match c {
                Component::Normal(p) => parts.push(p.to_owned()),
                Component::CurDir => {}
                _ => return Err(bad(format!("{} leaves its folder", path.display()))),
            }
        }
        let inside: PathBuf = parts.iter().skip(1).collect();
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() {
            continue;
        }
        if inside.as_os_str().is_empty() {
            if kind.is_dir() {
                continue;
            }
            return Err(bad(format!(
                "{} is outside the archive's folder",
                path.display()
            )));
        }
        let target = into.join(&inside);
        if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| bad(e.to_string()))?;
        } else if kind.is_file() {
            files += 1;
            total += entry.size();
            if files > MAX_FILES || total > MAX_UNPACKED {
                return Err(bad("it holds too much".into()));
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| bad(e.to_string()))?;
            }
            let mut bytes = Vec::new();
            entry
                .read_to_end(&mut bytes)
                .map_err(|e| bad(e.to_string()))?;
            std::fs::write(&target, bytes).map_err(|e| bad(e.to_string()))?;
        } else {
            return Err(bad(format!(
                "{} is a link or a special file",
                path.display()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `.tar.gz` of these entries, each path set in the header as given,
    /// so a bad one is kept.
    pub(crate) fn archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, kind, bytes) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(*kind);
            h.set_size(bytes.len() as u64);
            h.set_mode(0o644);
            if *kind == tar::EntryType::Symlink {
                h.set_link_name("/etc/passwd").unwrap();
            }
            let name = h.as_old_mut().name.as_mut();
            name[..path.len()].copy_from_slice(path.as_bytes());
            h.set_cksum();
            builder.append(&h, *bytes).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        gz.finish().unwrap()
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("unpack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn addresses_are_https_or_this_machine_when_allowed() {
        assert_eq!(address_problem("https://example.com/a.tar.gz", false), None);
        assert!(address_problem("http://example.com/a.tar.gz", true).is_some());
        assert!(address_problem("http://127.0.0.1:9/a.tar.gz", false).is_some());
        assert_eq!(address_problem("http://127.0.0.1:9/a.tar.gz", true), None);
        assert!(address_problem("file:///etc/passwd", true).is_some());
    }

    #[test]
    fn an_archive_unpacks_without_its_wrapping_folder() {
        let into = folder("good");
        let gz = archive(&[
            ("kit-abc/", tar::EntryType::Directory, b""),
            (
                "kit-abc/skills/a/SKILL.md",
                tar::EntryType::Regular,
                b"Hi\n",
            ),
        ]);
        unpack_tar_gz(&gz, &into).unwrap();
        assert_eq!(
            std::fs::read_to_string(into.join("skills/a/SKILL.md")).unwrap(),
            "Hi\n"
        );
        std::fs::remove_dir_all(&into).unwrap();
    }

    #[test]
    fn links_and_climbing_paths_are_refused() {
        let into = folder("bad");
        let link = archive(&[("kit-abc/evil", tar::EntryType::Symlink, b"")]);
        assert!(unpack_tar_gz(&link, &into).is_err());
        let climb = archive(&[("kit-abc/../../x", tar::EntryType::Regular, b"x")]);
        assert!(unpack_tar_gz(&climb, &into).is_err());
        assert!(!into.join("../x").exists());
        std::fs::remove_dir_all(&into).unwrap();
    }
}
