/// Path glob: `**` spans folders, `*` and `?` stay inside one folder.
pub fn matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').filter(|part| !part.is_empty()).collect();
    let path: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    parts_match(&pattern, &path)
}

fn parts_match(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            parts_match(&pattern[1..], path)
                || (!path.is_empty() && parts_match(pattern, &path[1..]))
        }
        (Some(part), Some(name)) => {
            segment_match(part.as_bytes(), name.as_bytes())
                && parts_match(&pattern[1..], &path[1..])
        }
        _ => false,
    }
}

fn segment_match(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern.first(), name.first()) {
        (None, None) => true,
        (Some(b'*'), _) => {
            segment_match(&pattern[1..], name)
                || (!name.is_empty() && segment_match(pattern, &name[1..]))
        }
        (Some(b'?'), Some(_)) => segment_match(&pattern[1..], &name[1..]),
        (Some(want), Some(have)) => want == have && segment_match(&pattern[1..], &name[1..]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn double_star_spans_folders() {
        assert!(matches("**/.env*", ".env"));
        assert!(matches("**/.env*", "app/config/.env.local"));
        assert!(matches("src/*.rs", "src/main.rs"));
        assert!(!matches("src/*.rs", "src/a/main.rs"));
        assert!(matches("**/id_*", "/home/me/.ssh/id_ed25519"));
    }
}
