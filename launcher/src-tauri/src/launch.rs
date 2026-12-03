use crate::config::{Config, GAME_EXE};
use crate::{download, engine, game_settings, system};
use regex::Regex;
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const BASE: &[(&str, &str)] = &[
    ("VICTORY_THIN", "1"),
    ("VICTORY_JOIN_PARTS", "8"),
    ("VICTORY_RELAY", "2"),
    ("VICTORY_RELAY_COPY", "1"),
    ("VICTORY_WIDE_BACK", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_CARD_STEPS", "2"),
    // Keep VICTORY_CARD_AWAKE unset: its GPU keep-awake compute heartbeat tested slower in-game.
    ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_INDIRECT_BATCH", "2"),
    ("VICTORY_UPLOAD_AHEAD", "1"),
    ("VICTORY_SHOW_AFTER", "1"),
    ("VICTORY_MAP_THREADS", "1"),
    ("VICTORY_WC_NO_BACK", "1"),
    ("VICTORY_WC_NO_BACK_MIN_KB", "1024"),
    ("VICTORY_SOFT_VIEWS", "copies"),
    ("VICTORY_TEXTURE_POOL", "1"),
    ("VICTORY_RIPE_BLOCKS", "0"),
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_TEXTURE_CATCHUP", "0"),
    ("VICTORY_TEXTURE_STAGE_MS", "16"),
    ("VICTORY_LEVELS_ON_DEMAND", "0"),
    ("VICTORY_PRELUDE_UPLOADS", "1"),
    ("VICTORY_SHOW_NEW_LATER", "1"),
    ("VICTORY_POOL_SMALL", "0"),
    ("VICTORY_TABLED_REREAD", "1"),
    ("VICTORY_QUEUE_HOST_TEXTURES", "0"),
    ("VICTORY_HEAP_SYNC_FIRST", "1"),
    ("VICTORY_SYNC_IN_PLACE", "1"),
    ("VICTORY_SPANS_QUICK", "1"),
    ("VICTORY_SYNC_FINE", "1"),
    ("VICTORY_HEAP_SYNC_AT_SUBMIT", "1"),
    ("VICTORY_AMBIENT_AIR", "1.5"),
    ("VICTORY_AMBIENT_SPECULAR", "1"),
    ("VICTORY_EARLY_DEPTH", "1"),
    ("VICTORY_LEAVE_OUT", "02384a60fda6f2d0,731a39171b568298"),
    ("VICTORY_PIPELINE_BOOK", "1"),
    ("VICTORY_DYNAMIC_WAIT", "1"),
    ("VICTORY_HELPER_PRIORITY", "1"),
    ("VICTORY_TEXSPK_PASS_MS", "8"),
    ("VICTORY_PASSES_HOT", "1"),
    // A small fill of upload memory the title wrote itself, and a small copy at its place into bytes no
    // shader wrote lately, go on without the submitting thread waiting for every flight to land. The
    // first mission on an RTX 2060 SUPER waited 30 to 52 ms a frame there ("title memory read: a fill of
    // upload memory").
    ("VICTORY_FILL_TITLE", "1"),
    ("VICTORY_PLACED_TITLE", "1"),
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: String,
    pub label: String,
    pub detail: String,
    pub current: u64,
    pub total: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: String,
    pub message: String,
}

#[derive(Default)]
pub struct Shared {
    pub child: Mutex<Option<Child>>,
    pub busy: Mutex<bool>,
}

pub fn emit_progress(app: &AppHandle, stage: &str, label: &str, detail: String, current: u64, total: u64) {
    let _ = app.emit(
        "progress",
        Progress { stage: stage.into(), label: label.into(), detail, current, total },
    );
}

pub fn emit_status(app: &AppHandle, state: &str, message: impl Into<String>) {
    let _ = app.emit("status", Status { state: state.into(), message: message.into() });
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

pub fn streamline_dir(cfg: &Config) -> std::path::PathBuf {
    cfg.nvidia_dir()
}

pub fn wants_dlss(cfg: &Config, specs: &system::Specs) -> bool {
    cfg.options.dlss != "off" && specs.gpu.as_ref().is_some_and(|g| g.vendor == "NVIDIA")
}

pub fn environment(cfg: &Config, specs: &system::Specs) -> Vec<(String, String)> {
    let o = &cfg.options;
    let mut env: Vec<(String, String)> = BASE.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let mut set = |k: &str, v: String| env.push((k.to_string(), v));
    set("VICTORY_AMBIENT", format!("{:.2}", o.ambient.clamp(0.0, 2.0)));
    set("VICTORY_WATER_LIGHT", if o.water_light { "1".into() } else { "0".into() });
    if o.watchdog_off {
        set("VICTORY_TITLE_WATCHDOG", "0".into());
    }
    // Leila's mod menu (F4): only when on; off, the engine puts nothing of it in the game.
    if o.mod_menu {
        set("VICTORY_LEILA_MENU", "1".into());
    }
    // The game's own ray tracing: its structure builder runs, and the engine's estimate of the
    // indirect light steps aside by itself. The shader translator does not read this switch, so
    // turning it on or off needs no new preload.
    if o.ray_tracing {
        set("VICTORY_BVH_BUILDER", "1".into());
    }
    // The engine's F1 menu then shows only what works from it (saves, key bindings, the lines
    // that change at once): the rest is set here.
    set("VICTORY_LEILA_LAUNCHER", "1".into());
    if o.fullscreen {
        set("VICTORY_FULLSCREEN", "1".into());
    }
    if o.mouse_keyboard {
        set("VICTORY_MNK", "1".into());
        // Written with the default keys by the engine the first time.
        set("VICTORY_MNK_BINDINGS", cfg.install_dir.join("bindings.ini").to_string_lossy().into_owned());
        set("VICTORY_MOUSE_CAPTURE", "1".into());
    }
    if o.english_keyboard {
        set("VICTORY_IME_ENGLISH", "1".into());
    }
    // Story saves written out as readable JSON as the game loads and writes them.
    set("VICTORY_SAVE_CAPTURE", cfg.install_dir.join("saves-json").to_string_lossy().into_owned());
    if o.console == "series-x" {
        match o.resolution.as_str() {
            "1440" => set("VICTORY_NATIVE_1440P", "1".into()),
            "1080to1440" => set("VICTORY_RENDER_1080P", "1".into()),
            _ => {}
        }
    }
    let sl = streamline_dir(cfg);
    let dlss = wants_dlss(cfg, specs) && download::streamline_ready(&sl);
    if dlss {
        set("VICTORY_DLSS", "1".into());
        set("VICTORY_DLSS_MODE", o.dlss.clone());
        set("VICTORY_STREAMLINE_DIR", sl.to_string_lossy().into_owned());
    }
    let times = o.frame_gen_x.clamp(2, 4).to_string();
    match o.frame_gen.as_str() {
        "dlss" if dlss => {
            set("VICTORY_FRAMEGEN", "1".into());
            set("VICTORY_FRAMEGEN_X", times);
            set("VICTORY_TEXTURE_ROOM_PERCENT", "80".into());
        }
        "fsr" if dlss => {
            set("VICTORY_FSR_FRAMEGEN", "1".into());
            set("VICTORY_FIDELITYFX_DIR", engine::fsr_dir(&cfg.install_dir).to_string_lossy().into_owned());
            set("VICTORY_FRAMEGEN_X", "2".into());
            set("VICTORY_TEXTURE_ROOM_PERCENT", "80".into());
        }
        _ => {}
    }
    let fps = if o.fps_cap == 0 { 1000 } else { o.fps_cap.clamp(20, 240) };
    set("VICTORY_FRAME_INTERVAL_US", (1_000_000 / fps).to_string());
    set("VICTORY_DATA_DIR", cfg.data_dir().to_string_lossy().into_owned());
    set("VICTORY_CACHE_DIR", cfg.cache_dir().to_string_lossy().into_owned());
    set("VICTORY_HOME", cfg.home_dir().to_string_lossy().into_owned());
    env
}

fn command(cfg: &Config, specs: &system::Specs, exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(engine::dir(&cfg.install_dir));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("VICTORY_") {
            cmd.env_remove(k);
        }
    }
    for (k, v) in environment(cfg, specs) {
        cmd.env(k, v);
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn log_file(cfg: &Config, kind: &str) -> Result<(std::path::PathBuf, std::fs::File), String> {
    let dir = cfg.logs_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = dir.join(format!("{kind}-{stamp}.log"));
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    Ok((path, file))
}

fn preload(app: &AppHandle, shared: &Shared, cfg: &Config, specs: &system::Specs, game_dir: &Path) -> Result<(), String> {
    let exe = engine::exe(&cfg.install_dir);
    let (_, mut log) = log_file(cfg, "preload")?;
    // Keep engine diagnostics as well as progress output; shader and pipeline failures
    // are commonly reported on stderr, and discarding it made preload failures opaque.
    let stderr_log = log.try_clone().map_err(|e| format!("could not open preload error log: {e}"))?;
    let mut cmd = command(cfg, specs, &exe);
    cmd.arg("preload").arg(game_dir).stdout(Stdio::piped()).stderr(Stdio::from(stderr_log));
    let mut child = cmd.spawn().map_err(|e| format!("could not start the engine: {e}"))?;
    let stdout = child.stdout.take().ok_or("no output from the engine")?;
    *shared.child.lock().unwrap() = Some(child);

    let shaders = Regex::new(r"^(\d+) shaders in the cache").unwrap();
    let to_make = Regex::new(r"; (\d+) to make, \d+ processes").unwrap();
    let made = Regex::new(r"^(\d+) of (\d+), \d+ s$").unwrap();
    let library_total = Regex::new(r"^into the pipeline library: (\d+) pipelines").unwrap();
    let library = Regex::new(r"^(\d+) of (\d+) in the library").unwrap();
    let mut pipelines_total = 0u64;
    emit_progress(app, "preload", "Translating shaders", "Starting".into(), 0, 0);
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let _ = writeln!(log, "{line}");
        let line = line.trim();
        if let Some(c) = shaders.captures(line) {
            let n: u64 = c[1].parse().unwrap_or(0);
            emit_progress(app, "preload", "Translating shaders", format!("{n} shaders translated so far (about 25,800 in all)"), n, 0);
        } else if let Some(c) = to_make.captures(line) {
            pipelines_total = c[1].parse().unwrap_or(0);
            emit_progress(app, "preload", "Building pipelines", format!("0 of {pipelines_total}"), 0, pipelines_total);
        } else if let Some(c) = made.captures(line) {
            let (n, t): (u64, u64) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(pipelines_total));
            emit_progress(app, "preload", "Building pipelines", format!("{n} of {t}"), n, t);
        } else if let Some(c) = library_total.captures(line) {
            let t: u64 = c[1].parse().unwrap_or(0);
            emit_progress(app, "preload", "Storing loading pipelines", format!("0 of {t}"), 0, t);
        } else if let Some(c) = library.captures(line) {
            let (n, t): (u64, u64) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
            emit_progress(app, "preload", "Storing loading pipelines", format!("{n} of {t}"), n, t);
        }
    }
    let status = shared.child.lock().unwrap().take().map(|mut c| c.wait());
    match status {
        Some(Ok(s)) if s.success() => Ok(()),
        Some(Ok(s)) => Err(format!("the shader preload stopped ({s})")),
        Some(Err(e)) => Err(e.to_string()),
        None => Err("the shader preload was stopped".into()),
    }
}

fn game_process_running() -> bool {
    // Victory may hand the game off to a separate process and exit. Track the actual
    // game executable too, otherwise Leila incorrectly returns to Play while it is open.
    Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {GAME_EXE}"), "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .is_some_and(|s| s.to_ascii_lowercase().contains(&GAME_EXE.to_ascii_lowercase()))
}

fn play(app: &AppHandle, shared: &Shared, cfg: &Config, specs: &system::Specs, game_dir: &Path) -> Result<(), String> {
    let exe = engine::exe(&cfg.install_dir);
    let version = engine::version().unwrap_or_default();
    let mark = cfg.home_dir().join("warmed").join(format!("{}.txt", &version[..version.len().min(16)]));
    let mut restarted = false;
    loop {
        let first = !mark.exists();
        let (log_path, log) = log_file(cfg, "game")?;
        let err = log.try_clone().map_err(|e| e.to_string())?;
        let mut cmd = command(cfg, specs, &exe);
        if first && !restarted {
            cmd.env("VICTORY_WARMUP_RESTART", "10");
            cmd.env("VICTORY_WARMUP_MARK", &mark);
            cmd.env("VICTORY_MENU_PLAY", "cmd.exe");
            cmd.env("VICTORY_MENU_ARGS", "/c exit");
        }
        cmd.arg("run")
            .arg(game_dir.join(GAME_EXE))
            .arg("--console")
            .arg(&cfg.options.console)
            .arg("--execute")
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(err));
        let child = cmd.spawn().map_err(|e| format!("could not start the game: {e}"))?;
        *shared.child.lock().unwrap() = Some(child);
        emit_status(
            app,
            "running",
            if first && !restarted { "Playing. The first start of a new version restarts once after it loads." } else { "Playing" },
        );
        let exit_status = loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let mut slot = shared.child.lock().unwrap();
            match slot.as_mut().map(|c| c.try_wait()) {
                Some(Ok(Some(status))) => {
                    *slot = None;
                    break status;
                }
                Some(Err(error)) => {
                    *slot = None;
                    return Err(format!("Could not monitor the game engine process: {error}. Log: {}", log_path.display()));
                }
                Some(Ok(None)) => continue,
                None => return Ok(()),
            }
        };

        // Some engine builds launch game_scarlett_master.exe as a detached child.
        // Do not mark the launcher idle just because the parent engine process ended.
        let mut child_detected = false;
        for _ in 0..20 {
            if game_process_running() {
                child_detected = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if child_detected {
            emit_status(app, "running", "Game process detected. Playing.");
            while game_process_running() {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            return Ok(());
        }

        if !exit_status.success() {
            let code = exit_status.code().map_or_else(|| "unknown".to_string(), |c| c.to_string());
            return Err(format!("The game engine exited with code {code} before the game process was detected. Game log: {}", log_path.display()));
        }
        if first && !restarted && mark.exists() {
            restarted = true;
            game_settings::apply(&cfg.data_dir(), &cfg.options)?;
            emit_status(app, "preparing", "Restarting once after the first start");
            std::thread::sleep(std::time::Duration::from_secs(3));
            continue;
        }
        return Ok(());
    }
}

pub fn run(app: AppHandle, shared: Arc<Shared>) {
    {
        let mut busy = shared.busy.lock().unwrap();
        if *busy {
            return;
        }
        *busy = true;
    }
    let result = steps(&app, &shared);
    *shared.busy.lock().unwrap() = false;
    match result {
        Ok(()) => emit_status(&app, "idle", "Ready"),
        Err(e) => emit_status(&app, "error", e),
    }
}

fn play_without_engine(app: &AppHandle, shared: &Shared, game_dir: &Path) -> Result<(), String> {
    let exe = game_dir.join(GAME_EXE);
    let child = Command::new(&exe)
        .current_dir(game_dir)
        .spawn()
        .map_err(|e| format!("could not start the original game: {e}"))?;
    *shared.child.lock().unwrap() = Some(child);
    emit_status(app, "running", "Playing the original game. Engine enhancements are not included in this build.");
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let mut slot = shared.child.lock().unwrap();
        match slot.as_mut().map(|c| c.try_wait()) {
            Some(Ok(Some(_))) | Some(Err(_)) => {
                *slot = None;
                return Ok(());
            }
            Some(Ok(None)) => continue,
            None => return Ok(()),
        }
    }
}

fn steps(app: &AppHandle, shared: &Shared) -> Result<(), String> {
    let mut cfg = Config::load();
    let game_dir = cfg.game_dir.clone().ok_or("Add your build first.")?;
    if !game_dir.join(GAME_EXE).is_file() {
        return Err(format!("{GAME_EXE} is no longer in the build folder."));
    }
    // A launcher build without the optional engine can still start the user's own game copy.
    // This keeps basic play available without downloading or substituting a blocked engine.
    if !engine::bundled() {
        emit_progress(app, "game", "Starting the original game", String::new(), 0, 0);
        return play_without_engine(app, shared, &game_dir);
    }
    let specs = system::specs();
    emit_status(app, "preparing", "Getting ready");

    emit_progress(app, "engine", "Unpacking the engine", String::new(), 0, 0);
    engine::unpack(&cfg.install_dir)?;

    let sl = streamline_dir(&cfg);
    if wants_dlss(&cfg, &specs) && !download::streamline_ready(&sl) {
        emit_progress(app, "download", "Downloading NVIDIA DLSS files", "Connecting".into(), 0, 0);
        let mut report = |got: u64, total: u64| {
            emit_progress(app, "download", "Downloading NVIDIA DLSS files", format!("{} of {}", mb(got), mb(total)), got, total);
        };
        if let Err(e) = download::streamline(&sl, &mut report) {
            emit_progress(app, "download", "DLSS files could not be downloaded", e, 0, 0);
        }
    }

    // Windows 10's own Direct3D 12 refuses the translated shaders (shader model 6.6, descriptor heaps
    // indexed directly): every pipeline fails and the game closes within seconds. The engine fetches
    // Microsoft's newer runtime (the D3D12 Agility SDK, from nuget.org, its hash and signature checked)
    // into D3D12 beside itself; `run` does not ask for it, so it is done here, once.
    let core = engine::dir(&cfg.install_dir).join("D3D12").join("D3D12Core.dll");
    if specs.os_build < 22000 && !core.is_file() {
        emit_progress(app, "download", "Downloading Microsoft's Direct3D 12 runtime (Windows 10)", "About 22 MB, once".into(), 0, 0);
        let exe = engine::exe(&cfg.install_dir);
        let status = command(&cfg, &specs, &exe)
            .arg("get-d3d12")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("could not start the engine: {e}"))?;
        if !status.success() || !core.is_file() {
            return Err("Windows 10 needs Microsoft's Direct3D 12 runtime beside the engine, and it could not be downloaded. Check the internet connection and try again.".into());
        }
    }

    emit_progress(app, "settings", "Applying your settings", String::new(), 0, 0);
    game_settings::apply(&cfg.data_dir(), &cfg.options)?;

    let version = engine::version().unwrap_or_default();
    let translator = engine::translator().unwrap_or_default();
    let done = cfg.preloaded.as_deref().is_some_and(|p| p == translator || p == version);
    if !done {
        emit_status(app, "preparing", "Preloading shaders. The first time takes a while.");
        preload(app, shared, &cfg, &specs, &game_dir)?;
        cfg = Config::load();
        cfg.preloaded = Some(translator);
        cfg.save()?;
    } else if cfg.preloaded.as_deref() != Some(translator.as_str()) {
        cfg.preloaded = Some(translator);
        cfg.save()?;
    }

    emit_progress(app, "game", "Starting the game", String::new(), 0, 0);
    play(app, shared, &cfg, &specs, &game_dir)?;
    game_settings::apply(&cfg.data_dir(), &cfg.options)?;
    Ok(())
}

pub fn stop(shared: &Shared) {
    if let Some(child) = shared.child.lock().unwrap().take() {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

#[cfg(test)]
mod performance_tests {
    use super::BASE;

    #[test]
    fn does_not_force_gpu_keep_awake() {
        assert!(!BASE.iter().any(|(name, _)| *name == "VICTORY_CARD_AWAKE"));
    }
}
