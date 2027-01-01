//! The game's view of the file system.
//!
//! `C:` is a writable host folder. Under `C:\SR` it is overlaid on the game's folder (`HIOCTANE\` beside the program),
//! so the game sees a complete installation while every write (settings, saved games) lands in the host folder: a file
//! the game writes is copied there first, and its own folder is never modified.

use std::fs;
use std::path::PathBuf;

pub const INSTALL_DIR: &str = "C:\\SR";

#[derive(Clone, Debug)]
pub enum Node {
    HostFile(PathBuf),
    HostDir(PathBuf),
}

impl Node {
    pub fn is_dir(&self) -> bool {
        matches!(self, Node::HostDir(_))
    }
}

/// One directory listing entry (merged from both folders).
#[derive(Clone, Debug)]
pub struct ListEntry {
    pub name: String,
    pub size: u32,
    pub is_dir: bool,
    /// DOS packed date and time.
    pub date: u16,
    pub time: u16,
}

pub struct Vfs {
    /// The game's folder that `C:\SR` shows.
    pub game_dir: PathBuf,
    /// Host folder that is drive C:.
    pub c_root: PathBuf,
    pub cur_drive: u8,
    /// Current directory per drive, without drive letter, e.g. `\SR`.
    pub cwd: [String; 26],
}

pub fn dos_datetime(y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8) -> (u16, u16) {
    let date = ((y.saturating_sub(1980)) << 9) | ((mo as u16) << 5) | d as u16;
    let time = ((h as u16) << 11) | ((mi as u16) << 5) | (s as u16 / 2);
    (date, time)
}

fn host_datetime(meta: &fs::Metadata) -> (u16, u16) {
    use std::time::UNIX_EPOCH;
    let secs = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let (y, mo, d, h, mi, s) = crate::time::civil_from_unix(secs as i64);
    dos_datetime(y as u16, mo, d, h, mi, s)
}

impl Vfs {
    pub fn new(game_dir: PathBuf, c_root: PathBuf) -> Result<Vfs, String> {
        if !game_dir.is_dir() {
            return Err(format!("{} is not a folder", game_dir.display()));
        }
        fs::create_dir_all(c_root.join("SR")).map_err(|e| format!("cannot create {}: {e}", c_root.display()))?;
        let mut cwd: [String; 26] = Default::default();
        for c in cwd.iter_mut() {
            *c = "\\".into();
        }
        cwd[2] = "\\SR".into();
        Ok(Vfs { game_dir, c_root, cur_drive: 2, cwd })
    }

    /// The host path of `rel` (a path below `C:\SR`) in the game folder.
    fn game_path(&self, rel: &str) -> PathBuf {
        let mut p = self.game_dir.clone();
        for part in rel.split('\\').filter(|s| !s.is_empty()) {
            p.push(part);
        }
        p
    }

    /// Make a DOS path absolute and canonical: `C:\SR\GFX\MAP11.DAT`.
    pub fn absolute(&self, path: &[u8]) -> String {
        let p = String::from_utf8_lossy(path).replace('/', "\\").to_ascii_uppercase();
        let (drive, rest) = if p.len() >= 2 && p.as_bytes()[1] == b':' {
            (p.as_bytes()[0] - b'A', p[2..].to_string())
        } else {
            (self.cur_drive, p)
        };
        let full = if rest.starts_with('\\') {
            rest
        } else {
            let cwd = &self.cwd[drive as usize % 26];
            if cwd.ends_with('\\') { format!("{cwd}{rest}") } else { format!("{cwd}\\{rest}") }
        };
        let mut parts: Vec<&str> = Vec::new();
        for part in full.split('\\') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        format!("{}:\\{}", (b'A' + drive) as char, parts.join("\\"))
    }

    fn split(abs: &str) -> (u8, &str) {
        (abs.as_bytes()[0] - b'A', abs[3..].trim_end_matches('\\'))
    }

    fn host_path(&self, rel: &str) -> PathBuf {
        let mut p = self.c_root.clone();
        for part in rel.split('\\').filter(|s| !s.is_empty()) {
            p.push(part);
        }
        p
    }

    /// The path in the game's folder a path of drive C: maps to, if it is inside `C:\SR`.
    fn in_game(rel: &str) -> Option<&str> {
        if rel.eq_ignore_ascii_case("SR") {
            Some("")
        } else if rel.len() > 3 && rel[..3].eq_ignore_ascii_case("SR\\") {
            Some(&rel[3..])
        } else {
            None
        }
    }

    pub fn lookup(&self, abs: &str) -> Option<Node> {
        let (drive, rel) = Self::split(abs);
        if drive != 2 {
            return None;
        }
        let node = |p: PathBuf| fs::metadata(&p).ok().map(|m| if m.is_dir() { Node::HostDir(p) } else { Node::HostFile(p) });
        node(self.host_path(rel)).or_else(|| node(self.game_path(Self::in_game(rel)?)))
    }

    pub fn drive_exists(&self, drive: u8) -> bool {
        drive == 2
    }

    /// Host path for writing `abs` (only drive C: is writable). Creates parent folders.
    /// If the file only exists in the game's folder and `copy_existing`, it is copied first.
    pub fn writable(&self, abs: &str, copy_existing: bool) -> Result<PathBuf, u16> {
        let (drive, rel) = Self::split(abs);
        if drive != 2 {
            return Err(5); // access denied
        }
        let host = self.host_path(rel);
        if let Some(parent) = host.parent() {
            if !parent.exists() {
                // only create folders that exist in the merged view
                let parent_abs = abs.rsplit_once('\\').map(|(p, _)| p).unwrap_or("C:\\");
                let parent_abs = if parent_abs.len() == 2 { format!("{parent_abs}\\") } else { parent_abs.to_string() };
                match self.lookup(&parent_abs) {
                    Some(n) if n.is_dir() => fs::create_dir_all(parent).map_err(|_| 3u16)?,
                    _ => return Err(3), // path not found
                }
            }
        }
        if copy_existing && !host.exists() {
            match self.lookup(abs) {
                // the game folder's file: the folder is never written
                Some(Node::HostFile(src)) if src != host => {
                    fs::copy(&src, &host).map_err(|_| 5u16)?;
                }
                _ => {}
            }
        }
        Ok(host)
    }

    /// List the directory `dir_abs`: the host folder's entries, then the game folder's that are not among them.
    pub fn list(&self, dir_abs: &str) -> Vec<ListEntry> {
        let mut out: Vec<ListEntry> = Vec::new();
        let (drive, rel) = Self::split(dir_abs);
        if drive != 2 {
            return out;
        }
        for dir in [Some(self.host_path(rel)), Self::in_game(rel).map(|r| self.game_path(r))].into_iter().flatten() {
            let Ok(rd) = fs::read_dir(dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_ascii_uppercase();
                if out.iter().any(|x| x.name == name) {
                    continue;
                }
                if let Ok(meta) = e.metadata() {
                    let (date, time) = host_datetime(&meta);
                    out.push(ListEntry { name, size: meta.len().min(u32::MAX as u64) as u32, is_dir: meta.is_dir(), date, time });
                }
            }
        }
        out
    }
}

/// DOS wildcard match on 8.3 names (`*.RPL`, `REP????.RPL`, `*.*`).
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    fn split83(s: &str) -> (String, String) {
        match s.rsplit_once('.') {
            Some((b, e)) => (b.to_string(), e.to_string()),
            None => (s.to_string(), String::new()),
        }
    }
    fn part(p: &str, n: &str, len: usize) -> bool {
        let p: Vec<char> = p.chars().collect();
        let n: Vec<char> = n.chars().collect();
        let mut i = 0;
        while i < len {
            match p.get(i) {
                Some('*') => return true,
                Some('?') => {}
                Some(&c) => {
                    if n.get(i) != Some(&c) {
                        return false;
                    }
                }
                None => return n.get(i).is_none(),
            }
            i += 1;
        }
        true
    }
    let (pb, pe) = split83(&pattern.to_ascii_uppercase());
    let (nb, ne) = split83(&name.to_ascii_uppercase());
    part(&pb, &nb, 8) && part(&pe, &ne, 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.*", "GAME.DAT"));
        assert!(wildcard_match("*.RPL", "REP0001.RPL"));
        assert!(!wildcard_match("*.RPL", "REP0001.DAT"));
        assert!(wildcard_match("REP????.RPL", "REP0001.RPL"));
        assert!(wildcard_match("MAP?1.DAT", "MAP21.DAT"));
        assert!(!wildcard_match("MAP?1.DAT", "MAP22.DAT"));
        assert!(wildcard_match("*", "README"));
    }

    #[test]
    fn the_game_folder_under_the_written_one() {
        let base = std::env::temp_dir().join(format!("hio_vfs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (game, c) = (base.join("HIOCTANE"), base.join("C"));
        fs::create_dir_all(game.join("DATA")).unwrap();
        fs::write(game.join("DATA").join("A.DAT"), b"game").unwrap();
        fs::write(game.join("DATA").join("B.DAT"), b"game").unwrap();
        let v = Vfs::new(game.clone(), c.clone()).unwrap();
        let text = |p: &str| match v.lookup(p) {
            Some(Node::HostFile(f)) => String::from_utf8(fs::read(f).unwrap()).unwrap(),
            _ => String::new(),
        };
        assert_eq!(v.absolute(b"data/a.dat"), "C:\\SR\\DATA\\A.DAT");
        assert_eq!(text("C:\\SR\\DATA\\A.DAT"), "game");
        // written: a copy of its own, the game's file as it was
        let w = v.writable("C:\\SR\\DATA\\A.DAT", true).unwrap();
        assert_eq!(fs::read(&w).unwrap(), b"game");
        fs::write(&w, b"changed").unwrap();
        assert_eq!((text("C:\\SR\\DATA\\A.DAT"), fs::read(game.join("DATA").join("A.DAT")).unwrap()), ("changed".into(), b"game".to_vec()));
        let mut names: Vec<(String, u32)> = v.list("C:\\SR\\DATA").into_iter().map(|e| (e.name, e.size)).collect();
        names.sort();
        assert_eq!(names, [("A.DAT".to_string(), 7), ("B.DAT".to_string(), 4)]);
        // no such folder, no such drive
        assert!(v.writable("C:\\SR\\NONE\\A.DAT", false).is_err() && v.lookup("D:\\A.DAT").is_none() && v.list("D:\\").is_empty());
        fs::remove_dir_all(&base).unwrap();
    }
}
