use serde_json::Value;

/// the time of every record but `target`, the run id of `start` and the release number change with
/// every run. each is checked for its shape and replaced.
pub(super) fn normalize_log(text: &str) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let value: Value = serde_json::from_str(line).unwrap();
        let mut line = line.to_owned();
        if value["type"] != "target" {
            let timestamp = value["time"].as_str().unwrap();
            let shape: Vec<_> = timestamp
                .bytes()
                .map(|byte| if byte.is_ascii_digit() { b'0' } else { byte })
                .collect();
            assert_eq!(shape, b"0000-00-00T00:00:00Z");
            line = line.replacen(
                &format!("\"time\":\"{timestamp}\""),
                "\"time\":\"<time>\"",
                1,
            );
        }
        // a `started` record names the random hidden name the file is written under.
        if value["type"] == "started" {
            let hidden = value["hidden"].as_str().unwrap();
            let name = hidden.rsplit_once('/').map_or(hidden, |(_, name)| name);
            assert!(
                name.len() == 17
                    && name.starts_with('.')
                    && name[1..]
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                "{hidden}"
            );
            line = line.replacen(&format!("/{name}\""), "/.<hidden>\"", 1);
        }
        if value["type"] == "start" {
            let run_id = value["run_id"].as_str().unwrap();
            assert!(
                run_id.len() == 32
                    && run_id
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                "{run_id}"
            );
            line = line
                .replacen(
                    &format!("\"run_id\":\"{run_id}\""),
                    "\"run_id\":\"<run_id>\"",
                    1,
                )
                .replacen(
                    &format!("\"tool_version\":\"{}\"", env!("CARGO_PKG_VERSION")),
                    "\"tool_version\":\"<version>\"",
                    1,
                );
        }
        out.push_str(&line);
    }
    out
}

fn assert_size(size: &str) {
    let (number, unit) = size.split_once(' ').unwrap();
    assert!(number.parse::<f64>().is_ok_and(|size| size > 0.0), "{size}");
    assert!(
        matches!(unit, "b" | "kib" | "mib" | "gib" | "tib"),
        "{size}"
    );
}

/// the free-space card describes the volume of the machine that runs it: its free space, device,
/// reserved blocks, mount point, medium and snapshots. the corpus keeps the card's shape and its
/// fixed lines, and puts placeholders for the facts and the verdict, which are checked to be there.
pub(super) fn free_space_card(text: &str) -> String {
    const QUESTION: &str = "erase the free space of <tmp> (";
    let mut out = String::new();
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("  free space of <tmp>  ") {
            assert_size(rest.trim_end_matches('\n'));
            out.push_str("  free space of <tmp>  <size>\n");
            let facts: Vec<&str> = lines.by_ref().take_while(|line| *line != "\n").collect();
            assert!(
                facts.iter().any(|fact| fact
                    .ends_with(" stays full while this runs: programs writing to it may fail\n")),
                "{facts:?}"
            );
            out.push_str("    <volume facts>\n\n");
            let verdict = lines.next().unwrap();
            assert!(verdict.contains(" the fill "), "{verdict}");
            out.push_str("  <fill verdict>\n");
        } else if let Some(at) = line.find(QUESTION) {
            let rest = &line[at + QUESTION.len()..];
            let end = rest.find(")? [y/N/?]").unwrap();
            assert_size(&rest[..end]);
            out.push_str(&line[..at + QUESTION.len()]);
            out.push_str("<size>");
            out.push_str(&rest[end..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// the details end with the swap and hibernation of the machine that runs them; the corpus keeps
/// a placeholder, checked to be that line.
pub(super) fn without_swap(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| match line.strip_prefix("    swap: ") {
            Some(rest) => {
                assert!(rest.contains("hibernation"), "{line}");
                "    swap: <swap>\n".to_owned()
            }
            None => line.to_owned(),
        })
        .collect()
}

/// the live lines a slow run draws on a terminal: frames written over each other with `\r` and the
/// blank line that clears them, `\r` + spaces + `\r`. a run that takes longer than half a second
/// on a busy machine draws them, a quick one does not, so they are left out.
pub(super) fn without_animation(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('\r') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        loop {
            let end = rest[1..]
                .find(['\r', '\n'])
                .map_or(rest.len(), |end| end + 1);
            let body = &rest[1..end];
            let next = &rest[end..];
            rest = next;
            if !next.starts_with('\r') {
                break;
            }
            if !body.is_empty() && body.bytes().all(|byte| byte == b' ') {
                rest = &next[1..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// the time a result line names (` in 11 s`, ` in 23 min 18 s`) depends on the machine, so it is
/// left out of result lines.
pub(super) fn without_times(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| {
            let result = ["erased ", "\x1b[32merased\x1b[0m "]
                .iter()
                .any(|start| line.starts_with(start));
            if !result {
                return line.to_owned();
            }
            let mut line = line.to_owned();
            while let Some((at, len)) = elapsed_at(&line) {
                line.replace_range(at..at + len, "");
            }
            line
        })
        .collect()
}

/// where ` in <n> s`, ` in <n> min <n> s` or ` in <n> h <n> min` starts in `line`, and its length.
fn elapsed_at(line: &str) -> Option<(usize, usize)> {
    line.match_indices(" in ").find_map(|(at, _)| {
        let mut rest = &line[at + 4..];
        let mut units = 0;
        loop {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let unit = ["h", "min", "s"].into_iter().find(|unit| {
                digits > 0
                    && rest[digits..].starts_with(&format!(" {unit}"))
                    && !rest[digits + 1 + unit.len()..]
                        .starts_with(|ch: char| ch.is_ascii_alphanumeric())
            });
            let Some(unit) = unit else {
                break;
            };
            units += 1;
            rest = &rest[digits + 1 + unit.len()..];
            match rest.strip_prefix(' ') {
                Some(after) if after.starts_with(|ch: char| ch.is_ascii_digit()) => rest = after,
                _ => break,
            }
        }
        (units > 0).then(|| (at, line.len() - at - rest.len()))
    })
}
