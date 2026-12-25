//! `agb builds`: the lines that say what is building now, for how long, and how many builds wait
//! for the same project's slot.
use crate::slots::json_string;

/// One build that holds its project's slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// The slot's name.
    pub name: String,
    /// The worktree it builds for; `None` when the record cannot be read.
    pub worktree: Option<String>,
    /// Seconds since it took the slot.
    pub secs: Option<u64>,
    /// Builds of the same project that wait for it.
    pub waiting: usize,
}

/// The process in an owner record (`pid <n>, worktree <path>`).
pub fn owner_pid(record: &str) -> Option<u32> {
    record.trim().strip_prefix("pid ")?.split_once(',')?.0.parse().ok()
}

/// A slot's name without the hash that keeps projects of the same name apart (`slot::slot_name`).
pub fn project(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((project, hash)) if hash.len() == 8 && hash.chars().all(|c| c.is_ascii_hexdigit()) => project,
        _ => name,
    }
}

/// Longest running first.
fn sort(builds: &mut [Build]) {
    builds.sort_by(|a, b| b.secs.cmp(&a.secs).then_with(|| a.name.cmp(&b.name)));
}

fn time(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// One line per build.
pub fn lines(mut builds: Vec<Build>) -> Vec<String> {
    if builds.is_empty() {
        return vec!["agb: nothing is building".to_string()];
    }
    sort(&mut builds);
    let line = |b: &Build| {
        let waiting = if b.waiting == 0 { String::new() } else { format!("  {} waiting", b.waiting) };
        let secs = b.secs.map_or_else(|| "?".to_string(), time);
        format!("{secs:>7}  {}  {}{waiting}", project(&b.name), b.worktree.as_deref().unwrap_or("?"))
    };
    builds.iter().map(line).collect()
}

/// For programs (`agb builds --json`): one JSON object per line, in the order of `lines`, and
/// nothing when nothing builds. Other tools read these fields: add, never rename or drop one.
pub fn json_lines(mut builds: Vec<Build>) -> Vec<String> {
    sort(&mut builds);
    let line = |b: &Build| {
        format!(
            r#"{{"name":{},"project":{},"worktree":{},"secs":{},"waiting":{}}}"#,
            json_string(&b.name),
            json_string(project(&b.name)),
            b.worktree.as_deref().map_or_else(|| "null".to_string(), json_string),
            b.secs.map_or_else(|| "null".to_string(), |s| s.to_string()),
            b.waiting
        )
    };
    builds.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A40.1
    #[test]
    fn longest_running_first_one_line_each() {
        let build = |name: &str, worktree: Option<&str>, secs, waiting| Build {
            name: name.into(),
            worktree: worktree.map(String::from),
            secs,
            waiting,
        };
        let all = vec![
            build("app-1a2b3c4d", Some("/w/a \"q\"\n中文"), Some(7), 0),
            build("odd", None, None, 0),
            build("my-lib-5e6f7a8b", Some("/w/lib"), Some(3_725), 2),
        ];
        assert_eq!(lines(all.clone()), ["  62:05  my-lib  /w/lib  2 waiting", "   0:07  app  /w/a \"q\"\n中文", "      ?  odd  ?"]);
        assert_eq!(
            json_lines(all),
            [
                r#"{"name":"my-lib-5e6f7a8b","project":"my-lib","worktree":"/w/lib","secs":3725,"waiting":2}"#,
                r#"{"name":"app-1a2b3c4d","project":"app","worktree":"/w/a \"q\"\u000a中文","secs":7,"waiting":0}"#,
                r#"{"name":"odd","project":"odd","worktree":null,"secs":null,"waiting":0}"#,
            ]
        );
        assert_eq!((lines(vec![]), json_lines(vec![])), (vec!["agb: nothing is building".to_string()], vec![]));
    }

    // A40.1
    #[test]
    fn reads_the_process_of_an_owner_record() {
        assert_eq!(owner_pid("pid 12, worktree /w/a, b\n"), Some(12));
        for unknown in ["", "pid", "pid x, worktree /w", "worktree /w"] {
            assert_eq!(owner_pid(unknown), None, "{unknown}");
        }
    }
}
