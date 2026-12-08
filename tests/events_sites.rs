//! Every line the activity log gets has its typed event for a host (#74), and every event says
//! where it comes from: each `proposals::log(` in `src/` has an `events::emit(` beside it (within
//! the three lines after it), or a `// event:` note just above it saying where its event comes
//! from (a save's `space_changed`) or why it has none; and each `events::emit(` either sits beside
//! a `proposals::log(` or carries a `// event:` note saying why there is no activity line. A new
//! site of either kind that says neither fails here, by file and line.

use std::fs;
use std::path::Path;

fn code_lines(text: &str) -> Vec<(usize, String)> {
    text.lines().enumerate().map(|(i, l)| (i + 1, l.to_string())).collect()
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

#[test]
fn every_activity_line_has_its_event_and_every_event_says_where_it_comes_from() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut logs = 0;
    let mut paired = 0;
    let mut emits = 0;
    let mut lonely: Vec<String> = Vec::new();
    let mut files: Vec<_> = fs::read_dir(&src).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "rs")).collect();
    files.sort();
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let text = fs::read_to_string(&path).unwrap();
        let lines = code_lines(&text);
        let note_above = |i: usize| (1..=2).any(|k| i >= k && lines[i - k].1.contains("// event:"));
        for (i, (n, line)) in lines.iter().enumerate() {
            if is_comment(line) {
                continue;
            }
            if line.contains("proposals::log(") {
                logs += 1;
                let beside = lines.iter().skip(i + 1).take(3).any(|(_, l)| !is_comment(l) && l.contains("events::emit("));
                if beside || note_above(i) || line.contains("// event:") {
                    paired += 1;
                } else {
                    lonely.push(format!("src/{}:{}: an activity line with no event beside it and no `// event:` note", name, n));
                }
            }
            if line.contains("events::emit(") && name != "events.rs" {
                emits += 1;
                let beside = lines.iter().take(i).rev().take(3).any(|(_, l)| !is_comment(l) && l.contains("proposals::log("));
                if !(beside || note_above(i) || line.contains("// event:")) {
                    lonely.push(format!("src/{}:{}: an event with no activity line beside it and no `// event:` note", name, n));
                }
            }
        }
    }
    assert!(lonely.is_empty(), "\n{}\n", lonely.join("\n"));
    assert_eq!(logs, paired);
    // the activity log keeps its writers (about 25 in 0.4.3, 27 in 0.4.4), and the events theirs
    assert!(logs >= 25 && emits >= 20, "{} activity lines, {} events: did the scan find the code?", logs, emits);
}
