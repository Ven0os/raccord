//! AI link (MCP). An AI app (Claude Desktop, Claude Code…) starts `Raccord.exe --mcp`: that process is
//! an MCP server on stdin/stdout (JSON-RPC 2.0, one message per line). It lists the tools and hands
//! each call to the open Raccord window, which runs it as one undoable step (app/ia.rs).
//!
//! Bridge and window talk over loopback TCP, one JSON object per line. The bridge opens one connection
//! per call and sends `{"raccord":MAGIC,"version":1}`; the window answers the same way, then each
//! request `{"tool":…,"args":{…}}` gets one MCP tool result `{"content":[…],"isError":…}`. A first line
//! that is not this JSON (a browser, another program) closes the connection.
//!
//! The bridge never starts the window and never writes files: started by an AI app, it may run inside
//! that app's package, where a window it started would keep the AI app's pipes and see private copies
//! of the user's folders.

use crate::model::{Media, Project};
use eframe::egui;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// First field of both handshake lines.
pub const MAGIC: &str = "raccord-lien";
const LINK_VERSION: u64 = 1;
/// Loopback ports the window listens on (first free one) and the bridge tries, in this order.
pub const PORTS: [u16; 4] = [47810, 47811, 47812, 47813];
/// Replaces `PORTS` with one port, in both processes (tests, or a second copy of the app).
pub const PORT_ENV: &str = "RACCORD_LIEN_PORT";
/// How long a call waits for the window (the window runs calls between two frames).
const WINDOW_WAIT: Duration = Duration::from_secs(30);
/// How long the bridge waits for a whole call (probing many files or rendering a picture included).
const CALL_WAIT: Duration = Duration::from_secs(150);
/// Longest line read from the other side.
const MAX_LINE: u64 = 8 << 20;
/// MCP versions this server speaks; the first other one is answered to an unknown version.
const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const FALLBACK_PROTOCOL: &str = "2025-06-18";
/// Media files taken from a folder given to `import_media`.
pub const MEDIA_EXTS: [&str; 18] = ["mp4", "mov", "mkv", "webm", "avi", "m4v", "mp3", "wav", "m4a", "aac", "ogg", "flac", "png", "jpg", "jpeg", "bmp", "gif", "webp"];

pub const NOT_OPEN: &str = "Raccord n’est pas ouvert, ou son lien IA est indisponible. Demandez à l’utilisateur d’ouvrir Raccord, puis réessayez.";
const LOST: &str = "Le lien avec Raccord a été coupé pendant l’appel. Vérifiez avec get_project avant de réessayer.";

/// Ports to use: `PORT_ENV` when set, else `PORTS`.
pub fn ports() -> Vec<u16> {
    match std::env::var(PORT_ENV).ok().and_then(|v| v.trim().parse::<u16>().ok()).filter(|p| *p != 0) {
        Some(p) => vec![p],
        None => PORTS.to_vec(),
    }
}

/* ---------------- shared helpers ---------------- */

/// Standard base64 with padding (MCP image content).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for ch in data.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// MCP tool result holding one text.
pub fn text_result(text: impl Into<String>, error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": error })
}

fn send(w: &mut impl Write, v: &Value) -> std::io::Result<()> {
    let mut s = serde_json::to_string(v).unwrap_or_default();
    s.push('\n');
    w.write_all(s.as_bytes())?;
    w.flush()
}

/// Next line as JSON: Ok(None) at the end of the stream, Err(InvalidData) for a line that is not JSON.
fn read_json(r: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut buf = Vec::new();
    if r.take(MAX_LINE).read_until(b'\n', &mut buf)? == 0 { return Ok(None); }
    serde_json::from_slice(buf.trim_ascii()).map(Some).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "not json"))
}

/// Seconds as the app writes them ("3,25").
pub fn secs(t: f64) -> String { format!("{t:.2}").replace('.', ",") }

/* ---------------- window side ---------------- */

/// What the window is asked; the answer goes back on `Call::reply`.
pub enum Request {
    /// Tool `name` with its arguments: one undoable step.
    Tool(String, Value),
    /// Media files probed by the link thread (or why one failed); `true`: also put them at the end of
    /// the montage.
    AddMedia(Vec<Result<Media, String>>, bool),
    /// A copy of the project and the playhead, for a picture of the montage.
    Project,
    /// A picture of the whole window, as the user sees it.
    Screenshot,
}

pub enum Answer {
    /// Result shown to the AI (as JSON text).
    Json(Value),
    Project(Box<Project>, f64),
    /// JPEG picture with its size.
    Image(Vec<u8>, u32, u32),
    Error(String),
}

pub struct Call { pub req: Request, pub reply: Sender<Answer> }

/// The window's end of the link: calls arrive on `rx` (the window answers them in `App::logic`).
pub struct Link { pub port: u16, pub rx: Receiver<Call> }

/// Listens on the first free port of `ports` (loopback only, so Windows asks nothing). Each connection
/// gets a thread that probes files and renders pictures itself, so the window only runs short steps.
pub fn listen(ctx: egui::Context, ports: &[u16]) -> Option<Link> {
    let listener = ports.iter().find_map(|&p| TcpListener::bind((Ipv4Addr::LOCALHOST, p)).ok())?;
    let port = listener.local_addr().ok()?.port();
    let (tx, rx) = channel::<Call>();
    std::thread::Builder::new().name("lien-ia".into()).spawn(move || {
        for s in listener.incoming().flatten() {
            let (tx, ctx) = (tx.clone(), ctx.clone());
            let _ = std::thread::Builder::new().name("lien-ia-appel".into()).spawn(move || { let _ = serve(s, &tx, &ctx); });
        }
    }).ok()?;
    Some(Link { port, rx })
}

fn serve(s: TcpStream, tx: &Sender<Call>, ctx: &egui::Context) -> std::io::Result<()> {
    let _ = s.set_nodelay(true);
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut w = s.try_clone()?;
    let mut r = BufReader::new(s);
    let Some(hello) = read_json(&mut r)? else { return Ok(()) };
    if hello.get("raccord").and_then(Value::as_str) != Some(MAGIC) { return Ok(()); }
    send(&mut w, &json!({ "raccord": MAGIC, "version": LINK_VERSION, "pid": std::process::id() }))?;
    r.get_ref().set_read_timeout(Some(Duration::from_secs(600)))?;
    while let Some(msg) = read_json(&mut r)? {
        let tool = msg.get("tool").and_then(Value::as_str).unwrap_or_default().to_string();
        let args = match msg.get("args") { Some(a @ Value::Object(_)) => a.clone(), _ => json!({}) };
        let res = run(&tool, args, tx, ctx);
        send(&mut w, &res)?;
    }
    Ok(())
}

/// Runs one call on the link thread: the slow parts here, the change itself in the window.
fn run(tool: &str, args: Value, tx: &Sender<Call>, ctx: &egui::Context) -> Value {
    match tool {
        "import_media" => import(&args, tx, ctx),
        "get_frame" => frame(&args, tx, ctx),
        "screenshot_window" => match ask(tx, ctx, Request::Screenshot) {
            Answer::Image(jpeg, w, h) => json!({ "content": [
                { "type": "text", "text": format!("Fenêtre de Raccord ({w} × {h} px).") },
                { "type": "image", "data": base64(&jpeg), "mimeType": "image/jpeg" },
            ], "isError": false }),
            a => to_result(a),
        },
        t if is_tool(t) => to_result(ask(tx, ctx, Request::Tool(t.into(), args))),
        t => text_result(format!("Outil inconnu : {t}."), true),
    }
}

/// Hands `req` to the window and waits for its answer.
fn ask(tx: &Sender<Call>, ctx: &egui::Context, req: Request) -> Answer {
    let (rtx, rrx) = channel();
    if tx.send(Call { req, reply: rtx }).is_err() { return Answer::Error("Raccord se ferme.".into()); }
    ctx.request_repaint();
    rrx.recv_timeout(WINDOW_WAIT).unwrap_or_else(|_| Answer::Error("Raccord n’a pas répondu à temps. Réessayez dans un instant.".into()))
}

fn to_result(a: Answer) -> Value {
    match a {
        Answer::Json(v) => text_result(serde_json::to_string(&v).unwrap_or_default(), false),
        Answer::Error(e) => text_result(e, true),
        Answer::Project(..) | Answer::Image(..) => text_result("Réponse inattendue de Raccord.", true),
    }
}

/// Files of `paths`, a folder standing for its media files (sorted by name, not recursive).
pub fn expand_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for p in paths {
        if p.is_dir() && crate::media::sequence_in(p).is_some() {
            // A folder of numbered pictures is one clip.
            out.push(p.clone());
        } else if p.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path())
                .filter(|f| f.is_file() && f.extension().and_then(|e| e.to_str()).is_some_and(|e| MEDIA_EXTS.contains(&e.to_ascii_lowercase().as_str())))
                .collect();
            files.sort_by_key(|f| f.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            out.extend(files);
        } else {
            out.push(p.clone());
        }
    }
    out
}

fn import(args: &Value, tx: &Sender<Call>, ctx: &egui::Context) -> Value {
    let given: Vec<PathBuf> = match args.get("paths") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| PathBuf::from(s.trim())).collect(),
        Some(Value::String(s)) => vec![PathBuf::from(s.trim())],
        _ => vec![],
    };
    if given.is_empty() { return text_result("paths : donnez au moins un chemin de fichier ou de dossier.", true); }
    if let Some(p) = given.iter().find(|p| !p.is_absolute()) {
        return text_result(format!("{} : chemin absolu attendu (par exemple C:\\Users\\…\\video.mp4).", p.display()), true);
    }
    let files = expand_paths(&given);
    if files.is_empty() { return text_result("Aucun fichier de média dans ces dossiers.", true); }
    if files.len() > 300 { return text_result(format!("{} fichiers : importez-en 300 au plus à la fois.", files.len()), true); }
    // One ffprobe per file, several at once (order kept).
    use rayon::prelude::*;
    let probed: Vec<Result<Media, String>> = files.par_iter()
        .map(|p| crate::app::guard(|| crate::media::probe(p, 0)).map_err(|e| format!("{} : {e}", p.display())))
        .collect();
    let timeline = args.get("add_to_timeline").and_then(Value::as_bool).unwrap_or(false);
    to_result(ask(tx, ctx, Request::AddMedia(probed, timeline)))
}

fn frame(args: &Value, tx: &Sender<Call>, ctx: &egui::Context) -> Value {
    let (p, playhead) = match ask(tx, ctx, Request::Project) {
        Answer::Project(p, t) => (p, t),
        Answer::Error(e) => return text_result(e, true),
        Answer::Json(_) | Answer::Image(..) => return text_result("Réponse inattendue de Raccord.", true),
    };
    let t = match args.get("time") {
        None | Some(Value::Null) => playhead,
        Some(v) => match v.as_f64() {
            Some(t) if t.is_finite() && t >= 0.0 => t,
            _ => return text_result("time : nombre de secondes positif attendu.", true),
        },
    };
    let width = args.get("width").and_then(Value::as_u64).unwrap_or(768).clamp(160, 1280) as u32;
    match render_jpeg(&p, t, width) {
        Ok((jpeg, w, h, t)) => json!({ "content": [
            { "type": "text", "text": format!("Image du montage à {} s ({w} × {h} px).", secs(t)) },
            { "type": "image", "data": base64(&jpeg), "mimeType": "image/jpeg" },
        ], "isError": false }),
        Err(e) => text_result(e, true),
    }
}

/// Picture of the montage at `t` as the export draws it, at most `width` pixels wide, in JPEG.
/// Returns (bytes, width, height, time shown).
pub fn render_jpeg(p: &Project, t: f64, width: u32) -> Result<(Vec<u8>, u32, u32, f64), String> {
    let total = p.duration();
    if !(total > 0.0) { return Err("La timeline est vide : il n’y a encore rien à montrer.".into()); }
    let fps = p.fps.clamp(1, 120) as f64;
    let t = t.clamp(0.0, (total - 1.0 / fps).max(0.0));
    static N: AtomicU64 = AtomicU64::new(0);
    let tmp = std::env::temp_dir().join(format!("raccord-ia-{}-{}.png", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let img = crate::app::guard(|| crate::export::render_still(p, t, &tmp))
        .and_then(|_| image::open(&tmp).map_err(|e| format!("Image illisible : {e}")));
    let _ = std::fs::remove_file(&tmp);
    let img = img?;
    let img = if img.width() > width { img.resize(width, u32::MAX, image::imageops::FilterType::Triangle) } else { img };
    let rgb = img.to_rgb8();
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82).encode_image(&rgb).map_err(|e| format!("Encodage de l’image impossible : {e}"))?;
    Ok((buf, rgb.width(), rgb.height(), t))
}

/* ---------------- bridge side (`--mcp`) ---------------- */

/// `Raccord.exe --mcp`: MCP server on stdin/stdout until stdin closes. Writes nothing else on stdout.
pub fn serve_stdio() {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match input.read_until(b'\n', &mut buf) { Ok(0) | Err(_) => break, Ok(_) => {} }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() { continue; }
        let reply = match serde_json::from_str::<Value>(line.trim()) {
            Ok(msg) => handle(&msg, &mut call_window),
            Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
        };
        if let Some(r) = reply {
            let mut s = serde_json::to_string(&r).unwrap_or_default();
            s.push('\n');
            if out.write_all(s.as_bytes()).and_then(|_| out.flush()).is_err() { break; }
        }
    }
}

fn rpc_error(id: Value, code: i64, msg: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } })
}

/// Answer to one MCP message (None for notifications). `call` runs a known tool.
pub fn handle(msg: &Value, call: &mut dyn FnMut(&str, &Value) -> Value) -> Option<Value> {
    if let Value::Array(batch) = msg {
        let out: Vec<Value> = batch.iter().filter_map(|m| handle(m, call)).collect();
        return (!out.is_empty()).then_some(Value::Array(out));
    }
    let id = msg.get("id").cloned();
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // An answer to a request of ours (this server sends none) is ignored; anything else is invalid.
        let answer = msg.get("result").is_some() || msg.get("error").is_some();
        return if answer { None } else { Some(rpc_error(id.unwrap_or(Value::Null), -32600, "Invalid Request")) };
    };
    let id = id?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked.filter(|v| PROTOCOLS.iter().any(|p| p == v)).unwrap_or(FALLBACK_PROTOCOL);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "raccord", "title": "Raccord", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else { return Some(rpc_error(id, -32602, "Invalid params: name")) };
            let args = match params.get("arguments") {
                Some(a @ Value::Object(_)) => a.clone(),
                None | Some(Value::Null) => json!({}),
                Some(_) => return Some(rpc_error(id, -32602, "Invalid params: arguments")),
            };
            if !is_tool(name) { return Some(rpc_error(id, -32602, &format!("Unknown tool: {name}"))); }
            call(name, &args)
        }
        _ => return Some(rpc_error(id, -32601, &format!("Method not found: {method}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// Runs one tool in the open Raccord window (bridge side).
pub fn call_window(name: &str, args: &Value) -> Value {
    match Conn::open(&ports()) {
        Ok(mut c) => c.call(name, args).unwrap_or_else(|e| text_result(e, true)),
        Err(e) => text_result(e, true),
    }
}

/// The bridge's connection to a window.
pub struct Conn { r: BufReader<TcpStream>, w: TcpStream }

impl Conn {
    /// Connects to the first port that answers the handshake (another program on a port is skipped).
    pub fn open(ports: &[u16]) -> Result<Conn, String> {
        for &port in ports {
            let Ok(s) = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)) else { continue };
            let _ = s.set_nodelay(true);
            if s.set_read_timeout(Some(Duration::from_secs(3))).is_err() { continue; }
            let Ok(mut w) = s.try_clone() else { continue };
            let mut r = BufReader::new(s);
            if send(&mut w, &json!({ "raccord": MAGIC, "version": LINK_VERSION })).is_err() { continue; }
            if let Ok(Some(v)) = read_json(&mut r) {
                if v.get("raccord").and_then(Value::as_str) == Some(MAGIC) {
                    let _ = r.get_ref().set_read_timeout(Some(CALL_WAIT));
                    return Ok(Conn { r, w });
                }
            }
        }
        Err(NOT_OPEN.into())
    }

    pub fn call(&mut self, tool: &str, args: &Value) -> Result<Value, String> {
        send(&mut self.w, &json!({ "tool": tool, "args": args })).map_err(|_| LOST.to_string())?;
        match read_json(&mut self.r) {
            Ok(Some(v)) if v.get("content").is_some() => Ok(v),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Err("Raccord met trop de temps à répondre.".into()),
            _ => Err(LOST.into()),
        }
    }
}

/* ---------------- tools ---------------- */

const INSTRUCTIONS: &str = "Raccord est un logiciel de montage vidéo ouvert sur ce PC. Ces outils pilotent sa fenêtre : \
chaque modification s’affiche aussitôt et s’annule avec Ctrl+Z ou l’outil undo. Commencez par get_project (identifiants des \
clips et des médias). Les temps sont en secondes. Les pistes vidéo du haut de la liste sont dessinées au-dessus (V2 sur V1) ; \
les pistes audio sont mixées. Vérifiez le résultat avec get_frame. Les chemins de fichiers sont des chemins Windows absolus.";

/// Names of every tool, in `tools()` order.
pub fn tool_names() -> Vec<&'static str> {
    vec!["get_project", "get_frame", "import_media", "add_clip", "add_title", "update_clip", "move_clip", "delete_clip", "split_clip",
        "set_transition", "apply_effect", "add_marker", "set_format", "seek", "add_track", "set_track", "add_shape", "new_project",
        "open_project", "undo", "redo", "save_project", "export_video", "set_keyframe", "remove_keyframes", "select_clips", "show_ui",
        "screenshot_window", "start_job", "list_jobs", "voice_over", "record_window", "make_vertical"]
}

pub fn is_tool(name: &str) -> bool { tool_names().iter().any(|n| *n == name) }

fn tool(name: &str, title: &str, description: &str, props: Value, required: &[&str], read_only: bool) -> Value {
    json!({
        "name": name, "title": title, "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required, "additionalProperties": false },
        "annotations": { "title": title, "readOnlyHint": read_only, "destructiveHint": false, "openWorldHint": false },
    })
}

/// Variant names of the transitions, effect presets and title styles, for the schemas.
fn transition_names() -> Vec<String> {
    let mut v: Vec<String> = crate::model::TransitionKind::ALL.iter().map(|k| format!("{k:?}")).collect();
    v.push("None".into());
    v
}
fn preset_names() -> Vec<String> { crate::model::EffectPreset::ALL.iter().map(|p| format!("{p:?}")).collect() }
fn title_styles() -> Vec<&'static str> { crate::library::title_presets().iter().map(|p| p.name).collect() }

/// Every tool with its JSON schema. Descriptions are French: the user may read them in the AI app.
pub fn tools() -> Vec<Value> {
    let time = |d: &str| json!({ "type": "number", "minimum": 0, "description": d });
    let id = |d: &str| json!({ "type": "integer", "minimum": 1, "description": d });
    let track = json!({ "type": "string", "description": "Nom de la piste, par exemple \"V1\" ou \"A1\" (voir get_project)." });
    vec![
        tool("get_project", "État du montage",
            "État du montage ouvert dans Raccord : fichier, format, durée, tête de lecture, clip sélectionné, pistes (la première piste vidéo \
             de la liste est au-dessus) avec leurs clips, médias importés, marqueurs, partie à exporter et export en cours. Pour chaque clip : \
             id, type, nom, start et end sur la timeline, input et out dans la source, puis seulement les réglages qui ne sont pas à leur \
             valeur par défaut. À appeler avant de modifier.",
            json!({}), &[], true),
        tool("get_frame", "Image du montage",
            "Image du montage à un instant, rendue comme à l’export (effets, titres et transitions compris), en JPEG. Sert à vérifier le résultat.",
            json!({ "time": time("Instant en secondes (par défaut : la tête de lecture)."), "width": { "type": "integer", "minimum": 160, "maximum": 1280, "description": "Largeur de l’image en pixels (768 par défaut)." } }),
            &[], true),
        tool("import_media", "Importer des médias",
            "Importe des fichiers (vidéo, audio, image) dans la bibliothèque du projet. Un dossier importe ses fichiers de média, par ordre \
             de nom ; un dossier d’images numérotées (rendu 3D, animation : image0001.png...) devient un seul clip vidéo à 30 i/s. Renvoie l’identifiant de chaque média. Avec add_to_timeline, chaque média est aussi placé à la fin du montage \
             (vidéos et images sur V1, sons sur A1).",
            json!({ "paths": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Chemins Windows absolus de fichiers ou de dossiers." },
                    "add_to_timeline": { "type": "boolean", "description": "Placer aussi les médias bout à bout à la fin du montage." } }),
            &["paths"], false),
        tool("add_clip", "Placer un média",
            "Place un média de la bibliothèque sur la timeline. Piste par défaut : V1 pour une vidéo ou une image, A1 pour un son. Début \
             par défaut : la fin de cette piste. Si la place est prise, le clip va à la place libre la plus proche (le début réel est \
             renvoyé). Une image dure 5 s ; update_clip change la durée.",
            json!({ "media_id": id("Identifiant du média (get_project ou import_media)."), "track": track.clone(), "start": time("Début sur la timeline, en secondes.") }),
            &["media_id"], false),
        tool("add_title", "Ajouter un titre",
            "Ajoute un texte sur la piste vidéo du dessus (ou sur track). Début par défaut : la tête de lecture ; durée par défaut : 5 s. \
             Ensuite update_clip règle le texte en détail (title.size, title.color, y…). Styles animés : « Bulle de message » \
             (boîte arrondie, étiquette, texte tapé lettre par lettre) et « Liste cochée » (lignes qui apparaissent avec une coche).",
            json!({ "text": { "type": "string", "description": "Texte ; \\n pour aller à la ligne." }, "start": time("Début en secondes."),
                    "duration": { "type": "number", "exclusiveMinimum": 0, "description": "Durée en secondes." }, "track": track.clone(),
                    "style": { "type": "string", "enum": title_styles(), "description": "Modèle de titre (par défaut le premier)." } }),
            &["text"], false),
        tool("update_clip", "Modifier un clip",
            "Modifie un clip. changes a la forme d’un clip de get_project ; seuls les champs donnés changent, les objets sont fusionnés et \
             null retire une option. Champs : start (s, timeline), input et out (s, dans la source), duration (change out), speed (0,25 à 4), \
             volume (0 à 4), fade_in et fade_out (s), scale (1 = image entière dans le cadre), x et y (décalage du centre en pixels du \
             projet, y vers le bas), opacity (0 à 1), rotation (degrés), reverse, denoise, normalize (booléens), bass et treble (dB, -12 à 12), \
             effects { brightness -1..1, contrast 0..2, saturation 0..3, hue -180..180, blur 0..40, grayscale, sepia, vignette 0..1, flip_h, \
             flip_v, temperature -1..1, tint -1..1, gamma 0,2..3, sharpen 0..1,5, crop [gauche, haut, droite, bas] 0..0,45, key { color [r,g,b], \
             similarity 0,01..0,6, blend 0..0,5, despill } ou null pour un fond vert }, motion { end_scale, end_x, end_y, ease \
             Linear|In|Out|InOut } ou null (zoom ou déplacement progressif jusqu’à la fin du clip), title { content, size, color [r,g,b,a], \
             background [r,g,b,a], font, outline, outline_color, shadow, bold, italic, align Left|Center|Right, radius (coins de la \
             boîte, px), border [r,g,b,a] et border_width (px), label (petite étiquette au-dessus, ex. « VOUS ») et label_color, bullets \
             (coche verte devant chaque ligne), glow (halo lumineux 0..1), spacing (espace entre lettres, px), anim { kind \
             Typewriter|Lines|Letters|Counter (Letters : lettres qui tombent une à une ; Counter : le premier nombre du texte compte \
             depuis 0), start (s après le début du clip), duration (Typewriter : \
             durée de frappe ou du comptage ; Lines et Letters : écart entre deux lignes ou deux lettres), cursor } ou null } pour un titre, shape { w, h, \
             color, fill, stroke } pour une forme. Aussi : speed_end (vitesse en fin de clip : rampe de vitesse, null = vitesse constante), \
             blend (mode de fusion Normal|Multiply|Screen|Overlay|Add|Darken|Lighten|Difference), mask { kind Ellipse|Rectangle, mode \
             Keep|Blur|Pixelate, cx, cy, w, h (fractions de l’image 0..1), feather 0..1, invert, amount (flou ou taille des carrés, \
             fraction de la largeur) } ou null, lut (chemin d’un fichier .cube) ou null, curves { master, r, g, b : listes de points \
             [entrée, sortie] 0..1 } ou null. Les images clés se règlent avec set_keyframe. Les valeurs hors limites sont ramenées dans \
             les limites. Refusé si le clip chevauche alors un autre clip de sa piste.",
            json!({ "clip_id": id("Identifiant du clip."), "changes": { "type": "object", "description": "Champs à changer (voir la description)." } }),
            &["clip_id", "changes"], false),
        tool("move_clip", "Déplacer un clip",
            "Déplace un clip : nouveau début et/ou autre piste du même type. Refusé si la place est prise ; la réponse indique alors la \
             place libre la plus proche.",
            json!({ "clip_id": id("Identifiant du clip."), "start": time("Nouveau début en secondes."), "track": track.clone() }),
            &["clip_id"], false),
        tool("delete_clip", "Supprimer un clip",
            "Supprime un clip. Avec ripple, les clips suivants de la même piste reculent pour refermer le trou.",
            json!({ "clip_id": id("Identifiant du clip."), "ripple": { "type": "boolean", "description": "Refermer le trou sur la piste." } }),
            &["clip_id"], false),
        tool("split_clip", "Scinder",
            "Coupe un clip en deux à l’instant time (secondes, timeline). Sans clip_id, coupe tous les clips des pistes non verrouillées \
             présents à cet instant. Renvoie l’identifiant de chaque partie droite.",
            json!({ "time": time("Instant de la coupe en secondes."), "clip_id": id("Clip à couper (facultatif).") }),
            &["time"], false),
        tool("set_transition", "Transition",
            "Met une transition à la coupe entre un clip et le clip qui le suit directement sur la même piste vidéo ; elle se règle sur le \
             clip de gauche. kind \"None\" retire la transition. Avec all_cuts, la transition va sur toutes les coupes du montage et \
             clip_id n’est pas utile. Fade est le fondu enchaîné ; FadeBlack passe par le noir.",
            json!({ "clip_id": id("Clip de gauche de la coupe."), "kind": { "type": "string", "enum": transition_names() },
                    "duration": { "type": "number", "exclusiveMinimum": 0, "description": "Durée en secondes (1 par défaut)." },
                    "all_cuts": { "type": "boolean", "description": "Sur toutes les coupes." } }),
            &["kind"], false),
        tool("apply_effect", "Effet prédéfini",
            "Applique un réglage d’image prédéfini à un clip vidéo ou image, comme le panneau Effets : NoirBlanc, Sepia, Vif, Delave, Chaud, \
             Froid, Cinema, Nuit, Nettete, Vignette, Flou, Miroir ; Aucun remet l’image à zéro (sauf le recadrage et le fond vert). Pour un \
             réglage fin : update_clip avec effects.",
            json!({ "clip_id": id("Identifiant du clip."), "preset": { "type": "string", "enum": preset_names() } }),
            &["clip_id", "preset"], false),
        tool("add_marker", "Marqueur", "Ajoute un marqueur sur la timeline.", json!({ "time": time("Instant en secondes.") }), &["time"], false),
        tool("set_format", "Format du projet",
            "Change le format du projet : largeur et hauteur en pixels (nombres pairs, 16 à 7680), images par seconde (1 à 120). \
             Par exemple 1080 × 1920 pour une vidéo verticale.",
            json!({ "width": { "type": "integer", "minimum": 16, "maximum": 7680 }, "height": { "type": "integer", "minimum": 16, "maximum": 7680 },
                    "fps": { "type": "integer", "minimum": 1, "maximum": 120 } }),
            &[], false),
        tool("seek", "Tête de lecture", "Place la tête de lecture à cet instant et met la lecture en pause : Raccord affiche cette image.",
            json!({ "time": time("Instant en secondes.") }), &["time"], false),
        tool("add_track", "Ajouter une piste",
            "Ajoute une piste vidéo (placée au-dessus des autres) ou audio (en bas). Renvoie son nom, par exemple V3 ou A3.",
            json!({ "kind": { "type": "string", "enum": ["video", "audio"] } }), &["kind"], false),
        tool("set_track", "Régler une piste",
            "Règle une piste : muted (son coupé), hidden (image masquée), locked (verrouillée), volume (0 à 2, niveau de toute la piste), \
             duck (la piste baisse toute seule quand les autres pistes ont du son : musique sous la voix), ou remove pour la supprimer avec \
             ses clips (il reste toujours au moins une piste vidéo et une audio).",
            json!({ "track": { "type": "string", "description": "Nom de la piste, par exemple \"V2\"." }, "muted": { "type": "boolean" },
                    "hidden": { "type": "boolean" }, "locked": { "type": "boolean" }, "remove": { "type": "boolean" },
                    "volume": { "type": "number", "minimum": 0, "maximum": 2 }, "duck": { "type": "boolean" } }),
            &["track"], false),
        tool("add_shape", "Ajouter une forme",
            "Ajoute une forme (rectangle, ellipse, flèche, surbrillance) sur la piste vidéo du dessus ou sur track. Début par défaut : la tête \
             de lecture ; durée par défaut : 4 s. update_clip règle ensuite shape { w, h, color, fill, stroke }, x, y, rotation...",
            json!({ "shape": { "type": "string", "enum": ["Rectangle", "Ellipse", "Fleche", "Surbrillance"] }, "start": time("Début en secondes."),
                    "duration": { "type": "number", "exclusiveMinimum": 0 }, "track": { "type": "string" } }),
            &["shape"], false),
        tool("new_project", "Nouveau projet",
            "Remplace le montage ouvert par un projet vide, au format des réglages de base (1920 × 1080, 30 i/s par défaut). Le montage remplacé reste récupérable par undo.",
            json!({}), &[], false),
        tool("open_project", "Ouvrir un projet",
            "Ouvre un projet Raccord (.json) à la place du montage ouvert.",
            json!({ "path": { "type": "string", "description": "Chemin Windows absolu du fichier .json." } }), &["path"], false),
        tool("undo", "Annuler", "Annule la dernière modification (de l’IA ou de l’utilisateur), comme Ctrl+Z.", json!({}), &[], false),
        tool("redo", "Rétablir", "Rétablit la dernière modification annulée, comme Ctrl+Y.", json!({}), &[], false),
        tool("save_project", "Enregistrer le projet",
            "Enregistre le projet (fichier .json). Sans path : à son emplacement actuel (erreur si le projet n’a jamais été enregistré). \
             Avec path : enregistre sous ce chemin ; un fichier existant n’est remplacé qu’avec overwrite.",
            json!({ "path": { "type": "string", "description": "Chemin Windows absolu se terminant par .json." }, "overwrite": { "type": "boolean" } }),
            &[], false),
        tool("export_video", "Exporter",
            "Exporte le montage dans un fichier : vidéo .mp4, animation .gif ou son seul .mp3, d’après l’extension de path. L’export \
             démarre dans Raccord et l’outil répond tout de suite : suivez la progression avec get_project (champ export). Un fichier \
             existant n’est remplacé qu’avec overwrite.",
            json!({ "path": { "type": "string", "description": "Chemin Windows absolu (.mp4, .gif ou .mp3)." },
                    "quality": { "type": "string", "enum": ["Rapide", "Standard", "Haute"], "description": "Standard par défaut." },
                    "height": { "type": "integer", "minimum": 0, "maximum": 4320, "description": "Hauteur de sortie en pixels ; 0 ou absent : celle du projet." },
                    "start": time("Début de la partie à exporter (par défaut 0)."), "end": time("Fin de la partie à exporter (par défaut la fin du montage)."),
                    "loudness": { "type": "boolean", "description": "Volume normalisé à -14 LUFS (mp4 et mp3)." },
                    "gpu": { "type": "boolean", "description": "Encoder la vidéo avec la carte graphique (NVIDIA, AMD, Intel, Apple) ; vrai par défaut, repli automatique sur le processeur." },
                    "overwrite": { "type": "boolean" } }),
            &["path"], false),
        tool("set_keyframe", "Poser une image clé",
            "Pose (ou met à jour) une image clé d’un clip : à cet instant, le clip prend les valeurs données ; entre deux images clés, \
             chaque valeur passe de l’une à l’autre (courbe ease de la première). Valeurs : scale, x, y, rotation, opacity, volume ; \
             celles non données gardent la valeur animée actuelle. Les images clés remplacent motion.",
            json!({ "clip_id": id("Identifiant du clip."), "time": time("Instant sur la timeline (par défaut la tête de lecture), dans le clip."),
                    "scale": { "type": "number" }, "x": { "type": "number" }, "y": { "type": "number" }, "rotation": { "type": "number" },
                    "opacity": { "type": "number", "minimum": 0, "maximum": 1 }, "volume": { "type": "number", "minimum": 0, "maximum": 4 },
                    "ease": { "type": "string", "enum": ["Linear", "In", "Out", "InOut"] } }),
            &["clip_id"], false),
        tool("remove_keyframes", "Retirer des images clés",
            "Retire l’image clé d’un clip à un instant (time, sur la timeline), ou toutes ses images clés sans time.",
            json!({ "clip_id": id("Identifiant du clip."), "time": time("Instant de l’image clé sur la timeline.") }),
            &["clip_id"], false),
        tool("select_clips", "Sélectionner des clips",
            "Sélectionne un ou plusieurs clips dans la fenêtre (l’inspecteur montre le dernier ; un réglage y change tous les clips choisis). \
             Liste vide : rien de sélectionné.",
            json!({ "clip_ids": { "type": "array", "items": { "type": "integer", "minimum": 1 } } }),
            &["clip_ids"], false),
        tool("show_ui", "Afficher une partie de l’interface",
            "Montre une partie de la fenêtre à l’utilisateur : tab (onglet de la bibliothèque) et/ou dialog (fenêtre à ouvrir ; none ferme \
             les fenêtres ouvertes). Utile avant screenshot_window, pour une démonstration ou un tutoriel.",
            json!({ "tab": { "type": "string", "enum": ["Medias", "Transitions", "Effets", "Titres", "Annotations"] },
                    "dialog": { "type": "string", "enum": ["export", "record", "help", "lien", "palette", "notes", "none"] } }),
            &[], false),
        tool("screenshot_window", "Capture de la fenêtre",
            "Image de toute la fenêtre de Raccord telle que l’utilisateur la voit (timeline, inspecteur, fenêtres ouvertes), en JPEG.",
            json!({}), &[], true),
        tool("start_job", "Lancer une tâche longue",
            "Lance une tâche longue sur un clip : stabilize (copie stabilisée de la vidéo, le clip la lit ensuite), proxy (copie légère \
             pour un aperçu fluide), track_mask (le masque du clip suit l’objet placé sous lui à la tête de lecture), auto_subtitles \
             (sous-titres de la voix, ajoutés sur une piste « Sous-titres »). La tâche tourne en fond : suivez-la avec list_jobs. \
             auto_subtitles demande un modèle de 148 Mo téléchargé une fois : download_model doit alors valoir true, avec l’accord de l’utilisateur.",
            json!({ "job": { "type": "string", "enum": ["stabilize", "proxy", "track_mask", "auto_subtitles"] }, "clip_id": id("Identifiant du clip."),
                    "download_model": { "type": "boolean" } }),
            &["job", "clip_id"], false),
        tool("list_jobs", "Tâches en cours",
            "Tâches longues en cours (stabilisation, proxy, suivi, sous-titres) avec leur avancement de 0 à 1.",
            json!({}), &[], true),
        tool("voice_over", "Voix off",
            "Démarre (start) ou arrête (stop) l’enregistrement d’une voix off : le montage joue depuis la tête de lecture pendant que le \
             micro enregistre ; à l’arrêt la voix est placée sur une piste audio libre à l’endroit du départ.",
            json!({ "action": { "type": "string", "enum": ["start", "stop"] } }),
            &["action"], false),
        tool("record_window", "Filmer la fenêtre",
            "Filme la fenêtre de Raccord (start) jusqu’à l’arrêt (stop), sans son : pour une démonstration ou un tutoriel, avec \
             show_ui et les autres outils entre les deux. À l’arrêt la vidéo est ajoutée aux médias du projet.",
            json!({ "action": { "type": "string", "enum": ["start", "stop"] } }),
            &["action"], false),
        tool("make_vertical", "Passer en vertical",
            "Passe le projet en 1080 × 1920 (TikTok, Reels, Shorts) : chaque image est agrandie pour remplir le cadre vertical. \
             Recadrez ensuite avec x.",
            json!({}), &[], false),
    ]
}

/// Claude Desktop configuration that starts the bridge (`claude_desktop_config.json`).
pub fn desktop_config(exe: &str) -> String {
    // Written by hand: "command" before "args", as in the Claude documentation.
    let exe = serde_json::to_string(exe).unwrap_or_default();
    format!("{{\n  \"mcpServers\": {{\n    \"raccord\": {{\n      \"command\": {exe},\n      \"args\": [\"--mcp\"]\n    }}\n  }}\n}}")
}

/// Claude Code command that adds the bridge for every project of the user.
pub fn claude_code_command(exe: &str) -> String { format!("claude mcp add --scope user raccord -- \"{exe}\" --mcp") }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_vectors() {
        for (i, o) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(i.as_bytes()), o);
        }
        assert_eq!(base64(&[0xFF, 0xFE, 0xFD]), "//79");
    }

    /// The MCP side: handshake, tool list, calls, notifications, errors and batches.
    #[test]
    fn mcp_messages() {
        let calls = std::cell::RefCell::new(vec![]);
        let mut call = |n: &str, a: &Value| { calls.borrow_mut().push((n.to_string(), a.clone())); text_result("ok", false) };
        let init = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}), &mut call).unwrap();
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert_eq!(init["result"]["serverInfo"]["name"], "raccord");
        // An unknown version gets the fallback; an older known one is echoed.
        let v = |p: &str| handle(&json!({"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":p}}), &mut |_: &str, _: &Value| Value::Null).unwrap()["result"]["protocolVersion"].clone();
        assert_eq!(v("1999-01-01"), FALLBACK_PROTOCOL);
        assert_eq!(v("2024-11-05"), "2024-11-05");
        // Notifications and answers get no reply.
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}), &mut call).is_none());
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":3}}), &mut call).is_none());
        assert!(handle(&json!({"jsonrpc":"2.0","id":9,"result":{}}), &mut call).is_none());
        let list = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), &mut call).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), tool_names().len());
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seek","arguments":{"time":2}}}), &mut call).unwrap();
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(*calls.borrow(), vec![("seek".to_string(), json!({"time":2}))]);
        // Missing arguments mean {}.
        handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"undo"}}), &mut call).unwrap();
        assert_eq!(calls.borrow()[1].1, json!({}));
        let unknown = handle(&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"rm_rf"}}), &mut call).unwrap();
        assert_eq!(unknown["error"]["code"], -32602);
        assert_eq!(calls.borrow().len(), 2);
        assert_eq!(handle(&json!({"jsonrpc":"2.0","id":6,"method":"resources/list"}), &mut call).unwrap()["error"]["code"], -32601);
        assert_eq!(handle(&json!({"jsonrpc":"2.0","id":7,"method":"ping"}), &mut call).unwrap()["result"], json!({}));
        assert_eq!(handle(&json!({"id":8}), &mut call).unwrap()["error"]["code"], -32600);
        let batch = handle(&json!([{"jsonrpc":"2.0","id":10,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"}]), &mut call).unwrap();
        assert_eq!(batch.as_array().unwrap().len(), 1);
    }

    /// Every schema is a closed object whose required fields exist, and every name is a valid MCP name.
    #[test]
    fn tool_schemas() {
        let names = tool_names();
        let tools = tools();
        assert_eq!(tools.iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), names);
        for t in &tools {
            let n = t["name"].as_str().unwrap();
            assert!(!n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'), "{n}");
            assert!(t["description"].as_str().unwrap().len() > 20, "{n}");
            let s = &t["inputSchema"];
            assert_eq!(s["type"], "object");
            for r in s["required"].as_array().unwrap() { assert!(s["properties"].get(r.as_str().unwrap()).is_some(), "{n}: {r}"); }
        }
        let kinds = transition_names();
        assert_eq!(kinds.len(), 56);
        assert!(kinds.contains(&"Fade".to_string()) && kinds.contains(&"None".to_string()));
        assert!(desktop_config(r"C:\A b\Raccord.exe").contains(r#""command": "C:\\A b\\Raccord.exe""#));
        let v: Value = serde_json::from_str(&desktop_config(r#"C:\A "b"\Raccord.exe"#)).unwrap();
        assert_eq!((v["mcpServers"]["raccord"]["command"].as_str(), v["mcpServers"]["raccord"]["args"].clone()), (Some(r#"C:\A "b"\Raccord.exe"#), json!(["--mcp"])));
        assert_eq!(claude_code_command(r"C:\x\Raccord.exe"), r#"claude mcp add --scope user raccord -- "C:\x\Raccord.exe" --mcp"#);
    }

    /// Window side over a real loopback socket: handshake, calls answered by a stand-in window,
    /// strangers closed at once, and a port held by another program skipped.
    #[test]
    fn link_roundtrip() {
        let ctx = egui::Context::default();
        let link = listen(ctx, &[0]).expect("écoute");
        // Stand-in window: answers tools with their name and arguments.
        let rx = link.rx;
        std::thread::spawn(move || {
            while let Ok(c) = rx.recv() {
                let a = match c.req {
                    Request::Tool(n, a) => Answer::Json(json!({ "tool": n, "args": a })),
                    Request::AddMedia(m, tl) => Answer::Json(json!({ "count": m.len(), "errors": m.iter().filter(|r| r.is_err()).count(), "timeline": tl })),
                    Request::Project | Request::Screenshot => Answer::Error("pas de projet".into()),
                };
                let _ = c.reply.send(a);
            }
        });
        // A program that accepts and never answers holds the first port: the bridge moves on.
        let mute = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mute_port = mute.local_addr().unwrap().port();
        let mut c = Conn::open(&[mute_port, link.port]).expect("connexion");
        let r = c.call("seek", &json!({"time": 1.5})).unwrap();
        assert_eq!(r["isError"], false);
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v, json!({ "tool": "seek", "args": { "time": 1.5 } }));
        // Several calls on one connection.
        let r = c.call("undo", &json!({})).unwrap();
        assert!(r["content"][0]["text"].as_str().unwrap().contains("undo"));
        // Probing happens on the link thread: a missing file comes back as an error entry.
        let r = c.call("import_media", &json!({ "paths": [r"C:\nexiste\pas.mp4"], "add_to_timeline": true })).unwrap();
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v, json!({ "count": 1, "errors": 1, "timeline": true }));
        assert_eq!(c.call("import_media", &json!({ "paths": ["relatif.mp4"] })).unwrap()["isError"], true);
        assert_eq!(c.call("get_frame", &json!({})).unwrap()["content"][0]["text"], "pas de projet");
        assert_eq!(c.call("rm_rf", &json!({})).unwrap()["isError"], true);
        // A browser's request is not JSON: the window closes the connection without answering.
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, link.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut got = vec![];
        let n = s.read_to_end(&mut got).unwrap_or(0);
        assert_eq!(n, 0, "{}", String::from_utf8_lossy(&got));
        // No window at all.
        drop(mute);
        assert_eq!(Conn::open(&[mute_port]).err().as_deref(), Some(NOT_OPEN));
    }

    /// A picture of the montage comes back as a small JPEG of the asked width, taken inside the montage.
    #[test]
    fn frame_is_small_jpeg() {
        let mut p = Project::default();
        let mut t = crate::model::Title::new("Lien");
        t.background = [20, 40, 200, 255];
        p.tracks[1].clips.push(crate::model::Clip { id: 1, out: 2.0, title: Some(t), ..Default::default() });
        let (jpeg, w, h, at) = render_jpeg(&p, 5.0, 320).unwrap();
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF]);
        assert_eq!((w, h), (320, 180));
        assert!(at < 2.0, "{at}");
        assert!(jpeg.len() < 60_000, "{}", jpeg.len());
        let img = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        let blue = img.pixels().filter(|p| p[2] > 150 && p[0] < 90).count();
        assert!(blue > 300, "{blue}");
        assert!(render_jpeg(&Project::default(), 0.0, 320).unwrap_err().contains("vide"));
    }

    #[test]
    fn folders_expand_to_media() {
        let d = std::env::temp_dir().join(format!("raccord-lien-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sous")).unwrap();
        for f in ["b.MP4", "a.png", "notes.txt", "sous/c.mp4"] { std::fs::write(d.join(f), b"x").unwrap(); }
        let got = expand_paths(&[d.clone(), PathBuf::from(r"C:\x\y.mov")]);
        let names: Vec<String> = got.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["a.png", "b.MP4", "y.mov"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
