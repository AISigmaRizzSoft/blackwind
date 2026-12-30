// SPDX-License-Identifier: MIT
//! Runs scripted scenarios against a real session.
//!
//!     bwtest [--update] SCENARIO.yaml...
//!
//! Each scenario starts its own systemb and drives it over the debug channel.
//! A step that waits for something retries until it is true or the time is up.
//! `--update` saves the current screens as the expected ones.
use bwbus::{map, Bus, Value};
use bwos::{Access, Channel, Process, SharedMemory, Wait};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use yaml_rust2::{Yaml, YamlLoader};

const TIME_LIMIT: Duration = Duration::from_secs(10);

type Res<T> = Result<T, String>;

struct Image {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
}

impl Image {
    fn read(path: &Path) -> Res<Image> {
        let fail = |e: String| format!("{}: {e}", path.display());
        let file = std::io::BufReader::new(File::open(path).map_err(|e| fail(e.to_string()))?);
        let mut reader = png::Decoder::new(file).read_info().map_err(|e| fail(e.to_string()))?;
        let mut rgb = vec![0; reader.output_buffer_size().ok_or("image too large")?];
        let info = reader.next_frame(&mut rgb).map_err(|e| fail(e.to_string()))?;
        if info.color_type != png::ColorType::Rgb || info.bit_depth != png::BitDepth::Eight {
            return Err(fail("expected 8-bit RGB".into()));
        }
        Ok(Image { w: info.width, h: info.height, rgb })
    }

    fn write(&self, path: &Path) -> Res<()> {
        let mut e = png::Encoder::new(File::create(path).map_err(|e| e.to_string())?, self.w, self.h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().and_then(|mut w| w.write_image_data(&self.rgb)).map_err(|e| e.to_string())
    }

    fn difference(&self, other: &Image) -> Option<String> {
        if (self.w, self.h) != (other.w, other.h) {
            return Some(format!("size is {}x{}, expected {}x{}", self.w, self.h, other.w, other.h));
        }
        let n = self.rgb.chunks(3).zip(other.rgb.chunks(3)).filter(|(a, b)| a != b).count();
        (n > 0).then(|| format!("{n} pixels differ"))
    }
}

struct Session {
    bus: Bus,
    systemb: Process,
    runtime: PathBuf,
    file: PathBuf,
    log: File,
}

impl Session {
    fn start(file: &Path, log: File) -> Res<Session> {
        let runtime = Session::folder()?;
        let (bus, systemb) = Session::run(file, &runtime, &log)?;
        Ok(Session { bus, systemb, runtime, file: file.into(), log })
    }

    fn folder() -> Res<PathBuf> {
        // A private place for sockets, so that sessions can run side by side.
        let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos();
        let runtime = std::env::temp_dir().join(format!("bwtest-{}-{since}", std::process::id()));
        bwos::unix::private_dir(&runtime).map_err(|e| e.to_string())?;
        Ok(runtime)
    }

    fn run(file: &Path, runtime: &Path, log: &File) -> Res<(Bus, Process)> {
        let systemb = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("systemb");
        let (ours, theirs) = Channel::pair().map_err(|e| e.to_string())?;
        let args = [file.display().to_string(), "--debug-channel".into()];
        // Settings must not come from or end up in the user's own.
        let (dir, config) = (runtime.to_string_lossy(), runtime.join("config").to_string_lossy().into_owned());
        let state = runtime.join("state").to_string_lossy().into_owned();
        let data = runtime.join("data").to_string_lossy().into_owned();
        let env = [
            ("XDG_RUNTIME_DIR", &*dir),
            ("XDG_CONFIG_HOME", &config),
            ("XDG_STATE_HOME", &state),
            ("XDG_DATA_HOME", &data),
        ];
        let systemb = Process::spawn(&systemb, &args, &env, theirs, Some(log.try_clone().map_err(|e| e.to_string())?))
            .map_err(|e| format!("{}: {e}", systemb.display()))?;
        Ok((Bus::new(ours), systemb))
    }

    /// The session has ended. Start the same one again.
    fn again(&mut self, code: i64) -> Res<()> {
        bwos::wait(&[Wait::read(&self.systemb)], Some(TIME_LIMIT)).map_err(|e| e.to_string())?;
        match self.systemb.exit_code().map_err(|e| e.to_string())? {
            Some(c) if c as i64 == code => {}
            Some(c) => return Err(format!("systemb exited with {c}")),
            None => return Err("the session goes on".into()),
        }
        (self.bus, self.systemb) = Session::run(&self.file, &self.runtime, &self.log)?;
        Ok(())
    }

    fn compositor(&mut self, member: &str, body: Value) -> Res<Value> {
        self.bus.call("compositor", member, body, &[]).map(|r| r.0).map_err(|e| format!("{member}: {e}"))
    }

    fn screenshot(&mut self, pointer: bool) -> Res<Image> {
        let (size, mut handles) = self
            .bus
            .call("compositor", "screenshot", map([("pointer", pointer.into())]), &[])
            .map_err(|e| format!("screenshot: {e}"))?;
        let side = |k| size.get(k).and_then(Value::int).ok_or("screenshot: no size");
        let (w, h) = (side("width")? as u32, side("height")? as u32);
        let memory = SharedMemory::open(handles.pop().ok_or("screenshot: no image")?, Access::ReadOnly)
            .map_err(|e| e.to_string())?;
        let mut pixels = vec![0; (w * h) as usize];
        memory.copy_out(0, &mut pixels);
        let rgb = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        Ok(Image { w, h, rgb })
    }

    fn windows(&mut self) -> Res<Vec<Value>> {
        Ok(self.compositor("windows", map([]))?.list().unwrap_or_default().to_vec())
    }

    /// End the session and check that everything shut down.
    fn finish(self) -> Res<()> {
        let Session { bus, mut systemb, runtime, .. } = self;
        drop(bus);
        bwos::wait(&[Wait::read(&systemb)], Some(TIME_LIMIT)).map_err(|e| e.to_string())?;
        match systemb.exit_code().map_err(|e| e.to_string())? {
            // We made this folder, and only for the sockets.
            Some(0) => std::fs::remove_dir_all(&runtime).map_err(|e| format!("{}: {e}", runtime.display())),
            Some(c) => Err(format!("systemb exited with {c}")),
            None => Err("systemb did not exit".into()),
        }
    }
}

/// Retry until `check` returns no complaint. Returns the last complaint.
/// The same for the bus.
fn value(y: &Yaml) -> Result<Value, String> {
    Ok(match y {
        Yaml::String(s) => s.as_str().into(),
        Yaml::Integer(i) => (*i).into(),
        Yaml::Boolean(b) => (*b).into(),
        Yaml::Array(all) => Value::List(all.iter().map(value).collect::<Result<_, _>>()?),
        Yaml::Hash(all) => {
            let one = |(k, v): (&Yaml, &Yaml)| Ok((k.as_str().ok_or("names must be text")?.into(), value(v)?));
            Value::Map(all.iter().map(one).collect::<Result<_, String>>()?)
        }
        _ => return Err("only text, whole numbers, true, false, lists and maps can be sent".into()),
    })
}

fn eventually(mut check: impl FnMut() -> Res<Option<String>>) -> Res<()> {
    let deadline = Instant::now() + TIME_LIMIT;
    loop {
        // Early on, calls fail because the compositor isn't up yet.
        let complaint = match check() {
            Ok(None) => return Ok(()),
            Ok(Some(c)) | Err(c) => c,
        };
        if Instant::now() > deadline {
            return Err(complaint);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn text<'a>(y: &'a Yaml, key: &str) -> Res<&'a str> {
    y[key].as_str().ok_or(format!("{key} must be text"))
}

fn step(s: &mut Session, name: &str, arg: &Yaml, dir: &Path, stem: &str, update: bool) -> Res<()> {
    let one = || arg.as_str().ok_or(format!("{name} needs text"));
    let point = |y: &Yaml| match (y[0].as_i64(), y[1].as_i64()) {
        (Some(x), Some(y)) => Ok(map([("x", x.into()), ("y", y.into())])),
        _ => Err(format!("{name} needs [x, y]")),
    };
    let find = |s: &mut Session, title: &str| -> Res<Option<Value>> {
        Ok(s.windows()?.into_iter().find(|w| w.get("title").and_then(Value::str) == Some(title)))
    };
    match name {
        "wait-window" => {
            let title = one()?;
            eventually(|| Ok(find(s, title)?.is_none().then(|| format!("no window titled {title}"))))
        }
        "pause" => {
            // In ms, for real apps that don't show when they are ready.
            let ms = arg.as_i64().and_then(|ms| ms.try_into().ok()).ok_or("pause needs a number")?;
            std::thread::sleep(Duration::from_millis(ms));
            Ok(())
        }
        "hover-until" => {
            // e.g. {at: [100, 100], window: Dropped}. No hand holds a pointer
            // quite still, and some apps rely on that.
            let (title, at) = (text(arg, "window")?, &arg["at"]);
            let mut step = 0;
            eventually(|| {
                step ^= 1;
                let x = at[0].as_i64().map_or(Yaml::BadValue, |x| Yaml::Integer(x + step));
                s.compositor("pointer", point(&Yaml::Array(vec![x, at[1].clone()]))?)?;
                Ok(find(s, title)?.is_none().then(|| format!("no window titled {title}")))
            })
        }
        "wait-place" => {
            // e.g. {window: Hello, at: [0, 0], size: [800, 560]}. A panel can hide
            // that a window goes on behind it.
            let title = text(arg, "window")?;
            let want = ["at", "size"].map(|k| [0, 1].map(|i| arg[k][i].as_i64()));
            eventually(|| {
                let w = find(s, title)?.ok_or(format!("no window titled {title}"))?;
                let is = [["x", "y"], ["width", "height"]].map(|p| p.map(|k| w.get(k).and_then(Value::int)));
                Ok((is != want).then(|| format!("{title} is at {is:?}")))
            })
        }
        "wait-no-window" => {
            let title = one()?;
            eventually(|| Ok(find(s, title)?.map(|_| format!("{title} is still open"))))
        }
        "wait-focus" | "wait-drag" => {
            let title = one()?;
            eventually(|| {
                let focused = find(s, title)?
                    .and_then(|w| w.get(if name == "wait-focus" { "focused" } else { "dragged" })?.bool());
                Ok((focused != Some(true))
                    .then(|| format!("{title} is not {}", if name == "wait-focus" { "focused" } else { "dragged" })))
            })
        }
        "wait-program" => {
            // e.g. {name: rogue, state: exited, code: 0}
            let (program, state) = (text(arg, "name")?, text(arg, "state")?);
            let (code, starts) = (arg["code"].as_i64(), arg["starts"].as_i64());
            eventually(|| {
                let (all, _) = s.bus.call("systemb", "programs", map([]), &[]).map_err(|e| e.to_string())?;
                let p = all.get(program).ok_or(format!("no program {program}"))?;
                let int = |k| p.get(k).and_then(Value::int);
                let good = p.get("state").and_then(Value::str) == Some(state)
                    && (code.is_none() || int("code") == code)
                    && (starts.is_none() || int("starts") == starts);
                Ok((!good).then(|| format!("{program} is {p:?}")))
            })
        }
        "wait-line" => {
            // For programs that write down what they see, e.g. {file: target/said, line: hello}
            let (file, line) = (text(arg, "file")?, text(arg, "line")?);
            eventually(|| {
                let all = std::fs::read(file).unwrap_or_default();
                let found = String::from_utf8_lossy(&all).lines().any(|l| l == line);
                Ok((!found).then(|| format!("{file} has no line {line:?}")))
            })
        }
        // After a session that has ended with this code, 0 if the user has logged out: a
        // second one with the same settings.
        "log-in-again" => s.again(arg.as_i64().ok_or("log-in-again needs a number")?),
        "move" => s.compositor("pointer", point(arg)?).map(drop),
        "shake" => {
            // e.g. {at: [100, 100], times: 1000}, as a mouse does that reports often.
            let at = [&arg["at"][0], &arg["at"][1]].map(|v| v.as_i64());
            let [Some(x), Some(y)] = at else { return Err("shake needs a place".into()) };
            let times = arg["times"].as_i64().ok_or("shake needs a number of times")?;
            for i in 0..times {
                s.compositor("pointer", map([("x", (x + i % 2).into()), ("y", y.into())]))?;
            }
            Ok(())
        }
        "press" | "release" | "click" => {
            let button = ["left", "middle", "right"].iter().position(|b| Some(*b) == arg.as_str());
            let button = button.ok_or(format!("{name} needs left, middle or right"))? as i64 + 1;
            for pressed in [true, false] {
                if name == "click" || pressed == (name == "press") {
                    s.compositor("button", map([("button", button.into()), ("pressed", pressed.into())]))?;
                }
            }
            Ok(())
        }
        "key" | "key-down" | "key-up" => {
            let code = arg.as_i64().ok_or(format!("{name} needs an evdev code"))?;
            for pressed in [true, false] {
                if name != "key" && pressed != (name == "key-down") {
                    continue;
                }
                s.compositor("key", map([("code", code.into()), ("pressed", pressed.into())]))?;
            }
            Ok(())
        }
        "scroll" => {
            // Notches; down and right are positive.
            let Value::Map(m) = point(arg)? else { unreachable!() };
            let notches = m.into_iter().map(|(k, v)| (k, (v.int().unwrap_or(0) * 120).into())).collect();
            s.compositor("scroll", Value::Map(notches)).map(drop)
        }
        "call" => {
            // Any method of any program, e.g. {program: shell, member: notify, title: Hi}
            let body = value(arg)?;
            let (program, member) = (text(arg, "program")?, text(arg, "member")?);
            s.bus.call(program, member, body, &[]).map(drop).map_err(|e| format!("{program}: {e}"))
        }
        "refused" => {
            // The same, for what mustn't work, e.g. {program: compositor, member: unlock, because: needs the lock grant}
            let (program, member, why) = (text(arg, "program")?, text(arg, "member")?, text(arg, "because")?);
            match s.bus.call(program, member, value(arg)?, &[]) {
                Err(e) if e.to_string().contains(why) => Ok(()),
                Err(e) => Err(format!("refused for another reason: {e}")),
                Ok(_) => Err(format!("{program} did {member}")),
            }
        }
        "close" => s.compositor("close", map([("title", one()?.into())])).map(drop),
        "expect-screen" | "expect-pointer" => {
            let pointer = name == "expect-pointer";
            let file = format!("{stem}-{}.png", one()?);
            let path = dir.join(&file);
            if update {
                // Nothing to compare with, so give the screen time to settle.
                std::thread::sleep(Duration::from_millis(300));
                return s.screenshot(pointer)?.write(&path);
            }
            let expected = Image::read(&path)?;
            let mut last = None;
            let r = eventually(|| {
                let now = s.screenshot(pointer)?;
                let d = now.difference(&expected);
                last = Some(now);
                Ok(d)
            });
            if let (Err(_), Some(image)) = (&r, last) {
                let out = std::env::temp_dir().join(format!("bwtest-{file}"));
                image.write(&out)?;
                eprintln!("bwtest: actual screen saved to {}", out.display());
            }
            r
        }
        _ => Err(format!("unknown step {name}")),
    }
}

fn load(path: &Path) -> Res<Yaml> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let docs = YamlLoader::load_from_str(&source).map_err(|e| e.to_string())?;
    docs.into_iter().next().ok_or("empty file".into())
}

fn scenario(path: &Path, log: File, update: bool) -> Res<usize> {
    let mut path = path.to_path_buf();
    let mut doc = load(&path)?;
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let session = dir.join(text(&doc, "session")?);
    // Or the name of another scenario, to do the same in another session.
    if let Some(other) = doc["steps"].as_str() {
        path = dir.join(other);
        doc = load(&path)?;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let steps = doc["steps"].as_vec().ok_or("steps is missing")?;
    let mut s = Session::start(&session, log)?;
    let result = steps.iter().enumerate().try_for_each(|(i, y)| {
        let entry = y.as_hash().filter(|h| h.len() == 1).and_then(|h| h.iter().next());
        let (name, arg) = entry.ok_or(format!("step {}: expected one action", i + 1))?;
        let name = name.as_str().unwrap_or_default();
        step(&mut s, name, arg, &dir, &stem, update).map_err(|e| format!("step {} ({name}): {e}", i + 1))
    });
    // Also after a failure, or programs that don't know our bus would stay.
    let end = s.finish();
    result.and(end)?;
    Ok(steps.len())
}

fn main() {
    let (flags, files): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    if files.is_empty() || flags.iter().any(|f| f != "--update") {
        eprintln!("usage: bwtest [--update] SCENARIO.yaml...");
        std::process::exit(2);
    }
    // Scenarios are the same whatever desktop this is started from, and have nothing to do
    // with it. Sessions say themselves what their programs need.
    let outside = ["DISPLAY", "WAYLAND_DISPLAY", "WIN32_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS"];
    let habits = ["XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "QT_QPA_PLATFORMTHEME", "XDG_ACTIVATION_TOKEN"];
    let keys = ["XKB_DEFAULT_LAYOUT", "XKB_DEFAULT_VARIANT", "XKB_DEFAULT_OPTIONS", "XKB_DEFAULT_MODEL"];
    let all = outside.iter().chain(&habits).chain(&keys);
    all.chain(&["KNIGHT_FONTS", "DESKTOP_STARTUP_ID"]).for_each(|name| std::env::remove_var(name));
    let mut failed = 0;
    for f in files.iter().map(PathBuf::from) {
        let start = Instant::now();
        let name = f.file_stem().unwrap_or_default().to_string_lossy();
        let log = std::env::temp_dir().join(format!("bwtest-{name}.log"));
        let result = File::create(&log).map_err(|e| e.to_string()).and_then(|l| scenario(&f, l, !flags.is_empty()));
        match result {
            Ok(n) => println!("ok    {} ({n} steps, {} ms)", f.display(), start.elapsed().as_millis()),
            Err(e) => {
                failed += 1;
                println!("FAIL  {}: {e}", f.display());
                let text = std::fs::read_to_string(&log).unwrap_or_default();
                let lines: Vec<&str> = text.lines().collect();
                println!("      log: {}, last lines:", log.display());
                lines[lines.len().saturating_sub(15)..].iter().for_each(|l| println!("      | {l}"));
            }
        }
    }
    std::process::exit((failed > 0) as i32);
}
