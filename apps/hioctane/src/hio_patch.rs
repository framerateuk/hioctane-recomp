//! Bullfrog's revision of Hi-Octane (the "Revised Edition", `hioctanepatch.zip`, README.TXT of 25 Oct 1995),
//! put in place for the player. The runtime runs the revision's program only (its profile is that program's), and
//! the CD carries the first one (10 Jun 1995). The patch is Bullfrog's, so it is not shipped here: given its zip
//! (or its files unzipped in a folder) beside the program or in `HIOCTANE\`, its files are copied into the game
//! where its INSTALL.EXE puts them (README.TXT's list), once. The files they replace are kept in
//! `HIOCTANE\PRE-REVISION\`, in the same folders.

use sr_runtime::log::{self, Level};
use std::io::Read;
use std::path::{Path, PathBuf};

/// SHA-256 of the revision's HIOCTANE.EXE (736,605 bytes, 23 Oct 1995): the runtime's Hi-Octane profile.
const REVISED: &str = "caf73b8023b677b1f89103a907e8386c459ee4d83899ef8d1bec040066a1ce5c";

/// Where INSTALL.EXE puts a file of the patch (README.TXT, item 2); None: not copied (INSTALL.EXE, README.TXT,
/// DOS4GW.EXE, HIOSETUP.EXE).
fn folder_of(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_uppercase();
    let one_of = |prefix: &str, ends: &[&str]| ends.iter().any(|e| n == format!("{prefix}{e}"));
    if n == "HIOCTANE.EXE" {
        Some("EXEC")
    } else if one_of("LEVEL0-", &["1.DAT", "2.DAT", "3.DAT", "4.DAT", "5.DAT", "6.DAT", "7.DAT", "8.DAT", "9.DAT"]) {
        Some("MAPS")
    } else if one_of("PANEL9-", &["0.DAT", "1.DAT", "0.TAB", "1.TAB"])
        || one_of("TABLE0-", &["7.DAT", "8.DAT"])
        || one_of("TEXTU0-", &["0.DAT", "1.DAT", "2.DAT", "3.DAT", "4.DAT", "5.DAT", "6.DAT", "7.DAT", "8.DAT"])
        || one_of("TRACK0-", &["0.DAT", "1.DAT", "0.TAB", "1.TAB"])
    {
        Some("DATA")
    } else if one_of("TRACK0-", &["6.DAT", "7.DAT", "8.DAT"]) {
        Some("OBJECTS\\DATA")
    } else {
        None
    }
}

fn sha_hex(data: &[u8]) -> String {
    sr_disc::sha256::sha256(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// The patch's files by name (upper case), read from a zip or a folder holding the revision's HIOCTANE.EXE.
fn read_patch(p: &Path) -> Option<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    if p.is_dir() {
        for e in std::fs::read_dir(p).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_uppercase();
            if folder_of(&name).is_some() && e.path().is_file() {
                files.push((name, std::fs::read(e.path()).ok()?));
            }
        }
    } else {
        let mut z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).ok()?;
            // (a file in a folder of the zip too, e.g. hio_rev\)
            let name = f.name().rsplit(['/', '\\']).next().unwrap_or("").to_ascii_uppercase();
            if f.is_file() && folder_of(&name).is_some() {
                let mut data = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut data).ok()?;
                files.push((name, data));
            }
        }
    }
    let exe = files.iter().find(|f| f.0 == "HIOCTANE.EXE")?;
    (sha_hex(&exe.1) == REVISED).then_some(files)
}

/// Zips and folders that may hold the patch: in `dirs`, any zip, and any folder not the game's own.
fn candidates(dirs: &[&Path], game: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let zip = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip"));
            let own = ["EXEC", "MAPS", "DATA", "OBJECTS", "SOUND", "PRE-REVISION", "logs", "data"]
                .iter()
                .any(|n| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n)));
            if (zip && p.is_file()) || (p.is_dir() && p != game && !own) {
                out.push(p);
            }
        }
    }
    out
}

/// Bring the game in `game` (its program `exe`, relative) to the revision if it is not: from a patch beside the
/// program (`exe_dir`) or in the game folder. Ok(()) also when there is no patch (the runtime then says what the
/// game needs); Err: a patch found but not put in place.
pub fn apply(game: &Path, exe: &str, exe_dir: &Path) -> Result<(), String> {
    let path = game.join(exe.replace('\\', "/"));
    let current = std::fs::read(&path).map(|d| sha_hex(&d)).unwrap_or_default();
    if current == REVISED {
        return Ok(());
    }
    let Some((from, files)) = candidates(&[exe_dir, game], game).into_iter().find_map(|c| read_patch(&c).map(|f| (c, f))) else {
        log::write(Level::Warn, format_args!("Hi-Octane: {exe} is not the Revised Edition's and no patch was found (hioctanepatch.zip)"));
        return Ok(());
    };
    log::write(Level::Info, format_args!("Hi-Octane: the Revised Edition's patch from {} ({} files)", from.display(), files.len()));
    let keep = game.join("PRE-REVISION");
    for (name, data) in &files {
        let dir = game.join(folder_of(name).unwrap().replace('\\', "/"));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let to = dir.join(name);
        if to.is_file() {
            // the replaced file kept (once), then made writable (files copied from a CD are read-only)
            let kept = keep.join(folder_of(name).unwrap().replace('\\', "/")).join(name);
            if !kept.exists() {
                std::fs::create_dir_all(kept.parent().unwrap()).map_err(|e| format!("{}: {e}", keep.display()))?;
                std::fs::copy(&to, &kept).map_err(|e| format!("{}: {e}", kept.display()))?;
            }
            if let Ok(meta) = std::fs::metadata(&to) {
                let mut perm = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perm.set_readonly(false);
                let _ = std::fs::set_permissions(&to, perm);
            }
        }
        std::fs::write(&to, data).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    // the program where the runtime looks first, if the game has one there
    if !exe.eq_ignore_ascii_case("EXEC\\HIOCTANE.EXE") {
        let exe_data = &files.iter().find(|f| f.0 == "HIOCTANE.EXE").unwrap().1;
        if let Ok(meta) = std::fs::metadata(&path) {
            let mut perm = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(&path, perm);
        }
        std::fs::write(&path, exe_data).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    log::write(Level::Info, format_args!("Hi-Octane: the Revised Edition is in place (replaced files kept in {})", keep.display()));
    Ok(())
}

/// A CD image of Hi-Octane (`.cue` with its `.bin`, `.iso`, `.mds`) in `HIOCTANE\` beside the program, or beside the
/// program itself, unpacked into `HIOCTANE\` when that folder does not hold the game's files yet: the player may
/// have the CD as an image rather than as copied files. Ok(true): unpacked; Ok(false): no image of Hi-Octane found.
pub fn unpack_cd(exe_dir: &Path) -> Result<bool, String> {
    let game = exe_dir.join("HIOCTANE");
    let mut images = Vec::new();
    for d in [&game, &exe_dir.to_path_buf()] {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        let mut found: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|x| x.to_str()).is_some_and(|x| ["cue", "iso", "mds"].contains(&x.to_ascii_lowercase().as_str())))
            .collect();
        // a cue sheet before an .iso of the same disc
        found.sort_by_key(|p| !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cue")));
        images.extend(found);
    }
    for image in images {
        let disc = match sr_disc::Disc::open(&image) {
            Ok(d) => d,
            Err(e) => {
                log::write(Level::Warn, format_args!("Hi-Octane: {}: {e}", image.display()));
                continue;
            }
        };
        for n in disc.notes() {
            log::write(Level::Warn, format_args!("Hi-Octane: {}: {n}", image.display()));
        }
        let Ok(fs) = disc.filesystem() else { continue };
        // Hi-Octane's CD: MAPS\, DATA\TMAPS.DAT and EXEC\HIOCTANE.EXE
        let ok = ["MAPS", "DATA\\TMAPS.DAT", "EXEC\\HIOCTANE.EXE"].iter().all(|p| matches!(fs.lookup(p), Ok(Some(_))));
        if !ok {
            log::write(Level::Info, format_args!("Hi-Octane: {} is not Hi-Octane's CD", image.display()));
            continue;
        }
        log::write(Level::Info, format_args!("Hi-Octane: unpacking the CD image {} into {}", image.display(), game.display()));
        let mut entries = Vec::new();
        fs.walk(|path, e| entries.push((path.to_string(), e.clone()))).map_err(|e| format!("{}: {e}", image.display()))?;
        let mut count = 0;
        for (path, e) in entries {
            let to = game.join(path.replace('\\', "/"));
            if e.is_dir {
                std::fs::create_dir_all(&to).map_err(|err| format!("{}: {err}", to.display()))?;
            } else if !to.exists() {
                let data = fs.read_file(&e).map_err(|err| format!("{}: {path}: {err}", image.display()))?;
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
                }
                std::fs::write(&to, data).map_err(|err| format!("{}: {err}", to.display()))?;
                count += 1;
            }
        }
        log::write(Level::Info, format_args!("Hi-Octane: {count} files unpacked from the CD image"));
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    /// The install from a player's own files: `HIO_INSTALL` = a folder with a CD image and `hioctanepatch.zip`
    /// (`--ignored`). Leaves the installed game there.
    #[test]
    #[ignore]
    fn installs_from_a_cd_image() {
        let dir = std::path::PathBuf::from(std::env::var("HIO_INSTALL").expect("HIO_INSTALL"));
        let game = dir.join("HIOCTANE");
        assert!(super::unpack_cd(&dir).unwrap(), "no image of Hi-Octane's CD");
        super::apply(&game, "EXEC\\HIOCTANE.EXE", &dir).unwrap();
        assert!(game.join("PRE-REVISION").is_dir() && game.join("EXEC").join("HIOCTANE.EXE").is_file());
    }
}
