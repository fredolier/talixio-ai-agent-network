//! The agent's files. Each path is resolved against its rights, opened without following a link,
//! and checked again once open.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::{blocking, text};
use crate::node::Node;
use crate::policy::Capabilities;

const MAX_READ: u64 = 256 * 1024;

/// Reads a text file.
pub(super) async fn read_file(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let (node, asked) = (node.clone(), PathBuf::from(text(input, "path")?));
    let from = input["from"].as_u64().map(|n| n.max(1) as usize);
    let lines = input["lines"].as_u64().map(|n| n.max(1) as usize);
    blocking(move || {
        let content = read_checked(&node.caps, &node.deny, &asked)?;
        Ok(if from.is_none() && lines.is_none() { content } else { part(&content, from.unwrap_or(1), lines) })
    })
    .await
}

/// Some lines of a text, with where they stand in it.
fn part(content: &str, from: usize, lines: Option<usize>) -> String {
    let total = content.lines().count();
    let shown: Vec<&str> = content.lines().skip(from - 1).take(lines.unwrap_or(usize::MAX)).collect();
    if shown.is_empty() {
        return format!("[no line {from}: the file has {total}]");
    }
    format!("[lines {from} to {} of {total}]\n{}", from + shown.len() - 1, shown.join("\n"))
}

/// Lists a directory, one entry a line.
pub(super) async fn list_dir(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let path = node.caps.resolve_read(Path::new(text(input, "path")?), &node.deny)?;
    let mut dir = tokio::fs::read_dir(&path).await.map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    while let Some(entry) = dir.next_entry().await.map_err(|e| e.to_string())? {
        let kind = entry.file_type().await.map(|t| if t.is_dir() { "/" } else { "" }).unwrap_or("");
        entries.push(format!("{}{kind}", entry.file_name().to_string_lossy()));
        if entries.len() >= 2000 {
            entries.push("… [liste tronquée]".into());
            break;
        }
    }
    entries.sort();
    Ok(if entries.is_empty() { "(dossier vide)".into() } else { entries.join("\n") })
}

/// Writes a text file, in place of what it held.
pub(super) async fn write_file(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let (node, asked) = (node.clone(), PathBuf::from(text(input, "path")?));
    let content = text(input, "content")?.to_string();
    blocking(move || write_checked(&node.caps, &node.deny, &asked, content.as_bytes())).await
}

/// Makes a directory, and those missing above it.
pub(super) async fn make_dir(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let (node, asked) = (node.clone(), PathBuf::from(text(input, "path")?));
    blocking(move || make_dir_checked(&node.caps, &node.deny, &asked)).await
}

/// A file that comes with the agent's role: its text, or a copy where the agent may write.
pub(super) async fn role_file(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let name = text(input, "name")?;
    let file = node.role_files.iter().find(|f| f.name == name).cloned().ok_or("not a file of your role")?;
    let to = input.get("to").and_then(Value::as_str).filter(|to| !to.is_empty()).map(PathBuf::from);
    let node = node.clone();
    blocking(move || {
        let bytes = crate::pack::read_role_file(&file)?;
        match to {
            // the copy lands where write_file could have put it, nowhere else
            Some(to) => write_checked(&node.caps, &node.deny, &to, &bytes),
            None if bytes.len() as u64 > MAX_READ => Err(format!("too large to read here ({} bytes): copy it with `to`", bytes.len())),
            None => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        }
    })
    .await
}

fn read_checked(caps: &Capabilities, denied: &[PathBuf], asked: &Path) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&read_bytes_checked(caps, denied, asked, MAX_READ)?).into_owned())
}

pub(super) fn read_bytes_checked(caps: &Capabilities, denied: &[PathBuf], asked: &Path, max: u64) -> Result<Vec<u8>, String> {
    let real = caps.resolve_read(asked, denied)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    crate::os::no_follow(&mut options);
    let file = options.open(&real).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("ce n'est pas un fichier".into());
    }
    crate::os::same_file(&file, &caps.resolve_read(asked, denied)?)?;
    if meta.len() > max {
        return Err(format!("fichier trop gros ({} octets, maximum {max})", meta.len()));
    }
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub(super) fn write_checked(caps: &Capabilities, denied: &[PathBuf], asked: &Path, content: &[u8]) -> Result<String, String> {
    // a new file in a new directory: refused, the model writes the whole file a second time
    if let Some(parent) = asked.parent().filter(|p| p.symlink_metadata().is_err()) {
        make_dir_checked(caps, denied, parent)?;
    }
    let real = caps.resolve_write(asked, denied)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true);
    crate::os::no_follow(&mut options);
    // ouvert sans rien effacer : le contenu n'est remplacé qu'une fois le fichier vérifié
    let mut file = options.open(&real).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("ce n'est pas un fichier".into());
    }
    // un lien physique donnerait un second nom, ici, à un fichier d'ailleurs
    if crate::os::link_count(&file)? > 1 {
        return Err("écriture refusée : ce fichier a plusieurs noms (lien physique)".into());
    }
    crate::os::same_file(&file, &caps.resolve_write(asked, denied)?)?;
    file.set_len(0).map_err(|e| e.to_string())?;
    file.write_all(content).map_err(|e| e.to_string())?;
    Ok(format!("{} octets écrits dans {}", content.len(), real.display()))
}

/// Crée un dossier et ceux qui manquent au-dessus de lui, un niveau à la fois : chacun est
/// vérifié avant d'être créé (dans un dossier où l'agent écrit, jamais à travers un lien), puis
/// revérifié une fois là.
pub(super) fn make_dir_checked(caps: &Capabilities, denied: &[PathBuf], asked: &Path) -> Result<String, String> {
    // absolu et sans « .. », avant de regarder quoi que ce soit sur le disque
    crate::policy::check_plain_path(asked)?;
    let mut missing = Vec::new();
    let mut at = asked;
    while at.symlink_metadata().is_err() {
        missing.push(at);
        at = at.parent().ok_or("chemin sans dossier parent")?;
        if missing.len() > 16 {
            return Err("trop de niveaux à créer d'un coup".into());
        }
    }
    if missing.is_empty() {
        let real = caps.resolve_write(asked, denied)?;
        return if real.is_dir() { Ok(format!("{} existe déjà", real.display())) } else { Err("un fichier porte déjà ce nom".into()) };
    }
    for dir in missing.into_iter().rev() {
        let real = caps.resolve_write(dir, denied)?;
        std::fs::create_dir(&real).map_err(|e| format!("{} : {e}", real.display()))?;
        // ce qui vient d'être créé est bien là où on l'a voulu
        if caps.resolve_write(dir, denied).ok().as_ref() != Some(&real) {
            // rien ne reste de ce qui a été créé au mauvais endroit (vide, donc sans perte)
            let _ = std::fs::remove_dir(&real);
            return Err("création refusée : le chemin a changé pendant l'opération".into());
        }
    }
    Ok(format!("dossier créé : {}", caps.resolve_write(asked, denied)?.display()))
}

/// Writes one received file as a new file: below `root` at `rel`, or at `root` itself. Each
/// directory on the way is a real directory at its own name (never a link, never elsewhere),
/// the file is created by this call or not at all, and it is where it was meant to be.
pub(super) fn write_received(caps: &Capabilities, denied: &[PathBuf], root: &Path, rel: Option<&str>, content: &[u8]) -> Result<(), String> {
    let mut at = root.to_path_buf();
    if let Some(rel) = rel {
        let mut parts: Vec<&str> = rel.split('/').collect();
        let name = parts.pop().ok_or("empty name")?;
        for part in parts {
            at.push(part);
            match at.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err("a level of the destination is not a directory".into()),
                Err(_) => std::fs::create_dir(&at).map_err(|e| e.to_string())?,
            }
            if caps.resolve_write(&at, denied).ok().as_ref() != Some(&at) {
                return Err("a level of the destination is not where it should be".into());
            }
        }
        at.push(name);
    }
    if caps.resolve_write(&at, denied).ok().as_ref() != Some(&at) {
        return Err("the destination is not where it should be, or not yours to write".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    crate::os::no_follow(&mut options);
    let mut file = options.open(&at).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { "something appeared at the destination".to_string() } else { e.to_string() })?;
    let done = file.write_all(content).map_err(|e| e.to_string()).and_then(|()| {
        // still the file this call created, at the place that was checked
        crate::os::same_file(&file, &at)?;
        if caps.resolve_write(&at, denied).ok().as_ref() != Some(&at) {
            return Err("the destination moved during the operation".into());
        }
        Ok(())
    });
    if done.is_err() {
        drop(file);
        let _ = std::fs::remove_file(&at);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_file_says_where_it_stands() {
        let text = "a\nb\nc\nd\n";
        assert_eq!(part(text, 2, Some(2)), "[lines 2 to 3 of 4]\nb\nc");
        assert_eq!(part(text, 3, None), "[lines 3 to 4 of 4]\nc\nd");
        assert_eq!(part(text, 9, Some(1)), "[no line 9: the file has 4]");
    }

    #[test]
    fn un_dossier_ne_se_cree_que_la_ou_l_agent_ecrit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (open, closed) = (root.join("ouvert"), root.join("ferme"));
        std::fs::create_dir_all(&open).unwrap();
        std::fs::create_dir_all(&closed).unwrap();
        let caps = Capabilities { fs_write: vec![open.clone()], ..Default::default() };
        let make = |path: &Path| make_dir_checked(&caps, &[], path);
        // plusieurs niveaux d'un coup ; une seconde fois : rien à faire
        assert!(make(&open.join("a/b/c")).unwrap().starts_with("dossier créé"));
        assert!(open.join("a/b/c").is_dir());
        assert!(make(&open.join("a/b")).unwrap().ends_with("existe déjà"));
        // hors des dossiers accordés, ou réservé à l'agent : rien n'est créé
        assert!(make(&closed.join("x")).unwrap_err().contains("hors des dossiers autorisés"));
        assert!(!closed.join("x").exists());
        assert!(make(&open.join("../ferme/y")).is_err());
        assert!(make_dir_checked(&caps, &[open.join("a")], &open.join("a/prive")).unwrap_err().contains("réservé"));
        // un fichier porte le nom
        std::fs::write(open.join("f"), "x").unwrap();
        assert!(make(&open.join("f")).is_err());
        // à travers un lien vers ailleurs : refusé, rien n'est créé de l'autre côté
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&closed, open.join("lien")).unwrap();
            assert!(make(&open.join("lien/z")).is_err());
            assert!(!closed.join("z").exists());
        }
    }

    /// A received file lands exactly where its name says, as a new file, or not at all.
    #[cfg(unix)]
    #[test]
    fn a_received_file_never_follows_a_planted_link() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (inbox, private) = (base.join("in"), base.join("private"));
        let root = inbox.join("got");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        // the parent may write both, so only the place tells them apart
        let caps = Capabilities { fs_write: vec![inbox.clone(), private.clone()], ..Default::default() };
        let put = |rel: &str, bytes: &[u8]| write_received(&caps, &[], &root, Some(rel), bytes);
        put("a/b/c.txt", b"one").unwrap();
        assert_eq!(std::fs::read(root.join("a/b/c.txt")).unwrap(), b"one");
        // nothing that exists is replaced
        assert!(put("a/b/c.txt", b"two").is_err());
        assert_eq!(std::fs::read(root.join("a/b/c.txt")).unwrap(), b"one");
        // a link planted during the transfer, as a level or as the file itself
        std::os::unix::fs::symlink(&private, root.join("sub")).unwrap();
        assert!(put("sub/.ssh/authorized_keys", b"key").is_err());
        assert!(put("sub/f", b"x").is_err());
        std::os::unix::fs::symlink(private.join("target"), root.join("leaf")).unwrap();
        assert!(put("leaf", b"x").is_err());
        assert_eq!(std::fs::read_dir(&private).unwrap().count(), 0, "something was written through a link");
        // a level that is a file
        assert!(put("a/b/c.txt/d", b"x").is_err());
        // a single file: at the root itself, new only
        let single = inbox.join("one.bin");
        write_received(&caps, &[], &single, None, b"bytes").unwrap();
        assert!(write_received(&caps, &[], &single, None, b"again").is_err());
        assert_eq!(std::fs::read(&single).unwrap(), b"bytes");
        // out of the agent's rights
        assert!(write_received(&caps, &[], &base.join("elsewhere"), None, b"x").is_err());
        assert!(!base.join("elsewhere").exists());
    }
}
