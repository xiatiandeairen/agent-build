//! `agb slots`: the lines that list every project's slot (what it takes on disk, how long since a
//! build last used it, whose worktree that was and whether it still exists), and which names
//! `agb slots remove` accepts. Slots are made on demand and never removed by a build, so this is
//! how a person or an agent sees what agb keeps and takes back what is no longer used.

/// One slot as `agb slots` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Disk taken, counted like `du`.
    pub bytes: u64,
    /// Seconds since a build last took the slot's lock; `None` when nothing records it.
    pub idle_secs: Option<u64>,
    /// The worktree of that build, from the owner record.
    pub worktree: Option<String>,
    pub worktree_exists: bool,
}

/// The worktree in an owner record (`pid <n>, worktree <path>`).
pub fn owner_worktree(record: &str) -> Option<&str> {
    record.trim().split_once(", worktree ").map(|(_, w)| w)
}

/// A slot name `agb slots remove` may act on: one directory under `slots/`, never a path.
pub fn removable_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

/// `1.2G`, `340M`, `12K`, in binary units like `cache_limit`.
pub fn size(bytes: u64) -> String {
    let (g, m) = (1u64 << 30, 1u64 << 20);
    if bytes >= g {
        format!("{:.1}G", bytes as f64 / g as f64)
    } else if bytes >= m {
        format!("{}M", bytes / m)
    } else {
        format!("{}K", bytes.div_ceil(1024))
    }
}

/// `3d`, `5h`, `12m`, or `now` for under a minute.
pub fn age(secs: u64) -> String {
    match secs {
        s if s >= 86_400 => format!("{}d", s / 86_400),
        s if s >= 3_600 => format!("{}h", s / 3_600),
        s if s >= 60 => format!("{}m", s / 60),
        _ => "now".to_string(),
    }
}

/// Least recently used first, those with no record before all.
fn sort(entries: &mut [Entry]) {
    entries.sort_by_key(|e| std::cmp::Reverse(e.idle_secs.unwrap_or(u64::MAX)));
}

/// The listing: one line per slot, then a total and how to remove one.
pub fn lines(mut entries: Vec<Entry>, slots_dir: &str) -> Vec<String> {
    if entries.is_empty() {
        return vec![format!("agb: no slots in {slots_dir}")];
    }
    sort(&mut entries);
    let total: u64 = entries.iter().map(|e| e.bytes).sum();
    let mut out = vec![format!("agb: slots in {slots_dir}, least recently used first (size, idle, slot, last worktree):")];
    for e in &entries {
        let idle = e.idle_secs.map_or_else(|| "?".to_string(), age);
        let worktree = match (&e.worktree, e.worktree_exists) {
            (Some(w), true) => w.clone(),
            (Some(w), false) => format!("{w} (gone)"),
            (None, _) => "?".to_string(),
        };
        out.push(format!("{:>7}  {:>4}  {}  {}", size(e.bytes), idle, e.name, worktree));
    }
    out.push(format!(
        "agb: {} in {} slots; `agb slots remove <slot>...` deletes slots no build is using (the next build of that project starts cold)",
        size(total),
        entries.len()
    ));
    out
}

/// The listing for programs (`agb slots --json`): one JSON object per line, in the order of
/// `lines`, and nothing when there are no slots. Other tools read these fields: add, never rename
/// or drop one.
pub fn json_lines(mut entries: Vec<Entry>) -> Vec<String> {
    sort(&mut entries);
    entries
        .iter()
        .map(|e| {
            let idle = e.idle_secs.map_or_else(|| "null".to_string(), |s| s.to_string());
            let worktree = e.worktree.as_deref().map_or_else(|| "null".to_string(), json_string);
            format!(
                r#"{{"name":{},"bytes":{},"idle_s":{idle},"worktree":{worktree},"worktree_exists":{}}}"#,
                json_string(&e.name),
                e.bytes,
                e.worktree_exists
            )
        })
        .collect()
}

pub(crate) fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, gib: u64, idle: Option<u64>, worktree: Option<&str>, exists: bool) -> Entry {
        Entry { name: name.into(), bytes: gib << 30, idle_secs: idle, worktree: worktree.map(String::from), worktree_exists: exists }
    }

    // A37.1
    #[test]
    fn lists_the_least_recently_used_first_and_marks_worktrees_that_are_gone() {
        let out = lines(
            vec![
                entry("app-1a2b3c4d", 22, Some(3_600), Some("/w/app-fix"), true),
                entry("tmp-5e6f7a8b", 1, Some(5 * 86_400), Some("/tmp/s/tmp"), false),
                entry("old-9c0d1e2f", 0, None, None, false),
            ],
            "/c/agent-build/slots",
        );
        assert!(out[0].contains("/c/agent-build/slots"), "{out:?}");
        assert!(out[1].contains("old-9c0d1e2f") && out[1].contains("  ?  "), "{out:?}");
        assert!(out[2].contains("5d  tmp-5e6f7a8b  /tmp/s/tmp (gone)"), "{out:?}");
        assert!(out[3].contains("22.0G") && out[3].contains("1h  app-1a2b3c4d  /w/app-fix") && !out[3].contains("gone"), "{out:?}");
        assert!(out[4].starts_with("agb: 23.0G in 3 slots;") && out[4].contains("agb slots remove"), "{out:?}");
        assert_eq!(lines(vec![], "/c/slots"), ["agb: no slots in /c/slots"]);
    }

    // A37.1
    #[test]
    fn reads_owner_records_and_formats_sizes_and_ages() {
        assert_eq!(owner_worktree("pid 12, worktree /w/a b\n"), Some("/w/a b"));
        assert_eq!(owner_worktree(""), None);
        assert_eq!((size(5 << 30), size(340 << 20), size(1)), ("5.0G".into(), "340M".into(), "1K".into()));
        assert_eq!((age(59), age(60), age(7_200), age(172_800)), ("now".into(), "1m".into(), "2h".into(), "2d".into()));
    }

    // A39.1
    #[test]
    fn json_escapes_paths_and_keeps_one_line_per_slot() {
        let worktree = "/w/a \"q\" \\b\n\t\u{1}\u{1f} 中文";
        let out = json_lines(vec![entry("app-1a2b3c4d", 1, Some(7), Some(worktree), true), entry("old-9c0d1e2f", 0, None, None, false)]);
        assert_eq!(
            out,
            [
                r#"{"name":"old-9c0d1e2f","bytes":0,"idle_s":null,"worktree":null,"worktree_exists":false}"#,
                r#"{"name":"app-1a2b3c4d","bytes":1073741824,"idle_s":7,"worktree":"/w/a \"q\" \\b\u000a\u0009\u0001\u001f 中文","worktree_exists":true}"#,
            ]
        );
        assert_eq!(json_lines(vec![]), Vec::<String>::new());
    }

    // A37.2
    #[test]
    fn removes_only_names_of_slots_never_paths() {
        assert!(removable_name("app-1a2b3c4d"));
        for bad in ["", ".", "..", "../x", "a/b", "/abs"] {
            assert!(!removable_name(bad), "{bad}");
        }
    }
}
