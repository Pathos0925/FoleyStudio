//! The live link to Blender (the SoundScrub add-on): a TCP server on this computer only.
//!
//! One JSON object per line, both ways, each with a `"type"`. Blender connects (SoundScrub's
//! "Connect to FoleyStudio"); a new connection replaces the old one. Reading and writing run on
//! their own threads, so a slow Blender never holds up the window.
//!
//! Blender → FoleyStudio: `hello` (the file, frame rate, range), `scene` (what speakers can
//! follow, and the speakers it has), `frame` (its frame and whether it plays), `applied` (after
//! taking our speakers). FoleyStudio → Blender: `hello`, `frame`, `play`, `pause`, `audio`
//! (which program plays the sound), `speakers` (the speakers to have), `clear`.

use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;
use serde_json::Value;

pub const DEFAULT_PORT: u16 = 7837;

pub enum LinkEvent {
    Connected,
    Disconnected,
    Message(Value),
}

pub struct Link {
    pub port: u16,
    events: Receiver<LinkEvent>,
    out: Sender<(u64, String)>,
    /// Which connection is current: messages queued for an older one are dropped.
    generation: Arc<AtomicU64>,
    connected: Arc<AtomicBool>,
    stream: Arc<Mutex<Option<TcpStream>>>,
}

impl Link {
    /// Listens on 127.0.0.1:`port`. Fails if the port is taken.
    pub fn start(port: u16, repaint: Arc<dyn Fn() + Send + Sync>) -> Result<Link, String> {
        let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
        let (ev_tx, events) = unbounded::<LinkEvent>();
        let (out, out_rx) = unbounded::<(u64, String)>();
        let generation = Arc::new(AtomicU64::new(0));
        let connected = Arc::new(AtomicBool::new(false));
        let stream: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));

        // Writer: sends queued lines to the current connection.
        {
            let (stream, generation) = (stream.clone(), generation.clone());
            std::thread::Builder::new()
                .name("link-writer".into())
                .spawn(move || {
                    for (gen, line) in out_rx {
                        if gen != generation.load(Ordering::SeqCst) {
                            continue;
                        }
                        let s = stream.lock().as_ref().and_then(|s| s.try_clone().ok());
                        if let Some(mut s) = s {
                            if s.write_all(line.as_bytes()).and_then(|_| s.write_all(b"\n")).is_err() {
                                let _ = s.shutdown(Shutdown::Both); // the reader notices and reports it
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }

        // Acceptor: each connection gets a reader thread; a new one replaces the old.
        {
            let (stream, generation, connected) = (stream.clone(), generation.clone(), connected.clone());
            std::thread::Builder::new()
                .name("link-accept".into())
                .spawn(move || {
                    for conn in listener.incoming() {
                        let Ok(conn) = conn else { continue };
                        let _ = conn.set_nodelay(true);
                        let gen = generation.fetch_add(1, Ordering::SeqCst) + 1;
                        if let Some(old) = stream.lock().replace(conn.try_clone().expect("clone socket")) {
                            let _ = old.shutdown(Shutdown::Both);
                        }
                        connected.store(true, Ordering::SeqCst);
                        let _ = ev_tx.send(LinkEvent::Connected);
                        repaint();
                        let (ev_tx, repaint, generation, connected) = (ev_tx.clone(), repaint.clone(), generation.clone(), connected.clone());
                        std::thread::spawn(move || {
                            let reader = BufReader::new(conn);
                            for line in reader.lines() {
                                let Ok(line) = line else { break };
                                if generation.load(Ordering::SeqCst) != gen {
                                    return; // replaced by a newer connection
                                }
                                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                                    let _ = ev_tx.send(LinkEvent::Message(v));
                                    repaint();
                                }
                            }
                            if generation.load(Ordering::SeqCst) == gen {
                                connected.store(false, Ordering::SeqCst);
                                let _ = ev_tx.send(LinkEvent::Disconnected);
                                repaint();
                            }
                        });
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        Ok(Link { port, events, out, generation, connected, stream })
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    /// Queues a message for Blender (dropped when nothing is connected).
    pub fn send(&self, msg: &Value) {
        if self.is_connected() {
            let _ = self.out.send((self.generation.load(Ordering::SeqCst), msg.to_string()));
        }
    }

    pub fn poll(&self) -> Vec<LinkEvent> {
        self.events.try_iter().collect()
    }

    /// Drops the connection (Blender can connect again).
    pub fn disconnect(&self) {
        if let Some(s) = self.stream.lock().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for(link: &Link, mut want: impl FnMut(&LinkEvent) -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(3) {
            for e in link.poll() {
                if want(&e) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn lines_go_both_ways_and_a_new_connection_replaces_the_old() {
        let link = Link::start(DEFAULT_PORT + 101, Arc::new(|| {})).unwrap();
        let mut a = TcpStream::connect(("127.0.0.1", link.port)).unwrap();
        assert!(wait_for(&link, |e| matches!(e, LinkEvent::Connected)));
        a.write_all(b"{\"type\":\"frame\",\"frame\":12}\n").unwrap();
        assert!(wait_for(&link, |e| matches!(e, LinkEvent::Message(v) if v["frame"] == 12)));
        link.send(&serde_json::json!({"type": "play"}));
        let mut line = String::new();
        BufReader::new(a.try_clone().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "{\"type\":\"play\"}");
        // A second Blender takes over; the first is cut off.
        let _b = TcpStream::connect(("127.0.0.1", link.port)).unwrap();
        assert!(wait_for(&link, |e| matches!(e, LinkEvent::Connected)));
        let mut buf = String::new();
        a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert_eq!(BufReader::new(a).read_line(&mut buf).unwrap_or(0), 0, "old connection closed");
        assert!(link.is_connected());
    }
}
