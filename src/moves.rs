//! Which shell lines of a Claude Code task's session move files only inside its folders, so platoon's hook lets them run
//! without Claude Code's permission prompt (`agents::claude::MOVES_HOOK`: since Claude Code 2.1.340 accept edits mode
//! asks before every `mv`).
//!
//! A line is let through (`inside_only`) when it is read for sure (`askmatch::plain_commands`: no expansion,
//! substitution, glob, `~` or redirection), every command in it is `mv` with options known to write nowhere else, and
//! every path it names lies inside one of the session's folders once links are followed (`entry`, `landing`), is not
//! the folder itself, and is no file Claude Code guards (`agents::claude::guarded_path`). Anything else is not, and Claude
//! Code asks as it would have: a line that also runs another program (`cd /tmp && mv a b`, `mv a b && git push`), a
//! path outside (`../../x`, a link that leads out), a path platoon can't read (`$VAR`, `*.txt`, `~/x`).

use crate::agents::claude::guarded_path;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

/// Does the shell line `line`, run in `cwd`, do nothing but move files inside `folders` (see the module's comment)?
pub fn inside_only(line: &str, cwd: &Path, folders: &[PathBuf]) -> bool {
    let folders: Vec<PathBuf> = folders.iter().filter_map(|f| fs::canonicalize(f).ok()).collect();
    if folders.is_empty() || !cwd.is_absolute() {
        return false;
    }
    match crate::askmatch::plain_commands(line) {
        Some(commands) if !commands.is_empty() => commands.iter().all(|words| one_move(words, cwd, &folders)),
        _ => false,
    }
}

/// What one `mv` command's words say: its sources and where they go.
struct Move<'a> {
    sources: Vec<&'a str>,
    target: &'a str,
    /// `-t DIR`: the target is a folder the sources go into. `-T`: the target is the one new name. Neither: a folder
    /// when it is one, else the new name.
    into: Goes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goes {
    Folder,
    Name,
    Either,
}

/// The program names a move is run by.
const MV: [&str; 3] = ["mv", "/bin/mv", "/usr/bin/mv"];

/// `mv`'s words read: None for anything but `mv` with options that write only where its paths say (GNU's and BSD's:
/// `-f`, `-i`, `-n`, `-v`, `-u`, `-T`, `-t`). Not its backups (`-b`, `-S`: a suffix can hold a `/`), nor anything else.
fn parse(words: &[String]) -> Option<Move<'_>> {
    let (program, rest) = words.split_first()?;
    if !MV.contains(&program.as_str()) {
        return None;
    }
    let (mut operands, mut target_dir, mut no_target_dir, mut options_end) = (Vec::new(), None, false, false);
    let mut it = rest.iter();
    while let Some(w) = it.next() {
        if options_end || !w.starts_with('-') || w == "-" {
            operands.push(w.as_str());
            continue;
        }
        match w.as_str() {
            "--" => options_end = true,
            "--force" | "--interactive" | "--no-clobber" | "--verbose" | "--update" | "--strip-trailing-slashes" => {}
            "--no-target-directory" => no_target_dir = true,
            "--target-directory" => target_dir = Some(it.next()?.as_str()),
            long if long.starts_with("--") => {
                if let Some(dir) = long.strip_prefix("--target-directory=") {
                    target_dir = Some(dir);
                } else if !long.starts_with("--update=") {
                    return None;
                }
            }
            short => {
                let flags = &short[1..];
                for (i, c) in flags.char_indices() {
                    match c {
                        'f' | 'i' | 'n' | 'v' | 'u' => {}
                        'T' => no_target_dir = true,
                        't' => {
                            let dir = &flags[i + 1..];
                            target_dir = Some(if dir.is_empty() { it.next()?.as_str() } else { dir });
                            break;
                        }
                        _ => return None,
                    }
                }
            }
        }
    }
    match (target_dir, no_target_dir) {
        (Some(_), true) => None,
        (Some(dir), false) if !operands.is_empty() => Some(Move { sources: operands, target: dir, into: Goes::Folder }),
        (None, _) if operands.len() >= 2 => {
            let target = operands.pop()?;
            if no_target_dir && operands.len() != 1 {
                return None;
            }
            Some(Move { sources: operands, target, into: if no_target_dir { Goes::Name } else { Goes::Either } })
        }
        _ => None,
    }
}

/// Is this one command a move inside `folders` (canonical)?
fn one_move(words: &[String], cwd: &Path, folders: &[PathBuf]) -> bool {
    let Some(m) = parse(words) else { return false };
    let inside = |p: &Path, may_be_folder: bool| {
        folders.iter().any(|f| match p.strip_prefix(f) {
            Ok(rel) if rel.as_os_str().is_empty() => may_be_folder,
            Ok(rel) => !guarded_path(rel),
            Err(_) => false,
        })
    };
    if !m.sources.iter().all(|s| entry(cwd, s).is_some_and(|p| inside(&p, false))) {
        return false;
    }
    let goes_into = match m.into {
        Goes::Folder => true,
        Goes::Name => false,
        // As `mv` decides: into the target when it is a folder (a link to one counts).
        Goes::Either => absolute(cwd, m.target).is_some_and(|p| p.is_dir()),
    };
    if goes_into {
        // Each source lands in the folder under its own name, which was checked with it.
        landing(cwd, m.target).is_some_and(|p| p.is_dir() && inside(&p, true))
    } else {
        // One new name, for one source (with more, `mv` refuses by itself).
        m.sources.len() == 1 && entry(cwd, m.target).is_some_and(|p| inside(&p, false))
    }
}

/// `word` as an absolute path from `cwd`, as written (None for an empty word).
fn absolute(cwd: &Path, word: &str) -> Option<PathBuf> {
    (!word.is_empty()).then(|| cwd.join(word))
}

/// Where the entry `word` names really is: its folder with every link followed, then its own name, not followed (`mv`
/// moves a link, not what it leads to). None when that can't be said for sure: a name that is `..`, or a folder on the
/// way that isn't there.
fn entry(cwd: &Path, word: &str) -> Option<PathBuf> {
    let path = absolute(cwd, word)?;
    let name = match path.components().next_back()? {
        Component::Normal(n) => n.to_os_string(),
        _ => return None,
    };
    Some(real(path.parent()?)?.join(name))
}

/// Where the folder `word` names really is, every link followed (it must be there).
fn landing(cwd: &Path, word: &str) -> Option<PathBuf> {
    real(&absolute(cwd, word)?)
}

/// The real path of the folder `dir`, links followed, when it is there.
fn real(dir: &Path) -> Option<PathBuf> {
    fs::canonicalize(dir).ok().filter(|p| p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let base = crate::testkit::removed_at_exit(std::env::temp_dir().join(format!("platoon-moves-{name}-{}", std::process::id())));
        let _ = fs::remove_dir_all(&base);
        let (work, task, outside) = (base.join("repo-worktrees/task-3"), base.join("config/tasks/3"), base.join("elsewhere"));
        for d in [work.join("src/deep"), task.clone(), outside.clone(), work.join(".git-dir")] {
            fs::create_dir_all(d).unwrap();
        }
        for f in [work.join("a.txt"), work.join("src/b.rs"), outside.join("o.txt"), task.join("notes.md")] {
            fs::write(f, "x").unwrap();
        }
        (fs::canonicalize(&base).unwrap(), work, task, outside)
    }

    #[test]
    fn a_line_of_moves_inside_the_folders_is_let_through_and_nothing_else_is() {
        let (_base, work, task, outside) = world("table");
        let folders = [work.clone(), task.clone()];
        let o = outside.display();
        let t = task.display();
        let yes = [
            "mv a.txt b.txt",
            "mv a.txt src/",
            "mv a.txt src",
            "mv src/b.rs src/deep/c.rs",
            "mv -f a.txt src/deep/",
            "mv -v -- a.txt 'name with spaces.txt'",
            "mv \"a.txt\" src/deep/new.txt",
            "mv -t src a.txt",
            "mv --target-directory=src a.txt",
            "mv -T a.txt z.txt",
            "mv a.txt b.txt && mv src/b.rs src/c.rs",
            "mv a.txt b.txt; mv b.txt c.txt",
            "/bin/mv a.txt b.txt",
            "mv src/b.rs .",
            "mv src/deep/../b.rs src/c.rs",
        ];
        for line in yes {
            assert!(inside_only(line, &work, &folders), "let through: {line}");
        }
        let into_task = format!("mv a.txt {t}/a.txt");
        assert!(inside_only(&into_task, &work, &folders), "the task's own folder is one of the session's");
        let no = [
            format!("mv a.txt {o}/a.txt"),
            format!("mv {o}/o.txt a.txt"),
            format!("mv a.txt {o}"),
            "mv a.txt ../../x".into(),
            "mv a.txt ../task-4/a.txt".into(),
            "mv $HOME/x a.txt".into(),
            "mv \"$VAR\" a.txt".into(),
            "mv *.txt src/".into(),
            "mv a.txt ~/x".into(),
            "mv a.txt b.txt && git push".into(),
            "cd /tmp && mv a.txt b.txt".into(),
            "mv a.txt b.txt | tee log".into(),
            "mv a.txt b.txt > log".into(),
            "mv $(echo a.txt) b.txt".into(),
            "mv `echo a.txt` b.txt".into(),
            "sh -c 'mv a.txt b.txt'".into(),
            "sudo mv a.txt b.txt".into(),
            "env -C /tmp mv a.txt b.txt".into(),
            "X=1 mv a.txt b.txt".into(),
            "mv a.txt".into(),
            "mv".into(),
            "mv -b a.txt b.txt".into(),
            "mv -S /x a.txt b.txt".into(),
            "mv --suffix=../x a.txt b.txt".into(),
            "mv a.txt .git".into(),
            "mv a.txt .claude/settings.local.json".into(),
            "mv a.txt .github/workflows/x.yml".into(),
            "mv a.txt CLAUDE.md".into(),
            "mv a.txt src/.envrc".into(),
            "mv .git-dir x".into(),
            "mv a.txt missing/b.txt".into(),
            "mv . ../moved".into(),
            "mv src/deep/.. x".into(),
            "mv a.txt b.txt c.txt".into(),
            "mv -T a.txt b.txt src".into(),
            "".into(),
            "echo hi".into(),
        ];
        for line in &no {
            assert!(!inside_only(line, &work, &folders), "not let through: {line}");
        }
        assert!(!inside_only("mv a.txt b.txt", Path::new("relative"), &folders), "a cwd that isn't a full path");
        assert!(!inside_only("mv a.txt b.txt", &work, &[]), "no folders");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_out_of_the_folders_is_outside() {
        let (_base, work, task, outside) = world("links");
        let folders = [work.clone(), task.clone()];
        std::os::unix::fs::symlink(&outside, work.join("out")).unwrap();
        std::os::unix::fs::symlink(outside.join("o.txt"), work.join("o-link")).unwrap();
        assert!(!inside_only("mv a.txt out/a.txt", &work, &folders), "a folder on the way leads out");
        assert!(!inside_only("mv a.txt out", &work, &folders), "into a linked folder outside");
        assert!(!inside_only("mv out/o.txt a2.txt", &work, &folders), "from a linked folder outside");
        // The link itself is inside: moving it moves the link, not the file it leads to.
        assert!(inside_only("mv o-link src/o-link", &work, &folders));
        // The worktree reached through a link of its own is still the worktree.
        let via = work.parent().unwrap().join("via");
        std::os::unix::fs::symlink(&work, &via).unwrap();
        assert!(inside_only("mv a.txt b.txt", &via, &folders));
    }
}
