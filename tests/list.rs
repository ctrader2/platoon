//! The conversation list end to end, in a real terminal with the real binary. A tiny fake claude stands in
//! for the real one (a real claude stops at a trust prompt in new directories), and every directory
//! platoon touches is a temp dir.

mod common;
use common::*;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

struct World {
    claude: PathBuf,
    cache: PathBuf,
    config: PathBuf,
    work: PathBuf,
}

/// A stand-in claude: says how it was started, then gives a shell.
fn fake_claude(dir: &Path) -> PathBuf {
    let p = dir.join("fake-claude.sh");
    fs::write(&p, "#!/bin/sh\necho \"fake-claude args:$* cwd:$(pwd)\"\nexec sh\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

impl World {
    fn new(name: &str) -> Self {
        let base = tmp(name);
        let w = Self { claude: base.join("claude"), cache: base.join("cache"), config: base.join("config"), work: base.join("work") };
        for d in [&w.claude, &w.cache, &w.work, &w.claude.join("sessions")] {
            fs::create_dir_all(d).unwrap();
        }
        // These conversations carry fixed dates that will be old one day: this file is about the list, not auto-archive.
        fs::create_dir_all(&w.config).unwrap();
        fs::write(w.config.join("settings.json"), r#"{"auto_archive_days":0}"#).unwrap();
        w
    }

    fn env(&self) -> Vec<(&'static str, String)> {
        let program = fake_claude(&self.claude);
        vec![
            ("CLAUDE_CONFIG_DIR", self.claude.to_string_lossy().into()),
            ("PLATOON_CACHE_DIR", self.cache.to_string_lossy().into()),
            ("PLATOON_CONFIG_DIR", self.config.to_string_lossy().into()),
            ("PLATOON_CLAUDE_BIN", program.to_string_lossy().into()),
            ("PLATOON_SKIP_SETUP_CHECK", "1".into()),
        ]
    }

    /// A saved conversation in `self.work`, last active `hours_ago` hours before 23:00 on a fixed day.
    fn save(&self, id: &str, prompt: &str, hours_ago: u64) {
        let dir = self.claude.join("projects").join("-work");
        fs::create_dir_all(&dir).unwrap();
        let ts = format!("2026-09-19T{:02}:00:00.000Z", 23 - hours_ago);
        let line = format!(
            r#"{{"type":"user","cwd":"{}","gitBranch":"main","timestamp":"{ts}","message":{{"role":"user","content":"{prompt}"}}}}"#,
            self.work.display()
        );
        let p = dir.join(format!("{id}.jsonl"));
        fs::write(&p, line + "\n").unwrap();
    }

    fn archived(&self) -> Vec<String> {
        let v: serde_json::Value = match fs::read_to_string(self.config.join("archive.json")) {
            Ok(s) => serde_json::from_str(&s).unwrap(),
            Err(_) => return vec![],
        };
        v["archived"].as_object().unwrap().keys().cloned().collect()
    }

    fn cleanup(&self) {
        if let Some((pid, _)) = find_host(&self.cache) {
            unsafe { libc::kill(pid as i32, libc::SIGKILL) }; // interactive sh ignores SIGTERM
            until("shell to exit", || !alive(pid));
        }
    }
}

#[test]
fn enter_on_a_saved_conversation_resumes_it_in_its_own_directory_with_no_dialog() {
    let w = World::new("list-resume");
    w.save("beef-0001-aaaa", "refactor the widget", 5);
    let mut t = Term::spawn(&[], &w.env(), &w.work, 30, 110);
    // The row, its status and the counts fill in together; half a frame can be read, so wait for all of them.
    // Listed although nothing is running it: the hollow mark, and no status word.
    t.wait_for_all(&["refactor the widget", "○", "Active  1"]);
    assert!(!t.stable().contains("idle"), "{}", t.text());
    assert!(t.stable().split_whitespace().collect::<Vec<_>>().join(" ").contains("Active 1"), "{}", t.text());
    t.send(b"\r");
    t.wait_for_all(&["fake-claude args:--resume beef-0001-aaaa", &format!("cwd:{}", w.work.display())]);
    let text = t.stable();
    assert!(!text.contains("Take over") && !text.contains("Reload"), "no dialog for a resting conversation:\n{text}");

    t.send(&[0]); // ctrl+space: back to the list
    t.wait_for("enter open");
    t.send(b"q");
    t.wait_for("running: platoon picks");
    t.wait_exit();
    assert!(find_host(&w.cache).is_some(), "the resumed session must keep running after platoon quits");
    w.cleanup();
}

#[test]
fn archive_from_the_list_then_open_from_the_archive_restores_and_resumes() {
    let w = World::new("list-archive");
    w.save("aaaa-0001", "older conversation", 10);
    w.save("bbbb-0002", "newer conversation", 1);
    let mut t = Term::spawn(&[], &w.env(), &w.work, 30, 110);
    t.wait_for_flat("Active 2");

    // Archive whichever row is selected, then see the counts and the file change.
    t.send(b"a");
    t.wait_for_flat("Active 1");
    assert!(t.flat().contains("Archived 1"), "{}", t.text());
    let gone = w.archived();
    assert_eq!(gone.len(), 1);

    // Switch tabs with the number key; the archived one is there. Enter restores it and opens it.
    t.send(b"\x1b[C"); // right arrow: Archived
    t.wait_for("a restore");
    t.send(b"\r");
    t.wait_for(&format!("fake-claude args:--resume {}", gone[0]));
    until("the archive file to drop it", || w.archived().is_empty());

    t.send(&[0]);
    t.wait_for_flat("Active 2");
    t.send(b"q");
    t.wait_exit();
    w.cleanup();
}

/// Milliseconds since the epoch, now.
fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

impl World {
    /// A conversation in `self.work` on Opus 5.5 (a 1M model): its replies, each at (ms, tokens in the context).
    fn talk(&self, id: &str, replies: &[(u64, u64)]) {
        let dir = self.claude.join("projects").join("-work");
        fs::create_dir_all(&dir).unwrap();
        let cwd = self.work.to_string_lossy();
        let mut lines = Vec::new();
        for (ms, tokens) in replies {
            lines.push(serde_json::json!({"type":"user","cwd":cwd,"timestamp":iso(ms - 5_000),"message":{"role":"user","content":"measure the room"}}));
            lines.push(serde_json::json!({"type":"assistant","cwd":cwd,"timestamp":iso(*ms),"message":{"model":"claude-opus-5-5",
                "usage":{"input_tokens":1_000,"cache_creation_input_tokens":0,"cache_read_input_tokens":tokens - 1_000,"output_tokens":20}}}));
        }
        let text: String = lines.iter().map(|l| l.to_string() + "\n").collect();
        fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
    }

    /// `platoon statusline` as Claude Code runs it, with `input` on stdin.
    fn status_line(&self, input: &serde_json::Value) {
        use std::io::Write;
        let mut child = std::process::Command::new(BIN)
            .arg("statusline")
            .envs(NO_REAL_CODEX)
            .env(NO_REAL_CLAUDE.0, NO_REAL_CLAUDE.1)
            .env("CLAUDE_CONFIG_DIR", &self.claude)
            .env("PLATOON_CACHE_DIR", &self.cache)
            .env("PLATOON_CONFIG_DIR", &self.config)
            .env("PLATOON_NO_UPDATE_CHECK", "1")
            .env_remove("PLATOON_TASK")
            .env_remove("PLATOON_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    }
}

#[test]
fn the_context_figure_is_of_the_room_claude_code_reported_from_either_source() {
    let w = World::new("list-context-room");
    let first = now_ms() - 10 * 60_000;
    w.talk("cafe-0001", &[(first, 300_000)]);
    // Claude Code 2.1.353 reports after that reply: 300,000 tokens are 75% of its 400K auto-compact window.
    w.status_line(&serde_json::json!({"session_id": "cafe-0001", "version": "2.1.353", "model": {"id": "claude-opus-5-5"},
        "context_window": {"used_percentage": 75, "remaining_percentage": 25, "total_input_tokens": 300_000,
            "context_window_size": 1_000_000}}));
    let mut t = Term::spawn(&[], &w.env(), &w.work, 30, 110);
    t.wait_for_all(&["measure the room", "75%"]);
    // The conversation goes on before Claude Code reports again: 340,000 of the same 400K room is 85% (of the whole
    // 1M window it would read 34%).
    w.talk("cafe-0001", &[(first, 300_000), (now_ms() + 2_000, 340_000)]);
    t.wait_for("85%");
    assert!(!t.stable().contains("34%"), "{}", t.text());
    t.send(b"q");
    t.wait_exit();
}
