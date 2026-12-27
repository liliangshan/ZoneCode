//! `.LLSOAI` keeps data that must not leave this computer. The user can look into it, but it stays out of
//! the change journal, and the project's `.gitignore` is only touched when the user asks for that.
use super::{Folder, Issue, MAX_BYTES, Result, Store, valid};
use std::io::Write;
use uuid::Uuid;

pub(super) const NAME: &str = ".LLSOAI";
const RULES: &str = ".gitignore";

/// Some file systems find it under any case.
pub(super) fn named(name: &str) -> bool {
    name.eq_ignore_ascii_case(NAME)
}

/// Whether the inspector shows this entry. The service settings hold credentials and logs, and stay hidden.
pub(super) fn shown(parents: &[&str], name: &str) -> bool {
    named(name)
        || valid(name)
            && !(parents.last().is_some_and(|dir| named(dir))
                && name.eq_ignore_ascii_case("zonecode-mcp"))
}

/// The last rule for the folder decides, as in Git.
fn ignored(rules: &str) -> bool {
    rules.lines().fold(false, |found, line| {
        let line = line.trim_start_matches('\u{feff}').trim_end();
        let (rule, on) = line
            .strip_prefix('!')
            .map_or((line, true), |rule| (rule, false));
        let rule = rule
            .strip_prefix("**/")
            .or(rule.strip_prefix('/'))
            .unwrap_or(rule);
        let rule = rule
            .strip_suffix("/**")
            .or(rule.strip_suffix("/*"))
            .or(rule.strip_suffix('/'))
            .unwrap_or(rule);
        if rule == NAME { on } else { found }
    })
}

impl Store {
    /// Whether the project's `.gitignore` covers `.LLSOAI`. With `add`, append the rule if it is missing.
    pub fn ignore_private(&self, id: Uuid, add: bool) -> Result<bool> {
        self.inspect(id, |root| {
            let dir = Folder::open(root, &[])?;
            let before = dir.snapshot(RULES)?;
            let old = before.as_ref().map_or("", |file| file.text.as_str());
            if ignored(old) || !add {
                return Ok(ignored(old));
            }
            let end = if old.contains("\r\n") { "\r\n" } else { "\n" };
            let gap = if old.is_empty() || old.ends_with('\n') {
                ""
            } else {
                end
            };
            let text = format!("{old}{gap}{NAME}/{end}");
            if text.len() > MAX_BYTES {
                return Err(Issue::Text);
            }
            let stage = format!(".zonecode-undo-{}", Uuid::new_v4());
            let mut file = dir.create(&stage)?;
            let written = (|| -> Result<()> {
                file.write_all(text.as_bytes())?;
                Folder::permissions(&file, before.as_ref().map_or(0o644, |file| file.stamp.mode))?;
                Ok(file.sync_all()?)
            })();
            drop(file);
            let published = written.and_then(|()| {
                // Another program may have saved the file since it was read.
                if dir.snapshot(RULES)? != before {
                    return Err(Issue::Conflict);
                }
                if before.is_some() {
                    dir.replace(&stage, RULES)
                } else {
                    dir.move_new(&stage, RULES)
                }
            });
            if let Err(issue) = published {
                let _ = dir.discard(&stage);
                return Err(issue);
            }
            dir.sync()?;
            Ok(true)
        })
    }
}
