use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

// ============================================================================
// BLOC TANK 3D — NATIVE RUST HTTP + WEBSOCKET MULTIPLAYER BACKEND
// Zero external dependencies, TCP_NODELAY, multi-threaded room relay (RFC 6455)
// ============================================================================

use std::time::{SystemTime, UNIX_EPOCH};

type Rooms = Arc<Mutex<HashMap<String, Vec<(u64, TcpStream)>>>>;
type MatchQueue = Arc<Mutex<Option<(String, u64)>>>;

#[derive(Clone)]
struct LbEntry {
    name: String,
    primary: i64,
    metric: String,
    detail: String,
    ts: u64,
}

type Leaderboard = Arc<Mutex<HashMap<String, Vec<LbEntry>>>>;

const LB_MODES: [&str; 5] = ["standard", "conquest", "duel", "br", "infinite"];

fn sanitize_field(s: &str, max_len: usize) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n' | '"' | '\\' | '<' | '>'))
        .take(max_len)
        .collect::<String>()
        .trim()
        .to_string()
}

fn load_leaderboard(path: &PathBuf) -> HashMap<String, Vec<LbEntry>> {
    let mut map: HashMap<String, Vec<LbEntry>> = HashMap::new();
    for m in LB_MODES {
        map.insert(m.to_string(), Vec::new());
    }
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() >= 6 && LB_MODES.contains(&cols[0]) {
                if let (Ok(primary), Ok(ts)) = (cols[2].parse::<i64>(), cols[5].parse::<u64>()) {
                    map.entry(cols[0].to_string()).or_default().push(LbEntry {
                        name: cols[1].to_string(),
                        primary,
                        metric: cols[3].to_string(),
                        detail: cols[4].to_string(),
                        ts,
                    });
                }
            }
        }
    }
    for list in map.values_mut() {
        list.sort_by(|a, b| b.primary.cmp(&a.primary).then_with(|| a.ts.cmp(&b.ts)));
        list.truncate(20);
    }
    map
}

fn save_leaderboard(path: &PathBuf, map: &HashMap<String, Vec<LbEntry>>) {
    let mut out = String::new();
    for m in LB_MODES {
        if let Some(list) = map.get(m) {
            for e in list {
                out.push_str(&format!("{m}\t{}\t{}\t{}\t{}\t{}\n", e.name, e.primary, e.metric, e.detail, e.ts));
            }
        }
    }
    let _ = fs::write(path, out);
}

fn leaderboard_to_json(map: &HashMap<String, Vec<LbEntry>>) -> String {
    let mut out = String::from("{");
    for (mi, m) in LB_MODES.iter().enumerate() {
        if mi > 0 { out.push(','); }
        out.push_str(&format!("\"{m}\":["));
        if let Some(list) = map.get(*m) {
            for (i, e) in list.iter().enumerate() {
                if i > 0 { out.push(','); }
                out.push_str(&format!(
                    "{{\"name\":\"{}\",\"primary\":{},\"metric\":\"{}\",\"detail\":\"{}\",\"ts\":{}}}",
                    e.name, e.primary, e.metric, e.detail, e.ts
                ));
            }
        }
        out.push(']');
    }
    out.push('}');
    out
}

fn extract_json_str(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let idx = body.find(&pat)? + pat.len();
    let rest = body[idx..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn extract_json_i64(body: &str, key: &str) -> Option<i64> {
    let pat = format!("\"{key}\"");
    let idx = body.find(&pat)? + pat.len();
    let rest = body[idx..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| *c == '-' || c.is_ascii_digit())
        .collect();
    num.parse::<i64>().ok()
}

#[derive(Clone)]
struct Account {
    email: String,
    pseudo: String,
    salt: String,
    pass_hash: String,
    save_b64: String,
}

type Accounts = Arc<Mutex<HashMap<String, Account>>>;
type Sessions = Arc<Mutex<HashMap<String, String>>>;

fn sanitize_email(s: &str) -> String {
    s.trim().to_ascii_lowercase().chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '-' | '+'))
        .take(80)
        .collect()
}

fn is_valid_email(s: &str) -> bool {
    if s.len() < 5 || s.len() > 80 { return false; }
    let Some((local, dom)) = s.split_once('@') else { return false; };
    !local.is_empty() && dom.len() >= 3 && dom.contains('.') && !dom.starts_with('.') && !dom.ends_with('.')
}

fn sanitize_b64(s: &str, max_len: usize) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_'))
        .take(max_len)
        .collect()
}

fn load_accounts(path: &PathBuf) -> HashMap<String, Account> {
    let mut map = HashMap::new();
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() >= 5 {
                let email = cols[0].to_string();
                map.insert(email.clone(), Account {
                    email,
                    pseudo: cols[1].to_string(),
                    salt: cols[2].to_string(),
                    pass_hash: cols[3].to_string(),
                    save_b64: cols[4].to_string(),
                });
            }
        }
    }
    map
}

fn save_accounts(path: &PathBuf, map: &HashMap<String, Account>) {
    let mut out = String::new();
    for a in map.values() {
        out.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", a.email, a.pseudo, a.salt, a.pass_hash, a.save_b64));
    }
    let _ = fs::write(path, out);
}

fn load_sessions(path: &PathBuf) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            if let Some((tok, email)) = line.split_once('\t') {
                if !tok.is_empty() && !email.is_empty() {
                    map.insert(tok.to_string(), email.to_string());
                }
            }
        }
    }
    map
}

fn save_sessions(path: &PathBuf, map: &HashMap<String, String>) {
    let mut out = String::new();
    for (tok, email) in map.iter() {
        out.push_str(&format!("{tok}\t{email}\n"));
    }
    let _ = fs::write(path, out);
}

fn write_json_resp(stream: &mut TcpStream, status: &str, json: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        json.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(json.as_bytes());
}

fn main() {
    let bind = env::args().nth(1).unwrap_or_else(|| "127.0.0.1:8080".to_string());
    let root = env::args().nth(2).unwrap_or_else(|| ".".to_string());
    let root_path = Arc::new(PathBuf::from(root));
    let lb_path = Arc::new(root_path.join("leaderboard.tsv"));
    let acc_path = Arc::new(root_path.join("accounts.tsv"));
    let ses_path = Arc::new(root_path.join("sessions.tsv"));
    let leaderboard: Leaderboard = Arc::new(Mutex::new(load_leaderboard(&lb_path)));
    let accounts: Accounts = Arc::new(Mutex::new(load_accounts(&acc_path)));
    let sessions: Sessions = Arc::new(Mutex::new(load_sessions(&ses_path)));
    let rooms: Rooms = Arc::new(Mutex::new(HashMap::new()));
    let match_queue: MatchQueue = Arc::new(Mutex::new(None));
    let next_id = Arc::new(Mutex::new(1u64));

    let listener = TcpListener::bind(&bind).expect("Failed to bind Rust server");
    println!("BLOC TANK 3D Rust backend listening on http://{bind} (root: {})", root_path.display());

    for incoming in listener.incoming() {
        let Ok(stream) = incoming else { continue };
        let _ = stream.set_nodelay(true);
        let root_c = Arc::clone(&root_path);
        let lb_path_c = Arc::clone(&lb_path);
        let lb_c = Arc::clone(&leaderboard);
        let acc_path_c = Arc::clone(&acc_path);
        let acc_c = Arc::clone(&accounts);
        let ses_path_c = Arc::clone(&ses_path);
        let ses_c = Arc::clone(&sessions);
        let rooms_c = Arc::clone(&rooms);
        let mq_c = Arc::clone(&match_queue);
        let id_c = Arc::clone(&next_id);
        thread::spawn(move || handle_client(stream, root_c, lb_path_c, lb_c, acc_path_c, acc_c, ses_path_c, ses_c, rooms_c, mq_c, id_c));
    }
}

fn send_ws_text(stream: &mut TcpStream, text: &str) -> bool {
    let frame = build_ws_frame(0x1, text.as_bytes());
    stream.write_all(&frame).is_ok()
}

#[allow(clippy::too_many_arguments)]
fn handle_client(
    mut stream: TcpStream,
    root: Arc<PathBuf>,
    lb_path: Arc<PathBuf>,
    leaderboard: Leaderboard,
    acc_path: Arc<PathBuf>,
    accounts: Accounts,
    ses_path: Arc<PathBuf>,
    sessions: Sessions,
    rooms: Rooms,
    match_queue: MatchQueue,
    next_id: Arc<Mutex<u64>>,
) {
    let Ok(cloned) = stream.try_clone() else { return };
    let mut reader = BufReader::new(cloned);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let raw_path = parts[1];

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // WebSocket upgrade for low-latency multiplayer rooms & 1v1 matchmaking:
    //   /ws?room=DUEL_XXXXXX  (private 1v1 room by code)
    //   /ws?matchmake=1v1     (instant random stranger 1v1 matchmaking)
    if raw_path.starts_with("/ws") {
        if let Some(ws_key) = headers.get("sec-websocket-key") {
            let accept = ws_accept_key(ws_key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if stream.write_all(resp.as_bytes()).is_ok() {
                let client_id = {
                    let mut g = next_id.lock().unwrap();
                    let id = *g;
                    *g += 1;
                    id
                };

                let is_qm = raw_path.contains("matchmake=1v1");
                let mut room = raw_path
                    .split_once("room=")
                    .map(|(_, r)| r.split('&').next().unwrap_or("default").to_string())
                    .unwrap_or_else(|| "default".to_string());

                if is_qm {
                    let mut paired = false;
                    let mut mq = match_queue.lock().unwrap();
                    if let Some((wait_room, wait_id)) = mq.take() {
                        let mut map = rooms.lock().unwrap();
                        if let Some(peers) = map.get_mut(&wait_room) {
                            if peers.len() == 1 && peers[0].0 == wait_id {
                                let host_msg = format!(r#"{{"t":"qm_matched","role":"host","room":"{wait_room}"}}"#);
                                if send_ws_text(&mut peers[0].1, &host_msg) {
                                    if let Ok(mut w) = stream.try_clone() {
                                        let guest_msg = format!(r#"{{"t":"qm_matched","role":"guest","room":"{wait_room}"}}"#);
                                        let _ = send_ws_text(&mut w, &guest_msg);
                                        peers.push((client_id, w));
                                        room = wait_room;
                                        paired = true;
                                    }
                                } else {
                                    map.remove(&wait_room);
                                }
                            }
                        }
                    }
                    if !paired {
                        room = format!("QM_{client_id}");
                        if let Ok(mut w) = stream.try_clone() {
                            let wait_msg = format!(r#"{{"t":"qm_waiting","role":"host","room":"{room}"}}"#);
                            let _ = send_ws_text(&mut w, &wait_msg);
                            rooms.lock().unwrap().entry(room.clone()).or_default().push((client_id, w));
                            *mq = Some((room.clone(), client_id));
                        }
                    }
                } else {
                    let is_duel_room = room.starts_with("DUEL_");
                    let mut map = rooms.lock().unwrap();
                    let entry = map.entry(room.clone()).or_default();
                    if is_duel_room && entry.len() >= 2 {
                        let _ = send_ws_text(&mut stream, r#"{"t":"room_full"}"#);
                        return;
                    }
                    let role = if entry.is_empty() { "host" } else { "guest" };
                    if let Ok(mut writer) = stream.try_clone() {
                        let peers_now = entry.len() + 1;
                        let info = format!(r#"{{"t":"room_info","role":"{role}","peers":{peers_now},"room":"{room}"}}"#);
                        let _ = send_ws_text(&mut writer, &info);
                        if is_duel_room && !entry.is_empty() {
                            let _ = send_ws_text(&mut entry[0].1, r#"{"t":"peer_joined","peers":2}"#);
                        }
                        entry.push((client_id, writer));
                    }
                }

                ws_loop(reader, client_id, &room, &rooms);

                // Clean up disconnected client from matchmaking queue & room
                if let Ok(mut mq) = match_queue.lock() {
                    if let Some((_, wid)) = mq.as_ref() {
                        if *wid == client_id {
                            *mq = None;
                        }
                    }
                }
                if let Ok(mut map) = rooms.lock() {
                    if let Some(list) = map.get_mut(&room) {
                        list.retain(|(id, _)| *id != client_id);
                        for (_, peer) in list.iter_mut() {
                            let _ = send_ws_text(peer, r#"{"t":"peer_left"}"#);
                        }
                        if list.is_empty() {
                            map.remove(&room);
                        }
                    }
                }
            }
        }
        return;
    }

    // Global per-mode Leaderboard REST API: GET / POST /api/leaderboard
    let clean_path = raw_path.split('?').next().unwrap_or("/");
    if clean_path == "/api/leaderboard" {
        if method == "OPTIONS" {
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n");
            return;
        }
        if method == "POST" {
            let content_len: usize = headers
                .get("content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
                .min(4096);
            let mut body_buf = vec![0u8; content_len];
            if content_len > 0 && reader.read_exact(&mut body_buf).is_ok() {
                if let Ok(body) = String::from_utf8(body_buf) {
                    let mode = extract_json_str(&body, "mode").unwrap_or_default();
                    if LB_MODES.contains(&mode.as_str()) {
                        let name = {
                            let s = sanitize_field(&extract_json_str(&body, "name").unwrap_or_default(), 20);
                            if s.is_empty() { "Commandant".to_string() } else { s }
                        };
                        let primary = extract_json_i64(&body, "primary").unwrap_or(0);
                        let metric = sanitize_field(&extract_json_str(&body, "metric").unwrap_or_default(), 24);
                        let detail = sanitize_field(&extract_json_str(&body, "detail").unwrap_or_default(), 64);
                        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                        if let Ok(mut map) = leaderboard.lock() {
                            let list = map.entry(mode).or_default();
                            list.push(LbEntry { name, primary, metric, detail, ts });
                            list.sort_by(|a, b| b.primary.cmp(&a.primary).then_with(|| a.ts.cmp(&b.ts)));
                            list.truncate(20);
                            save_leaderboard(&lb_path, &map);
                        }
                    }
                }
            }
        }
        let json = {
            let map = leaderboard.lock().unwrap();
            leaderboard_to_json(&map)
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            json.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(json.as_bytes());
        return;
    }

    // Email Account & Cloud Save REST API: /api/auth/{register,login,me,save,logout}
    if clean_path.starts_with("/api/auth/") {
        if method == "OPTIONS" {
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nConnection: close\r\n\r\n");
            return;
        }
        let read_body = |rdr: &mut BufReader<TcpStream>, hdrs: &HashMap<String, String>| -> String {
            let len: usize = hdrs.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0).min(65536);
            if len == 0 { return String::new(); }
            let mut buf = vec![0u8; len];
            if rdr.read_exact(&mut buf).is_ok() { String::from_utf8(buf).unwrap_or_default() } else { String::new() }
        };
        let bearer_token = headers
            .get("authorization")
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        if clean_path == "/api/auth/register" && method == "POST" {
            let body = read_body(&mut reader, &headers);
            let email = sanitize_email(&extract_json_str(&body, "email").unwrap_or_default());
            let password = extract_json_str(&body, "password").unwrap_or_default();
            let pseudo_raw = sanitize_field(&extract_json_str(&body, "pseudo").unwrap_or_default(), 18);
            let pseudo = if pseudo_raw.is_empty() {
                email.split('@').next().unwrap_or("Commandant").chars().take(18).collect()
            } else {
                pseudo_raw
            };
            let save_b64 = sanitize_b64(&extract_json_str(&body, "save").unwrap_or_default(), 48000);
            if !is_valid_email(&email) {
                write_json_resp(&mut stream, "400 Bad Request", r#"{"ok":false,"error":"Adresse e-mail invalide."}"#);
                return;
            }
            if password.len() < 4 || password.len() > 100 {
                write_json_resp(&mut stream, "400 Bad Request", r#"{"ok":false,"error":"Le mot de passe doit contenir au moins 4 caractères."}"#);
                return;
            }
            let salt = random_hex(16);
            let pass_hash = hash_password(&salt, &password);
            {
                let mut accs = accounts.lock().unwrap();
                if accs.contains_key(&email) {
                    write_json_resp(&mut stream, "409 Conflict", r#"{"ok":false,"error":"Un compte existe déjà avec cette adresse e-mail."}"#);
                    return;
                }
                accs.insert(email.clone(), Account {
                    email: email.clone(),
                    pseudo: pseudo.clone(),
                    salt,
                    pass_hash,
                    save_b64: save_b64.clone(),
                });
                save_accounts(&acc_path, &accs);
            }
            let token = random_hex(24);
            {
                let mut sess = sessions.lock().unwrap();
                sess.insert(token.clone(), email.clone());
                save_sessions(&ses_path, &sess);
            }
            let resp = format!(
                "{{\"ok\":true,\"token\":\"{token}\",\"email\":\"{email}\",\"pseudo\":\"{pseudo}\",\"save\":\"{save_b64}\"}}"
            );
            write_json_resp(&mut stream, "200 OK", &resp);
            return;
        }

        if clean_path == "/api/auth/login" && method == "POST" {
            let body = read_body(&mut reader, &headers);
            let email = sanitize_email(&extract_json_str(&body, "email").unwrap_or_default());
            let password = extract_json_str(&body, "password").unwrap_or_default();
            let acc_opt = { accounts.lock().unwrap().get(&email).cloned() };
            let Some(acc) = acc_opt else {
                write_json_resp(&mut stream, "401 Unauthorized", r#"{"ok":false,"error":"E-mail ou mot de passe incorrect."}"#);
                return;
            };
            if hash_password(&acc.salt, &password) != acc.pass_hash {
                write_json_resp(&mut stream, "401 Unauthorized", r#"{"ok":false,"error":"E-mail ou mot de passe incorrect."}"#);
                return;
            }
            let token = random_hex(24);
            {
                let mut sess = sessions.lock().unwrap();
                sess.insert(token.clone(), acc.email.clone());
                save_sessions(&ses_path, &sess);
            }
            let resp = format!(
                "{{\"ok\":true,\"token\":\"{token}\",\"email\":\"{}\",\"pseudo\":\"{}\",\"save\":\"{}\"}}",
                acc.email, acc.pseudo, acc.save_b64
            );
            write_json_resp(&mut stream, "200 OK", &resp);
            return;
        }

        if clean_path == "/api/auth/me" && method == "GET" {
            let email_opt = { sessions.lock().unwrap().get(&bearer_token).cloned() };
            if let Some(email) = email_opt {
                if let Some(acc) = accounts.lock().unwrap().get(&email).cloned() {
                    let resp = format!(
                        "{{\"ok\":true,\"email\":\"{}\",\"pseudo\":\"{}\",\"save\":\"{}\"}}",
                        acc.email, acc.pseudo, acc.save_b64
                    );
                    write_json_resp(&mut stream, "200 OK", &resp);
                    return;
                }
            }
            write_json_resp(&mut stream, "401 Unauthorized", r#"{"ok":false,"error":"Session expirée."}"#);
            return;
        }

        if clean_path == "/api/auth/save" && method == "POST" {
            let email_opt = { sessions.lock().unwrap().get(&bearer_token).cloned() };
            let Some(email) = email_opt else {
                write_json_resp(&mut stream, "401 Unauthorized", r#"{"ok":false,"error":"Non connecté."}"#);
                return;
            };
            let body = read_body(&mut reader, &headers);
            let pseudo_raw = sanitize_field(&extract_json_str(&body, "pseudo").unwrap_or_default(), 18);
            let save_b64 = sanitize_b64(&extract_json_str(&body, "save").unwrap_or_default(), 48000);
            {
                let mut accs = accounts.lock().unwrap();
                if let Some(acc) = accs.get_mut(&email) {
                    if !pseudo_raw.is_empty() { acc.pseudo = pseudo_raw; }
                    if !save_b64.is_empty() { acc.save_b64 = save_b64; }
                    save_accounts(&acc_path, &accs);
                }
            }
            write_json_resp(&mut stream, "200 OK", r#"{"ok":true}"#);
            return;
        }

        if clean_path == "/api/auth/logout" && method == "POST" {
            if !bearer_token.is_empty() {
                let mut sess = sessions.lock().unwrap();
                if sess.remove(&bearer_token).is_some() {
                    save_sessions(&ses_path, &sess);
                }
            }
            write_json_resp(&mut stream, "200 OK", r#"{"ok":true}"#);
            return;
        }

        write_json_resp(&mut stream, "404 Not Found", r#"{"ok":false,"error":"Route inconnue."}"#);
        return;
    }

    // Static file HTTP handler
    let rel = clean_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "voxel-tank.html" } else { rel };
    if rel.contains("..") {
        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        return;
    }
    let full = root.join(rel);
    match fs::read(&full) {
        Ok(bytes) => {
            let mime = match full.extension().and_then(|e| e.to_str()).unwrap_or("") {
                "html" => "text/html; charset=utf-8",
                "js" => "application/javascript; charset=utf-8",
                "wasm" => "application/wasm",
                "json" => "application/json; charset=utf-8",
                "png" => "image/png",
                "css" => "text/css; charset=utf-8",
                _ => "application/octet-stream",
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&bytes);
        }
        Err(_) => {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found");
        }
    }
}

fn ws_loop<R: Read>(mut reader: R, sender_id: u64, room: &str, rooms: &Rooms) {
    let mut header = [0u8; 2];
    loop {
        if reader.read_exact(&mut header).is_err() {
            break;
        }
        let opcode = header[0] & 0x0f;
        if opcode == 0x8 {
            break; // Close frame
        }
        let masked = (header[1] & 0x80) != 0;
        let mut len = (header[1] & 0x7f) as u64;
        if len == 126 {
            let mut ext = [0u8; 2];
            if reader.read_exact(&mut ext).is_err() { break; }
            len = u16::from_be_bytes(ext) as u64;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            if reader.read_exact(&mut ext).is_err() { break; }
            len = u64::from_be_bytes(ext);
        }
        if len > 256 * 1024 {
            break; // Safety cap
        }
        let mut mask = [0u8; 4];
        if masked && reader.read_exact(&mut mask).is_err() {
            break;
        }
        let mut payload = vec![0u8; len as usize];
        if reader.read_exact(&mut payload).is_err() {
            break;
        }
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        if opcode == 0x1 || opcode == 0x2 {
            let frame = build_ws_frame(opcode, &payload);
            if let Ok(mut map) = rooms.lock() {
                if let Some(peers) = map.get_mut(room) {
                    peers.retain_mut(|(id, s)| {
                        if *id == sender_id {
                            return true;
                        }
                        s.write_all(&frame).is_ok()
                    });
                }
            }
        }
    }
}

fn build_ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | opcode);
    let len = payload.len();
    if len < 126 {
        out.push(len as u8);
    } else if len <= 65535 {
        out.push(126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

fn ws_accept_key(key: &str) -> String {
    let mut data = key.as_bytes().to_vec();
    data.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let digest = sha1(&data);
    base64_encode(&digest)
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let (mut h0, mut h1, mut h2, mut h3, mut h4): (u32, u32, u32, u32, u32) = (
        0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0,
    );

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]);
        }
        for i in 16..80 {
            w[i] = (w[i-3] ^ w[i-8] ^ w[i-14] ^ w[i-16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let tmp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(w[i]);
            e = d; d = c; c = b.rotate_left(30); b = a; a = tmp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, h) in [h0, h1, h2, h3, h4].iter().enumerate() {
        out[i*4..i*4+4].copy_from_slice(&h.to_be_bytes());
    }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn random_hex(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return hex_encode(&buf);
        }
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut seed = nanos.to_le_bytes().to_vec();
    seed.extend_from_slice(b"bloc-tank-fallback-rng");
    let mut out = Vec::with_capacity(num_bytes);
    while out.len() < num_bytes {
        let h = sha256(&seed);
        out.extend_from_slice(&h);
        seed = h.to_vec();
    }
    hex_encode(&out[..num_bytes])
}

fn hash_password(salt: &str, password: &str) -> String {
    let mut acc = format!("{salt}:{password}:bloc-tank-3d-v1").into_bytes();
    let mut digest = sha256(&acc);
    for _ in 0..4000 {
        acc.clear();
        acc.extend_from_slice(&digest);
        acc.extend_from_slice(salt.as_bytes());
        digest = sha256(&acc);
    }
    hex_encode(&digest)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]);
        }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (i, v) in [a, b, c, d, e, f, g, hh].iter().enumerate() { h[i] = h[i].wrapping_add(*v); }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() { out[i*4..i*4+4].copy_from_slice(&v.to_be_bytes()); }
    out
}
