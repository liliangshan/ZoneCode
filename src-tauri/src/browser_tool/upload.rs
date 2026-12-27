//! Which files the model may give to a website, and when the user decides. The user's own choice in a window of the
//! system never comes through here.
use crate::storage::{Store, system::Upload};
use serde_json::Value;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Who answers when the CLI asks about an upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Consent {
    /// The user has allowed all uploads in the settings.
    Given,
    /// Files of the project follow the access setting of the area.
    Access,
    /// A file from elsewhere needs the user, even with full access.
    User,
}

/// Real paths, so that a link inside the project does not hide a file outside of it.
fn files(root: &Path, args: &Value) -> Result<(Vec<PathBuf>, bool), String> {
    let rows = args["paths"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if rows.is_empty() || rows.len() > 20 {
        return Err("paths needs 1 to 20 files.".into());
    }
    let root = root
        .canonicalize()
        .map_err(|_| "The project folder is not available.")?;
    let mut outside = false;
    let mut paths = Vec::new();
    for row in rows {
        let name = row.as_str().filter(|name| !name.is_empty());
        let name = name.ok_or("Every path must be a text.")?;
        let path = root.join(name).canonicalize().ok();
        let path = path
            .filter(|path| path.is_file())
            .ok_or_else(|| format!("There is no file at {name}."))?;
        outside |= !path.starts_with(&root);
        paths.push(path);
    }
    Ok((paths, outside))
}

fn root(store: &Store, project: Uuid) -> Option<PathBuf> {
    let rows = store.list_projects().ok()?;
    rows.into_iter()
        .find(|row| row.project_id == project)
        .map(|row| row.path)
}

/// Settings that cannot be read allow nothing.
fn always(store: &Store) -> bool {
    matches!(store.load_preferences(), Ok(Some(saved)) if saved.browser_upload == Upload::Allow)
}

pub(crate) fn consent(store: &Store, project: Uuid, args: &Value) -> Consent {
    if always(store) {
        return Consent::Given;
    }
    match root(store, project).map(|root| files(&root, args)) {
        // Nothing is sent for a call that fails anyway. It is checked again when it is made.
        Some(Ok((_, false)) | Err(_)) => Consent::Access,
        _ => Consent::User,
    }
}

/// The files of one call. The setting and the files may have changed since the CLI asked.
pub(super) fn admitted(
    store: &Store,
    project: Uuid,
    args: &Value,
    approved: bool,
) -> Result<Vec<PathBuf>, String> {
    let root = root(store, project).ok_or("The project is not open.")?;
    let (paths, outside) = files(&root, args)?;
    if outside && !approved && !always(store) {
        return Err("The user has not allowed this file outside the project.".into());
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_files_of_the_project_go_without_the_user() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, project) = (tmp.path().join("home"), tmp.path().join("project"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(project.join("docs")).unwrap();
        std::fs::write(project.join("docs/a.txt"), "a").unwrap();
        let secret = tmp.path().join("secret.txt");
        std::fs::write(&secret, "s").unwrap();
        let store = Store::open(&home).unwrap();
        let id = store.register(&project).unwrap().project_id;
        let ask = |args: &Value| consent(&store, id, args);
        let send = |args: &Value, approved| admitted(&store, id, args, approved);

        let own = json!({"paths":["docs/a.txt"]});
        assert_eq!(ask(&own), Consent::Access);
        assert!(send(&own, false).is_ok());
        let mut other = vec![
            json!({"paths":[secret]}),
            json!({"paths":["../secret.txt"]}),
            json!({"paths":["docs/a.txt", secret]}),
        ];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, project.join("link.txt")).unwrap();
            other.push(json!({"paths":["link.txt"]}));
        }
        for args in &other {
            assert_eq!(ask(args), Consent::User, "{args}");
            assert!(send(args, false).is_err() && send(args, true).is_ok());
        }
        for args in [
            json!({}),
            json!({"paths":[]}),
            json!({"paths":["docs"]}),
            json!({"paths":["none"]}),
        ] {
            assert!(send(&args, true).is_err(), "{args}");
        }
        assert_eq!(consent(&store, Uuid::new_v4(), &own), Consent::User);

        let mut saved: crate::storage::system::Preferences = serde_json::from_value(json!({
            "schemaVersion":1,"theme":"dark","language":null,"size":"normal","uiFont":"system","chatFont":"inherit",
            "startup":true,"finished":true,"question":true,"authorization":true
        }))
        .unwrap();
        store.save_preferences(&saved).unwrap();
        assert_eq!(ask(&other[0]), Consent::User);
        saved.browser_upload = Upload::Allow;
        store.save_preferences(&saved).unwrap();
        assert_eq!(ask(&other[0]), Consent::Given);
        assert!(send(&other[0], false).is_ok());
    }
}
