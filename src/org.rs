//! Read-only Org extraction and explicit, non-overwriting creation of new files.
//! Source blocks are never evaluated.

use anyhow::{Context, bail};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

// Darwin O_NONBLOCK: this application targets macOS. Validate the opened fd,
// not the path, so a replaced file cannot race the regular-file check.
const O_NONBLOCK: i32 = 0x0004;

const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct OrgDocument {
    pub title: String,
    pub tasks: Vec<OrgTask>,
}

#[derive(Clone, Debug)]
pub struct OrgTask {
    /// One-based line number in the original file.
    pub line: usize,
    pub level: usize,
    pub title: String,
    pub state: Option<String>,
    pub done: bool,
    pub priority: Option<String>,
    pub tags: Vec<String>,
    /// Original timestamp, including its angle or square brackets.
    pub scheduled: Option<String>,
    pub deadline: Option<String>,
    /// Partially checked (`[-]`) items are not considered done.
    pub checkboxes: Vec<(bool, String)>,
}

/// Create only a new file; even a save-dialog Replace confirmation cannot overwrite notes.
pub fn create(path: &Path) -> anyhow::Result<PathBuf> {
    let mut path = path.to_path_buf();
    if path.extension().is_none() {
        path.set_extension("org");
    }
    anyhow::ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("org")),
        "Choose a filename ending in .org."
    );
    let parent = path
        .parent()
        .context("The new task file has no parent directory")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .context("Cannot create a task file in this folder")?;
    file.write_all(b"#+TITLE: Tasks\n\n* Tasks\n")?;
    file.as_file().sync_all()?;
    file.persist_noclobber(&path).with_context(|| {
        format!(
            "Cannot create {}. Choose an unused filename; existing files are never replaced",
            path.display()
        )
    })?;
    Ok(path)
}

/// Load a UTF-8 Org file without modifying it. Reject files larger than 8 MiB.
pub fn load(path: &Path) -> anyhow::Result<OrgDocument> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
        .with_context(|| format!("Cannot open {}", path.display()))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("Cannot inspect {}", path.display()))?;
    if !metadata.is_file() {
        bail!("Not a regular Org file: {}", path.display());
    }
    if metadata.len() > MAX_FILE_BYTES {
        bail!("Org file exceeds the 8 MiB limit: {}", path.display());
    }
    // The read itself is bounded too, in case the file grows after metadata().
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("Cannot read {}", path.display()))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        bail!("Org file exceeds the 8 MiB limit: {}", path.display());
    }
    let text = String::from_utf8(bytes)
        .with_context(|| format!("Org file is not valid UTF-8: {}", path.display()))?;
    Ok(parse(&text))
}

/// Extract all headings, preserving their order and hierarchy, not just TODOs.
/// Without a TITLE directive, the document title is "Tasks". Custom TODO
/// sequences replace the default TODO/DONE vocabulary and apply file-wide.
pub fn parse(text: &str) -> OrgDocument {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut document = OrgDocument {
        title: "Tasks".to_owned(),
        tasks: Vec::new(),
    };
    let mut states = HashMap::new();
    // Settings can appear after the headings they affect. Use the same filtering
    // on both passes so directives in literal blocks/drawers never become active.
    for (_, line) in visible_lines(text) {
        if let Some((key, value)) = directive(line) {
            if key.eq_ignore_ascii_case("TITLE") {
                // An empty `#+TITLE:` keeps the documented "Tasks" fallback.
                if !value.is_empty() {
                    document.title = value.to_owned();
                }
            } else if key.eq_ignore_ascii_case("TODO")
                || key.eq_ignore_ascii_case("SEQ_TODO")
                || key.eq_ignore_ascii_case("TYP_TODO")
            {
                add_states(value, &mut states);
            }
        }
    }
    if states.is_empty() {
        states.insert("TODO".to_owned(), false);
        states.insert("DONE".to_owned(), true);
    }

    for (line_number, line) in visible_lines(text) {
        if let Some((level, heading)) = heading(line) {
            document
                .tasks
                .push(parse_heading(line_number, level, heading, &states));
        } else if let Some(task) = document.tasks.last_mut() {
            let body = line.trim();
            // Org planning belongs on the physical line immediately after its
            // heading. Hidden blocks/drawers must not collapse this boundary.
            if line_number == task.line + 1 {
                read_planning(body, task);
            }
            if let Some(checkbox) = checkbox(body) {
                task.checkboxes.push(checkbox);
            }
        }
    }
    document
}

/// Hide literal blocks and property drawers, including their delimiters. An
/// unterminated block/drawer hides the rest of the file rather than leaking code
/// or properties into the outline. Org block keywords are case-insensitive.
fn visible_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut block: Option<&str> = None;
    let mut properties = false;
    text.lines().enumerate().filter_map(move |(index, line)| {
        let trimmed = line.trim();
        let marker = trimmed.split_whitespace().next().unwrap_or("");
        if let Some(kind) = block {
            if marker.eq_ignore_ascii_case(kind) {
                block = None;
            }
            return None;
        }
        if properties {
            if trimmed.eq_ignore_ascii_case(":END:") {
                properties = false;
            }
            return None;
        }
        for (begin, end) in [
            ("#+begin_src", "#+end_src"),
            ("#+begin_example", "#+end_example"),
            ("#+begin_export", "#+end_export"),
            ("#+begin_comment", "#+end_comment"),
        ] {
            if marker.eq_ignore_ascii_case(begin) {
                block = Some(end);
                return None;
            }
        }
        if trimmed.eq_ignore_ascii_case(":PROPERTIES:") {
            properties = true;
            return None;
        }
        Some((index + 1, line))
    })
}

fn directive(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.trim_start().strip_prefix("#+")?.split_once(':')?;
    Some((key, value.trim()))
}

fn add_states(value: &str, states: &mut HashMap<String, bool>) {
    let tokens: Vec<_> = value.split_whitespace().collect();
    let boundary = tokens.iter().position(|token| *token == "|");
    for (index, token) in tokens.iter().enumerate() {
        if *token == "|" {
            continue;
        }
        // Fast-selection keys and logging flags, e.g. WAIT(w@/!) or DONE(d!).
        let name = token.split('(').next().unwrap_or("");
        if !name.is_empty() {
            let done = boundary.map_or(index + 1 == tokens.len(), |bar| index > bar);
            states.insert(name.to_owned(), done);
        }
    }
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|byte| *byte == b'*').count();
    if level == 0 || !line[level..].starts_with([' ', '\t']) {
        return None;
    }
    Some((level, line[level..].trim()))
}

fn parse_heading(
    line: usize,
    level: usize,
    mut title: &str,
    states: &HashMap<String, bool>,
) -> OrgTask {
    let mut state = None;
    let mut done = false;
    let first = title.split_whitespace().next().unwrap_or("");
    if let Some(&is_done) = states.get(first) {
        state = Some(first.to_owned());
        done = is_done;
        title = title[first.len()..].trim_start();
    }

    let mut priority = None;
    if let Some(rest) = title.strip_prefix("[#")
        && let Some((value, remainder)) = rest.split_once(']')
        && !value.is_empty()
        && !value.chars().any(char::is_whitespace)
        && (remainder.is_empty() || remainder.starts_with([' ', '\t']))
    {
        priority = Some(value.to_owned());
        title = remainder.trim_start();
    }

    let mut tags = Vec::new();
    let last = title.split_whitespace().last().unwrap_or("");
    if let Some(contents) = last.strip_prefix(':').and_then(|s| s.strip_suffix(':'))
        && !contents.is_empty()
        && contents.split(':').all(|tag| {
            !tag.is_empty()
                && tag
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_@#%".contains(c))
        })
    {
        tags = contents.split(':').map(str::to_owned).collect();
        title = title[..title.len() - last.len()].trim_end();
    }

    OrgTask {
        line,
        level,
        title: title.to_owned(),
        state,
        done,
        priority,
        tags,
        scheduled: None,
        deadline: None,
        checkboxes: Vec::new(),
    }
}

fn read_planning(mut text: &str, task: &mut OrgTask) {
    // Only a planning line, not prose mentioning SCHEDULED/DEADLINE, is metadata.
    while let Some((key, rest)) = text.split_once(':') {
        if !matches!(key, "SCHEDULED" | "DEADLINE" | "CLOSED") {
            break;
        }
        let rest = rest.trim_start();
        let Some((value, remainder)) = timestamp(rest) else {
            break;
        };
        match key {
            "SCHEDULED" => task.scheduled = Some(value.to_owned()),
            "DEADLINE" => task.deadline = Some(value.to_owned()),
            _ => {}
        }
        text = remainder.trim_start();
    }
}

fn timestamp(text: &str) -> Option<(&str, &str)> {
    let closing = match text.as_bytes().first()? {
        b'<' => '>',
        b'[' => ']',
        _ => return None,
    };
    let mut end = text.find(closing)? + 1;
    // Preserve a date range as well as repeaters, warning offsets, and times.
    if let Some(range) = text[end..].strip_prefix("--") {
        let range_closing = match range.as_bytes().first() {
            Some(b'<') => Some('>'),
            Some(b'[') => Some(']'),
            _ => None,
        };
        if let Some(range_end) = range_closing.and_then(|c| range.find(c)) {
            end += 2 + range_end + 1;
        }
    }
    Some((&text[..end], &text[end..]))
}

fn checkbox(text: &str) -> Option<(bool, String)> {
    let (bullet, rest) = text.split_once(char::is_whitespace)?;
    let numbered = bullet
        .strip_suffix(['.', ')'])
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    if !matches!(bullet, "-" | "+" | "*") && !numbered {
        return None;
    }
    let mut rest = rest.trim_start();
    if let Some(counter) = rest.strip_prefix("[@") {
        let (_, remainder) = counter.split_once(']')?;
        rest = remainder.trim_start();
    }
    let done = match rest.get(..3)? {
        "[X]" | "[x]" => true,
        "[ ]" | "[-]" => false,
        _ => return None,
    };
    let label = &rest[3..];
    if !label.is_empty() && !label.starts_with([' ', '\t']) {
        return None;
    }
    Some((done, label.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_document_preserves_headings_and_task_metadata() {
        let document = parse(concat!(
            "#+TITLE: Release plan\n",
            "* Project :work:\n",
            "** TODO [#A] Ship café :release:team:\n",
            "SCHEDULED: <2026-10-22 Thu 09:00 +1w> DEADLINE: <2026-10-25 Sun -2d>\n",
            "- [ ] Review code\n",
            "  + [X] Write tests\n",
            "  1. [-] Documentation\n",
            "*** DONE [#B] Foundation\n",
            "CLOSED: [2026-10-21 Wed 18:00]\n",
            "  * [x] Nested checkbox\n",
            "** Notes\n",
        ));
        assert_eq!(document.title, "Release plan");
        assert_eq!(document.tasks.len(), 4);
        let parent = &document.tasks[0];
        assert_eq!((parent.line, parent.level), (2, 1));
        assert_eq!(parent.title, "Project");
        assert_eq!(parent.tags, ["work"]);
        assert!(parent.state.is_none());
        assert!(parent.checkboxes.is_empty());
        let task = &document.tasks[1];
        assert_eq!((task.line, task.level), (3, 2));
        assert_eq!(task.title, "Ship café");
        assert_eq!(task.state.as_deref(), Some("TODO"));
        assert!(!task.done);
        assert_eq!(task.priority.as_deref(), Some("A"));
        assert_eq!(task.tags, ["release", "team"]);
        assert_eq!(
            task.scheduled.as_deref(),
            Some("<2026-10-22 Thu 09:00 +1w>")
        );
        assert_eq!(task.deadline.as_deref(), Some("<2026-10-25 Sun -2d>"));
        assert_eq!(
            task.checkboxes,
            [
                (false, "Review code".to_owned()),
                (true, "Write tests".to_owned()),
                (false, "Documentation".to_owned()),
            ]
        );
        let child = &document.tasks[2];
        assert_eq!((child.line, child.level), (8, 3));
        assert!(child.done);
        assert_eq!(child.state.as_deref(), Some("DONE"));
        assert_eq!(child.checkboxes, [(true, "Nested checkbox".to_owned())]);
        assert!(document.tasks[3].scheduled.is_none());
    }

    #[test]
    fn custom_states_apply_file_wide_and_literal_content_is_ignored() {
        let document = parse(concat!(
            "* WAIT Review\n",
            "#+TODO: NEXT(n) WAIT(w@/!) | FINISHED(f!) CANCELED(c)\n",
            "#+SEQ_TODO: REPORT(r) | FIXED(f)\n",
            "#+begin_src sh\n",
            "* TODO Not a task\n",
            "#+TODO: WAIT | NEXT\n",
            "#+TITLE: Not the title\n",
            "- [X] Not a checkbox\n",
            "SCHEDULED: <2000-01-01 Sat>\n",
            "#+end_example\n",
            "#+end_src\n",
            "** FINISHED Implementation\n",
            "  #+BEGIN_EXAMPLE\n",
            "* Fake example heading\n",
            "  #+END_EXAMPLE\n",
            "#+begin_export html\n",
            "* Fake export heading\n",
            "#+end_export\n",
            "** CANCELED Old approach\n",
            "** FIXED Bug\n",
            "** TODO Not a configured state\n",
        ));
        assert_eq!(document.title, "Tasks");
        assert_eq!(document.tasks.len(), 5);
        assert_eq!(document.tasks[0].state.as_deref(), Some("WAIT"));
        assert!(!document.tasks[0].done);
        assert!(document.tasks[0].checkboxes.is_empty());
        assert!(document.tasks[0].scheduled.is_none());
        assert_eq!(document.tasks[1].line, 12);
        assert!(document.tasks[1..4].iter().all(|task| task.done));
        assert!(document.tasks[4].state.is_none());
        assert_eq!(document.tasks[4].title, "TODO Not a configured state");
    }

    #[test]
    fn custom_states_without_bar_use_last_state_as_done() {
        let document = parse(
            "#+SEQ_TODO: OPEN(o) REVIEW(r) FINISHED(f)\n* OPEN One\n* REVIEW Two\n* FINISHED Three",
        );
        assert!(!document.tasks[0].done);
        assert!(!document.tasks[1].done);
        assert!(document.tasks[2].done);
        let document = parse("#+TODO: | CANCELED(c)\n* CANCELED Done");
        assert!(document.tasks[0].done);
    }

    #[test]
    fn crlf_bom_and_case_insensitive_directives() {
        let document = parse(
            "\u{feff}#+title: Windows file\r\n#+seq_todo: OPEN | CLOSED\r\n* OPEN [#1] Résumé :café:_home:@desk:#tag:%tag:\r\nDEADLINE: [2026-10-23 Fri]\r\n- [x] Checked\r\n** CLOSED Child\r\n",
        );
        assert_eq!(document.title, "Windows file");
        assert_eq!(document.tasks.len(), 2);
        let task = &document.tasks[0];
        assert_eq!(task.line, 3);
        assert_eq!(task.title, "Résumé");
        assert_eq!(task.priority.as_deref(), Some("1"));
        assert_eq!(task.tags, ["café", "_home", "@desk", "#tag", "%tag"]);
        assert_eq!(task.deadline.as_deref(), Some("[2026-10-23 Fri]"));
        assert_eq!(task.checkboxes, [(true, "Checked".to_owned())]);
        assert!(document.tasks[1].done);
    }

    #[test]
    fn property_drawers_never_supply_headings_or_metadata() {
        let document = parse(
            "* TODO Real\n:properties:\n* DONE Fake\n#+TITLE: Fake\n#+TODO: TODO | BOGUS\nDEADLINE: <2000-01-01 Sat>\n- [X] Fake\n:END:\n** DONE Real child\n",
        );
        assert_eq!(document.title, "Tasks");
        assert_eq!(document.tasks.len(), 2);
        assert!(document.tasks[0].deadline.is_none());
        assert!(document.tasks[0].checkboxes.is_empty());
        assert_eq!(document.tasks[1].line, 9);
        assert!(document.tasks[1].done);
    }

    #[test]
    fn unterminated_literal_regions_are_conservatively_hidden() {
        for marker in [
            "#+begin_src sh",
            "#+begin_example",
            "#+begin_export html",
            ":PROPERTIES:",
            "#+begin_comment",
        ] {
            let document = parse(&format!("* Real\n{marker}\n* Fake\n#+TITLE: Fake\n"));
            assert_eq!(document.tasks.len(), 1, "{marker}");
            assert_eq!(document.title, "Tasks");
        }
    }

    #[test]
    fn planning_ignores_prose_and_keeps_timestamp_ranges() {
        let document = parse(
            "* TODO Real\nSCHEDULED: <2026-10-22 Thu>--<2026-10-23 Fri> CLOSED: [2026-10-20 Tue] DEADLINE: <2026-10-24 Sat>\nProse SCHEDULED: <2000-01-01 Sat>\n- [ ] DEADLINE: <2000-01-01 Sat>\n** Other\nDEADLINE: <unclosed\n",
        );
        let task = &document.tasks[0];
        assert_eq!(
            task.scheduled.as_deref(),
            Some("<2026-10-22 Thu>--<2026-10-23 Fri>")
        );
        assert_eq!(task.deadline.as_deref(), Some("<2026-10-24 Sat>"));
        assert!(document.tasks[1].deadline.is_none());
    }

    #[test]
    fn planning_is_only_read_immediately_after_a_heading() {
        let document = parse(concat!(
            "* TODO Ship\nDEADLINE: <2026-10-30 Fri>\n",
            "\n#+begin_quote\nDEADLINE: <2030-01-01 Tue>\n#+end_quote\n",
            "SCHEDULED: <2030-01-02 Wed>\n",
            "** Blank line\n\nDEADLINE: <2030-01-01 Tue>\n",
            "** Prose\nA note\nDEADLINE: <2030-01-01 Tue>\n",
            "** Drawer\n:PROPERTIES:\n:ID: abc\n:END:\nDEADLINE: <2030-01-01 Tue>\n",
            "** Block\n#+begin_src sh\ntrue\n#+end_src\nDEADLINE: <2030-01-01 Tue>\n",
            "** Quote\n#+begin_quote\nDEADLINE: <2030-01-01 Tue>\n#+end_quote\n",
        ));
        assert_eq!(
            document.tasks[0].deadline.as_deref(),
            Some("<2026-10-30 Fri>")
        );
        assert!(document.tasks.iter().all(|task| task.scheduled.is_none()));
        assert!(
            document.tasks[1..]
                .iter()
                .all(|task| task.deadline.is_none())
        );
    }

    #[test]
    fn heading_and_checkbox_boundaries_are_not_confused() {
        let document = parse(
            "- [X] Before heading\n * Indented list item\n*not a heading\n* TODOish Keep :not-a-tag:\nBare [X] not a checkbox\n- [X]suffix\n- [✓] Not supported\n1) [@3] [x] Numbered\n+ [ ]\n** \n",
        );
        assert_eq!(document.tasks.len(), 2);
        let task = &document.tasks[0];
        assert!(task.state.is_none());
        assert!(task.tags.is_empty());
        assert_eq!(task.title, "TODOish Keep :not-a-tag:");
        assert_eq!(
            task.checkboxes,
            [(true, "Numbered".to_owned()), (false, String::new())]
        );
        assert_eq!(document.tasks[1].title, "");
        assert_eq!(document.tasks[1].level, 2);
    }

    #[test]
    fn empty_and_unicode_input_is_safe() {
        assert!(parse("").tasks.is_empty());
        assert_eq!(parse("#+TITLE:\n* One\n").title, "Tasks");
        let document = parse("* DONE\n* [#A]\n* :tag:\n* 你好\n- 😀\n- [😀]\n");
        assert_eq!(document.tasks.len(), 4);
        assert!(document.tasks[0].done);
        assert!(document.tasks[0].title.is_empty());
        assert_eq!(document.tasks[1].priority.as_deref(), Some("A"));
        assert_eq!(document.tasks[2].tags, ["tag"]);
        assert_eq!(document.tasks[3].title, "你好");
    }

    #[test]
    fn create_adds_org_extension_and_never_replaces_existing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = create(&dir.path().join("daily notes ' café")).unwrap();
        assert_eq!(path.extension().unwrap(), "org");
        assert_eq!(load(&path).unwrap().title, "Tasks");
        assert_eq!(load(&path).unwrap().tasks[0].title, "Tasks");
        std::fs::write(&path, "* TODO Preserve existing notes\n").unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(create(&path).is_err());
        let link = dir.path().join("linked.org");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(create(&link).is_err());
        assert!(link.is_symlink());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let invalid = dir.path().join("notes.txt");
        assert!(create(&invalid).is_err());
        assert!(!invalid.exists());
    }

    #[test]
    fn load_is_read_only_and_rejects_invalid_utf8_and_oversized_files() {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let original = b"#+TITLE: On disk\n* TODO Preserve me\n";
        file.write_all(original).unwrap();
        assert_eq!(load(file.path()).unwrap().title, "On disk");
        assert_eq!(std::fs::read(file.path()).unwrap(), original);
        file.as_file().set_len(0).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&[0xff, 0xfe]).unwrap();
        assert!(load(file.path()).unwrap_err().to_string().contains("UTF-8"));
        file.as_file().set_len(MAX_FILE_BYTES + 1).unwrap();
        assert!(load(file.path()).unwrap_err().to_string().contains("8 MiB"));
    }

    #[test]
    fn load_rejects_fifo_without_waiting_for_a_writer() {
        use std::{process::Command, sync::mpsc, thread, time::Duration};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tasks.org");
        assert!(
            Command::new("/usr/bin/mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let (sender, receiver) = mpsc::channel();
        let reader_path = path.clone();
        let reader = thread::spawn(move || sender.send(load(&reader_path)).unwrap());
        let result = receiver.recv_timeout(Duration::from_secs(2));
        if result.is_err() {
            // Release a regressed blocking reader before failing the test.
            let _writer = OpenOptions::new()
                .write(true)
                .custom_flags(O_NONBLOCK)
                .open(&path)
                .unwrap();
            let _ = receiver.recv_timeout(Duration::from_secs(2));
            reader.join().unwrap();
            panic!("opening a FIFO waited for a writer");
        }
        reader.join().unwrap();
        assert!(
            result
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("Not a regular Org file")
        );
    }

    #[test]
    fn load_accepts_exact_size_limit_and_reports_missing_paths() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"* TODO Exact limit\n").unwrap();
        file.as_file().set_len(MAX_FILE_BYTES).unwrap();
        assert_eq!(load(file.path()).unwrap().tasks.len(), 1);
        let directory = tempfile::tempdir().unwrap();
        assert!(load(&directory.path().join("missing.org")).is_err());
        assert!(load(directory.path()).is_err());
    }
}
