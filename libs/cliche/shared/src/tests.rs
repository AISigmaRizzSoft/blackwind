// SPDX-License-Identifier: MIT
use super::*;
use std::fs::{create_dir_all, read, write};
use std::io::Write;
use std::process::Command;

/// A folder that is gone afterwards
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let dir = fresh(&std::env::temp_dir(), "bw-cliche-");
        let _ = std::fs::remove_dir_all(&dir);
        create_dir_all(dir.join("root")).unwrap();
        Dir(dir)
    }

    fn root(&self) -> PathBuf {
        self.0.join("root")
    }

    /// Make files in `from`, and return that folder.
    fn with(&self, from: &str, files: &[(&str, &str)]) -> PathBuf {
        let from = self.0.join(from);
        let _ = std::fs::remove_dir_all(&from);
        create_dir_all(&from).unwrap();
        for (path, text) in files {
            let path = from.join(path);
            create_dir_all(path.parent().unwrap()).unwrap();
            write(path, text).unwrap();
        }
        from
    }

    fn check(&self, from: &Path) -> Result<Checked> {
        check_in(&self.root(), from)
    }

    fn install(&self, from: &Path) {
        let c = self.check(from).unwrap();
        install_in(&self.root(), Path::new(&c.place), &[]).unwrap();
    }

    fn why_not(&self, from: &Path) -> String {
        let count = || std::fs::read_dir(self.root()).unwrap().count();
        let before = count();
        let why = self.check(from).expect_err("it should be refused").to_string();
        assert_eq!(count(), before, "something stays behind");
        why
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn manifest(id: &str, kind: &str, more: &str) -> String {
    format!("theme_format: 0\ntheme_kind: {kind}\ntheme_name: Test\ntheme_id: {id}\n{more}")
}

fn walls(id: &str) -> String {
    manifest(id, WALLPAPERS, "theme_author: Me\nwallpapers: [{id: hills, name: Hills, images: [a.png, tall/a.png]}]")
}

const GLOBAL_ID: &str = "org.example.night";
const PART: &str = "org.example.night.walls";

fn global(dir: &Dir, more: &str) -> PathBuf {
    let more = format!("theme_thumbnail: ./small.png\ntheme_suggested_accent: '#FF5c8A'\n{more}");
    dir.with(
        "night",
        &[
            ("manifest.yml", &manifest(GLOBAL_ID, GLOBAL, &more)),
            ("small.png", "x"),
            (&format!("{PART}/manifest.yml"), &walls(PART)),
            (&format!("{PART}/a.png"), "x"),
            (&format!("{PART}/tall/a.png"), "x"),
        ],
    )
}

fn run(program: &str, args: &[&str], at: &Path) {
    assert!(Command::new(program).args(args).current_dir(at).status().unwrap().success(), "{program} {args:?}");
}

#[test]
fn rules_of_the_manifest() {
    let dir = Dir::new();
    let ok = "org.example.a";
    for (text, why) in [
        ("theme_format: 1".into(), "version 1 of the format"),
        ("theme_format: '0'".into(), "whole number"),
        ("theme_kind: cliche.global".into(), "theme_format is missing"),
        ("theme_format: 0\ntheme_kind: cliche.global".into(), "theme_name is missing"),
        (manifest(ok, "other.kind", ""), "doesn't know its kind, other.kind"),
        (manifest(ok, "other.kind", "theme_intended_product: Other Desktop"), "It is for Other Desktop"),
        (manifest("Example", GLOBAL, ""), "theme_id can only have"),
        (manifest(ok, GLOBAL, "theme_version: 1.10"), "theme_version has to be text, so it needs quotes"),
        (manifest(ok, GLOBAL, "theme_author: [a]"), "theme_author has to be text"),
        (manifest(ok, GLOBAL, &format!("theme_author: {}", "é".repeat(129))), "longer than 128"),
        (manifest(ok, GLOBAL, "theme_thumbnail: ../a.png"), "leads out of the theme"),
        (manifest(ok, GLOBAL, "theme_thumbnail: /etc/passwd"), "leads out of the theme"),
        (manifest(ok, GLOBAL, "theme_suggested_accent: red"), "like #8b6cff"),
        (manifest(ok, WALLPAPERS, ""), "no list of wallpapers"),
        (manifest(ok, WALLPAPERS, "wallpapers: [{id: a, name: A, images: [b.png]}]"), "wallpaper 1: b.png is missing"),
        (manifest(ok, WALLPAPERS, "wallpapers: [{id: a, name: A, images: [../b.png]}]"), "leads out"),
        (manifest(ok, WALLPAPERS, "wallpapers: [{id: a/b, name: A, images: [b.png]}]"), "wallpaper 1: id can only"),
    ] {
        let said = dir.why_not(&dir.with("a", &[("manifest.yml", &text)]));
        assert!(said.contains(why), "{text}\n{said}");
    }
    assert!(dir.why_not(&dir.with("a", &[("a.txt", "")])).contains("there is no manifest.yml"));
    let large = format!("# {}\n{}", "x".repeat(1 << 20), manifest(ok, GLOBAL, ""));
    assert!(dir.why_not(&dir.with("a", &[("manifest.yml", &large)])).contains("larger than 1 MiB"));

    // What is missing has a value, and what is unknown a warning.
    let text = manifest(ok, GLOBAL, "theme_thumbnail: gone.png\ntheme_colour: red");
    let new = dir.check(&dir.with("a", &[("manifest.yml", &text)])).unwrap().new;
    assert_eq!((&*new.theme.author, &*new.theme.license), ("Unknown", "All Rights Reserved"));
    assert_eq!(new.theme.warnings, ["The file of theme_thumbnail is missing", "Unknown field: theme_colour"]);
    assert_eq!(new.theme.thumbnail, "");
}

#[test]
fn global_themes() {
    let dir = Dir::new();
    let new = dir.check(&global(&dir, "")).unwrap().new;
    assert_eq!(new.theme.accent, "#ff5c8a");
    assert!(new.theme.thumbnail.ends_with("/small.png"));
    assert_eq!((new.parts.len(), &*new.parts[0].id, &*new.parts[0].problem), (1, PART, ""));

    // Problems of parts are theirs alone.
    let from = global(&dir, "");
    for (name, text) in [
        ("org.example.night.in", manifest("org.example.night.in", GLOBAL, "")),
        ("org.example.night.wrong", manifest("org.example.night.other", WALLPAPERS, "")),
        ("org.example.night.kind", manifest("org.example.night.kind", "other.kind", "")),
        ("empty", String::new()),
    ] {
        create_dir_all(from.join(name)).unwrap();
        write(from.join(name).join("manifest.yml"), text).unwrap();
    }
    let c = dir.check(&from).unwrap();
    let problems: Vec<_> = c.new.parts.iter().map(|p| (&*p.id, &*p.problem)).collect();
    assert_eq!(problems.len(), 5);
    assert!(problems[0].0 == "empty" && problems[0].1.contains("no fields"), "{problems:?}");
    assert!(problems[1].1.contains("can't be in another one"), "{problems:?}");
    assert!(problems[2].1.contains("doesn't know its kind"), "{problems:?}");
    assert_eq!(problems[3], (PART, ""));
    assert!(problems[4].1.contains("its folder is called"), "{problems:?}");
    // They are installed too, as another version may know them, but can't be used.
    install_in(&dir.root(), Path::new(&c.place), &[]).unwrap();
    assert_eq!(installed_in(&dir.root())[0].parts.iter().filter(|p| p.problem.is_empty()).count(), 1);
    disable_in(&dir.root(), GLOBAL_ID, "empty", true).unwrap();
    assert!(disable_in(&dir.root(), GLOBAL_ID, "empty", false).is_err());
    assert!(disable_in(&dir.root(), GLOBAL_ID, "none", true).is_err());

    // Only the manifest, the thumbnail and themes, and one of each kind.
    write(global(&dir, "").join("README"), "").unwrap();
    assert!(dir.why_not(&dir.0.join("night")).contains("this one has README"));
    let from = global(&dir, "");
    let second = from.join("org.example.night.more");
    run("cp", &["-r", PART, second.to_str().unwrap()], &from);
    write(second.join("manifest.yml"), walls("org.example.night.more")).unwrap();
    assert!(dir.why_not(&from).contains("more than one theme of the kind blackwind.wallpapers"));
}

#[test]
fn installing_updating_and_removing() {
    let dir = Dir::new();
    let root = dir.root();
    let first = dir.check(&global(&dir, "theme_author: One")).unwrap();
    assert_eq!(first.old, None);
    install_in(&root, Path::new(&first.place), &[]).unwrap();
    // Each only once
    assert!(install_in(&root, Path::new(&first.place), &[]).is_err());
    let all = wallpapers_in(&root);
    assert_eq!(all.len(), 1);
    assert_eq!((&*all[0].reference, &*all[0].author), ("org.example.night/org.example.night.walls/hills", "Me"));
    assert!(all[0].images.len() == 2 && all[0].images.iter().all(|i| Path::new(i).is_file()));
    assert_eq!(wallpaper_in(&root, &all[0].reference).unwrap(), all[0]);
    assert!(wallpaper_in(&root, "org.example.night/hills").is_err() && wallpaper_in(&root, "../x").is_err());

    // The same theme on its own is another one, and the pack only has its own.
    let alone = dir.with("alone", &[("manifest.yml", &walls(PART)), ("a.png", "new"), ("tall/a.png", "x")]);
    dir.install(&alone);
    assert_eq!(wallpapers_in(&root).len(), 2);
    let own = wallpaper_in(&root, "org.example.night.walls/hills").unwrap();
    assert_eq!(read(&own.images[0]).unwrap(), b"new");
    assert_eq!(read(&wallpaper_in(&root, &all[0].reference).unwrap().images[0]).unwrap(), b"x");

    // An update with a part disabled
    let second = dir.check(&global(&dir, "theme_author: Two")).unwrap();
    assert_eq!(second.old.as_ref().unwrap().theme.author, "One");
    install_in(&root, Path::new(&second.place), &[PART.into()]).unwrap();
    let now = installed_in(&root).into_iter().find(|p| p.theme.id == GLOBAL_ID).unwrap();
    assert!(now.theme.author == "Two" && now.parts.len() == 1 && now.parts[0].disabled);
    assert!(wallpaper_in(&root, &all[0].reference).is_err());
    assert_eq!(wallpapers_in(&root).len(), 1);
    // And enabled again
    disable_in(&root, GLOBAL_ID, PART, false).unwrap();
    assert_eq!(wallpaper_in(&root, &all[0].reference).unwrap(), all[0]);
    disable_in(&root, GLOBAL_ID, PART, true).unwrap();

    for id in ["", ".", "..", "../night", ".new-1-1", "org.example.none"] {
        assert!(remove_in(&root, id).is_err(), "{id}");
    }
    assert!(dir.0.join("night").is_dir());
    remove_in(&root, GLOBAL_ID).unwrap();
    remove_in(&root, PART).unwrap();
    // Nor does it matter to the next one with this id.
    assert_eq!((names(&root).len(), disabled(&root).len()), (0, 0));

    // Nothing else can be installed or thrown away.
    for place in [&dir.0, &root, &dir.0.join("night"), &root.join(".new-1/../../night")] {
        assert!(!waits(&root, place), "{place:?}");
    }
    // One that was put there by hand has to have the right name.
    run("cp", &["-r", dir.0.join("alone").to_str().unwrap(), "root/org.example.b"], &dir.0);
    let broken = &installed_in(&root)[0].theme;
    assert!(broken.id == "org.example.b" && broken.problem.contains("but its theme_id is"), "{broken:?}");
}

#[test]
fn archives_that_others_make() {
    let dir = Dir::new();
    global(&dir, "");
    let python = "import zipfile, os
z = zipfile.ZipFile('../b.zip', 'w', zipfile.ZIP_DEFLATED)
for at, _, files in os.walk('.'):
    for f in files: z.write(os.path.join(at, f))";
    run("python3", &["-c", python], &dir.0.join("night"));
    for (file, args) in [
        ("a.tar", vec!["-cf", "a.tar", "-C", "night", "."]),
        ("b.tar", vec!["--format=pax", "-cf", "b.tar", "night"]),
        ("c.tar", vec!["--format=ustar", "-cf", "c.tar", "night"]),
        ("d.tgz", vec!["-czf", "d.tgz", "night"]),
    ] {
        run("tar", &args, &dir.0);
        let c = dir.check(&dir.0.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!((c.new.parts.len(), &*c.new.parts[0].problem), (1, ""), "{file}");
        // The folder around it goes away.
        install_in(&dir.root(), Path::new(&c.place), &[]).unwrap();
        assert!(dir.root().join(GLOBAL_ID).join(PART).join("tall/a.png").is_file(), "{file}");
    }
    let c = dir.check(&dir.0.join("b.zip")).unwrap();
    assert!(c.new.parts.len() == 1 && c.old.is_some());
}

#[test]
fn hostile_sources() {
    let dir = Dir::new();
    let at = |name: &str| dir.0.join(name);
    let tar = |name: &str, entries: &[(&str, tar::EntryType, &str)]| {
        let mut b = tar::Builder::new(std::fs::File::create(at(name)).unwrap());
        for (path, kind, text) in entries {
            let mut h = tar::Header::new_ustar();
            h.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
            h.set_entry_type(*kind);
            h.set_size(text.len() as u64);
            h.set_mode(0o777);
            h.set_cksum();
            b.append(&h, text.as_bytes()).unwrap();
        }
        b.finish().unwrap();
        at(name)
    };
    let good = manifest("org.example.a", GLOBAL, "");
    let regular = tar::EntryType::Regular;
    for (entries, why) in [
        (vec![("../../evil", regular, "x")], "leads out of the theme"),
        (vec![("a/../../evil", regular, "x")], "leads out of the theme"),
        (vec![("/tmp/evil", regular, "x")], "leads out of the theme"),
        (vec![("link", tar::EntryType::Symlink, "")], "neither a regular file"),
        (vec![("pipe", tar::EntryType::Fifo, "")], "neither a regular file"),
        (vec![("hard", tar::EntryType::Link, "")], "neither a regular file"),
        (vec![("manifest.yml", regular, &good), ("manifest.yml", regular, "x")], "twice"),
        (vec![("a/manifest.yml", regular, &good), ("b", regular, "")], "there is no manifest.yml"),
    ] {
        let said = dir.why_not(&tar("a.tar", &entries));
        assert!(said.contains(why), "{entries:?}\n{said}");
    }
    assert!(!at("evil").exists() && !at("root/evil").exists() && !Path::new("/tmp/evil").exists());

    // Harmless if nobody is supposed to run it
    dir.install(&tar("b.tar", &[("manifest.yml", regular, &good)]));
    use std::os::unix::fs::PermissionsExt;
    let mode = at("root/org.example.a/manifest.yml").metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0);

    let mut many = tar::Builder::new(std::fs::File::create(at("many.tar")).unwrap());
    // Every level of folders counts.
    for i in 0..3000 {
        let mut h = tar::Header::new_ustar();
        h.set_size(0);
        many.append_data(&mut h, format!("{i}/a/b/c"), std::io::empty()).unwrap();
    }
    many.finish().unwrap();
    assert!(dir.why_not(&at("many.tar")).contains("more than 10 000 files"));

    let python = "import zipfile
z = zipfile.ZipFile('up.zip', 'w'); z.writestr('../evil', 'x')
z = zipfile.ZipFile('lzma.zip', 'w', zipfile.ZIP_LZMA); z.writestr('manifest.yml', 'x' * 99)
z = zipfile.ZipFile('link.zip', 'w'); i = zipfile.ZipInfo('link'); i.create_system = 3
i.external_attr = 0o120777 << 16; z.writestr(i, '/etc/passwd')";
    run("python3", &["-c", python], &dir.0);
    for (file, why) in [
        ("up.zip", "leads out of the theme"),
        ("lzma.zip", "something other than Deflate"),
        ("link.zip", "neither a regular file"),
    ] {
        let said = dir.why_not(&at(file));
        assert!(said.contains(why), "{file}: {said}");
    }

    write(at("text"), "hello").unwrap();
    assert!(dir.why_not(&at("text")).contains("isn't a ZIP or TAR"));
    assert!(dir.why_not(Path::new("/dev/zero")).contains("neither a file nor a folder"));
    let from = dir.with("linked", &[("manifest.yml", &good)]);
    std::os::unix::fs::symlink("/etc", from.join("org.example.b")).unwrap();
    assert!(dir.why_not(&from).contains("neither a regular file"));
}

/// A small file that says it has far more than is allowed. This writes 1 GiB, so it is only run by hand.
#[test]
#[ignore]
fn bombs() {
    let dir = Dir::new();
    let file = std::fs::File::create(dir.0.join("bomb.tgz")).unwrap();
    let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    let mut h = tar::Header::new_ustar();
    h.set_path("a").unwrap();
    h.set_size(3 << 30);
    h.set_cksum();
    gz.write_all(h.as_bytes()).unwrap();
    let zeros = vec![0; 1 << 20];
    (0..3 << 10).for_each(|_| gz.write_all(&zeros).unwrap());
    gz.finish().unwrap();
    assert!(dir.why_not(&dir.0.join("bomb.tgz")).contains("larger than 1 GiB"));
}
