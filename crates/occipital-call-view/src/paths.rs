//! Paths as any computer writes them.
//!
//! A path on a card or in a tool's call can come from a Windows computer while
//! the app runs on another system. `std::path` knows only the rules of the system
//! it runs on, so it can't take such a path apart. Nothing here looks at a disk.

/// What an absolute path starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    /// `/`
    Unix,
    /// `C:\` or `C:/`
    Drive,
    /// `\\server\share`
    Share,
}

/// Where `path` starts from; none for one that isn't absolute.
fn root(path: &str) -> Option<Root> {
    match path.as_bytes() {
        [b'/', ..] => Some(Root::Unix),
        [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => Some(Root::Drive),
        [b'\\', b'\\', ..] => {
            let mut parts = path.get(2..)?.split(['/', '\\']);
            let both = [parts.next(), parts.next()]
                .iter()
                .all(|part| part.is_some_and(|part| !part.is_empty()));
            both.then_some(Root::Share)
        }
        _ => None,
    }
}

/// What stands between the parts of `path`. A backslash is part of a name in a
/// path that starts with `/`, and a separator in any other: a relative path
/// doesn't say which system it is from, and names with a backslash are rare.
fn separators(path: &str) -> &'static [char] {
    match root(path) {
        Some(Root::Unix) => &['/'],
        _ => &['/', '\\'],
    }
}

/// The folder `path` is in and its last part, between its [`separators`]. The folder is none for a bare
/// name, and for a path that ends in a separator or is a root itself, which
/// is given back whole.
pub fn split(path: &str) -> (Option<&str>, &str) {
    let Some(at) = path.rfind(separators(path)) else {
        return (None, path);
    };
    // A separator is one byte long.
    let (Some(before), Some(with), Some(name)) =
        (path.get(..at), path.get(..=at), path.get(at + 1..))
    else {
        return (None, path);
    };
    // The separator of a root belongs to the folder: "/", "C:\".
    let folder = match before {
        "" => with,
        drive if drive.len() == 2 && root(path) == Some(Root::Drive) => with,
        folder => folder,
    };
    // `\\server\share` is a root as `C:\` is, and has no folder above it.
    let share = path.starts_with("\\\\") && root(folder) != Some(Root::Share);
    if name.is_empty() || share {
        return (None, path);
    }
    (Some(folder), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_any_system_is_split_before_its_last_part() {
        for (path, folder, name) in [
            ("/home/ada/a.txt", Some("/home/ada"), "a.txt"),
            ("/a.txt", Some("/"), "a.txt"),
            ("/odd/na\\me", Some("/odd"), "na\\me"),
            ("C:\\Users\\ada\\a.txt", Some("C:\\Users\\ada"), "a.txt"),
            ("C:\\a.txt", Some("C:\\"), "a.txt"),
            ("C:/Work/a.txt", Some("C:/Work"), "a.txt"),
            (
                "\\\\server\\share\\a.txt",
                Some("\\\\server\\share"),
                "a.txt",
            ),
            ("src\\main.rs", Some("src"), "main.rs"),
            ("src/main.rs", Some("src"), "main.rs"),
            ("main.rs", None, "main.rs"),
            ("src/", None, "src/"),
            ("C:\\", None, "C:\\"),
            ("/", None, "/"),
            ("\\\\server", None, "\\\\server"),
            ("\\\\server\\share", None, "\\\\server\\share"),
            ("", None, ""),
        ] {
            assert_eq!(split(path), (folder, name), "{path}");
        }
    }
}
