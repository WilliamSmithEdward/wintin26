//! Streaming Telnet protocol codec and non-blocking TCP session transport
//! ported from `old-source/NET.C`.
//!
//! Fixes classic WinTin `NET.C` bugs:
//! - Infinite loop on escaped `IAC IAC` (`0xFF 0xFF`) in `telnet_read_buffer_mud`.
//! - Split Telnet IAC sequences across TCP chunk boundaries causing corrupt reads.
//! - `send(..., strlen(outtext), ...)` truncating IAC responses when option byte is 0x00.
//! - Full `IAC SB ... IAC SE` subnegotiation state machine (with TTYPE & NAWS support).
//! - Tracks server `IAC WILL ECHO` / `IAC WONT ECHO` for proper password masking!

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const IAC: u8 = 255;
pub const DONT: u8 = 254;
pub const DO: u8 = 253;
pub const WONT: u8 = 252;
pub const WILL: u8 = 251;
pub const SB: u8 = 250;
pub const GA: u8 = 249;
pub const SE: u8 = 240;
pub const EOR: u8 = 239;

pub const OPT_ECHO: u8 = 1;
pub const OPT_SGA: u8 = 3;
pub const OPT_TTYPE: u8 = 24;
pub const OPT_NAWS: u8 = 31;
pub const OPT_EOR: u8 = 25;

/// Telnet negotiation events emitted while decoding an incoming byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelnetEvent {
    /// Decoded application data bytes ready for the MUD text pipeline.
    Data(Vec<u8>),
    /// Outbound Telnet negotiation bytes to send back to the server.
    SendRaw(Vec<u8>),
    /// Server toggled remote echo (`WILL ECHO` => `true`, hide local password input).
    ServerEcho(bool),
    /// Server sent `IAC GA` or `IAC EOR` (explicit prompt boundary).
    PromptSignal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodecState {
    Normal,
    Iac,
    Negotiate(u8),
    Subneg,
    SubnegIac,
}

/// Stateful streaming Telnet IAC decoder safe across arbitrary TCP packet splits.
#[derive(Debug, Clone)]
pub struct TelnetCodec {
    state: CodecState,
    subneg_buf: Vec<u8>,
    pub server_echo: bool,
    pub naws_enabled: bool,
    pub terminal_cols: u16,
    pub terminal_rows: u16,
    pub terminal_type: String,
}

impl Default for TelnetCodec {
    fn default() -> Self {
        Self {
            state: CodecState::Normal,
            subneg_buf: Vec::new(),
            server_echo: false,
            naws_enabled: false,
            terminal_cols: 80,
            terminal_rows: 24,
            terminal_type: "WINTIN26".to_string(),
        }
    }
}

impl TelnetCodec {
    /// Feed raw incoming TCP bytes and return decoded events (data + replies + state changes).
    pub fn process_bytes(&mut self, input: &[u8]) -> Vec<TelnetEvent> {
        let mut events = Vec::new();
        let mut data_buf = Vec::with_capacity(input.len());

        let flush_data = |buf: &mut Vec<u8>, events: &mut Vec<TelnetEvent>| {
            if !buf.is_empty() {
                events.push(TelnetEvent::Data(std::mem::take(buf)));
            }
        };

        for &b in input {
            match self.state {
                CodecState::Normal => {
                    if b == IAC {
                        self.state = CodecState::Iac;
                    } else if b == 0 {
                        // NUL byte: ignore (standard Telnet NVT padding after CR).
                    } else {
                        data_buf.push(b);
                    }
                }
                CodecState::Iac => match b {
                    IAC => {
                        // Escaped literal 0xFF byte!
                        data_buf.push(IAC);
                        self.state = CodecState::Normal;
                    }
                    WILL | WONT | DO | DONT => {
                        self.state = CodecState::Negotiate(b);
                    }
                    SB => {
                        self.subneg_buf.clear();
                        self.state = CodecState::Subneg;
                    }
                    GA | EOR => {
                        flush_data(&mut data_buf, &mut events);
                        events.push(TelnetEvent::PromptSignal);
                        self.state = CodecState::Normal;
                    }
                    _ => {
                        // Other 2-byte IAC commands (NOP, DM, BRK, IP, AO, AYT, EC, EL).
                        self.state = CodecState::Normal;
                    }
                },
                CodecState::Negotiate(cmd) => {
                    let reply = self.handle_negotiation(cmd, b, &mut events);
                    if !reply.is_empty() {
                        events.push(TelnetEvent::SendRaw(reply));
                    }
                    self.state = CodecState::Normal;
                }
                CodecState::Subneg => {
                    if b == IAC {
                        self.state = CodecState::SubnegIac;
                    } else if self.subneg_buf.len() < 4096 {
                        self.subneg_buf.push(b);
                    }
                }
                CodecState::SubnegIac => {
                    if b == SE {
                        let reply = self.handle_subnegotiation();
                        if !reply.is_empty() {
                            events.push(TelnetEvent::SendRaw(reply));
                        }
                        self.subneg_buf.clear();
                        self.state = CodecState::Normal;
                    } else if b == IAC {
                        if self.subneg_buf.len() < 4096 {
                            self.subneg_buf.push(IAC);
                        }
                        self.state = CodecState::Subneg;
                    } else {
                        self.subneg_buf.clear();
                        self.state = CodecState::Normal;
                    }
                }
            }
        }

        flush_data(&mut data_buf, &mut events);
        events
    }

    fn handle_negotiation(&mut self, cmd: u8, opt: u8, events: &mut Vec<TelnetEvent>) -> Vec<u8> {
        match cmd {
            WILL => match opt {
                OPT_ECHO => {
                    self.server_echo = true;
                    events.push(TelnetEvent::ServerEcho(true));
                    vec![IAC, DO, OPT_ECHO]
                }
                OPT_SGA | OPT_EOR => vec![IAC, DO, opt],
                // Faithful default from NET.C: decline unknown WILL with DONT.
                _ => vec![IAC, DONT, opt],
            },
            WONT => {
                if opt == OPT_ECHO && self.server_echo {
                    self.server_echo = false;
                    events.push(TelnetEvent::ServerEcho(false));
                }
                vec![IAC, DONT, opt]
            }
            DO => match opt {
                OPT_TTYPE => vec![IAC, WILL, OPT_TTYPE],
                OPT_NAWS => {
                    self.naws_enabled = true;
                    let mut reply = vec![IAC, WILL, OPT_NAWS];
                    reply.extend_from_slice(&self.encode_naws(self.terminal_cols, self.terminal_rows));
                    reply
                }
                // Faithful default from NET.C: decline unknown DO with WONT.
                _ => vec![IAC, WONT, opt],
            },
            DONT => {
                if opt == OPT_NAWS {
                    self.naws_enabled = false;
                }
                vec![IAC, WONT, opt]
            }
            _ => Vec::new(),
        }
    }

    fn handle_subnegotiation(&self) -> Vec<u8> {
        // IAC SB TTYPE SEND(1) IAC SE -> IAC SB TTYPE IS(0) <term> IAC SE
        if self.subneg_buf.len() >= 2 && self.subneg_buf[0] == OPT_TTYPE && self.subneg_buf[1] == 1
        {
            let mut reply = Vec::with_capacity(self.terminal_type.len() + 6);
            reply.extend_from_slice(&[IAC, SB, OPT_TTYPE, 0]);
            reply.extend_from_slice(self.terminal_type.as_bytes());
            reply.extend_from_slice(&[IAC, SE]);
            return reply;
        }
        Vec::new()
    }

    /// Encode a Telnet NAWS (window size) subnegotiation packet, escaping any `0xFF` bytes.
    pub fn encode_naws(&self, cols: u16, rows: u16) -> Vec<u8> {
        let mut out = vec![IAC, SB, OPT_NAWS];
        for byte in [
            (cols >> 8) as u8,
            (cols & 0xff) as u8,
            (rows >> 8) as u8,
            (rows & 0xff) as u8,
        ] {
            out.push(byte);
            if byte == IAC {
                out.push(IAC);
            }
        }
        out.extend_from_slice(&[IAC, SE]);
        out
    }

    /// Escape outgoing application bytes (`0xFF` -> `0xFF 0xFF`).
    pub fn escape_outbound(data: &[u8]) -> Vec<u8> {
        if !data.contains(&IAC) {
            return data.to_vec();
        }
        let mut out = Vec::with_capacity(data.len() + 8);
        for &b in data {
            out.push(b);
            if b == IAC {
                out.push(IAC);
            }
        }
        out
    }
}

/// Message sent from a background TCP socket reader to the UI/engine loop.
#[derive(Debug, Clone)]
pub enum NetMessage {
    Connected { session_name: String },
    Data { session_name: String, bytes: Vec<u8> },
    Disconnected { session_name: String, reason: String },
    Error { session_name: String, message: String },
}

/// Live TCP connection handle backed by dedicated non-blocking reader and writer threads.
pub struct TcpTransport {
    socket: TcpStream,
    write_tx: Option<Sender<Vec<u8>>>,
    _reader_thread: Option<JoinHandle<()>>,
    _writer_thread: Option<JoinHandle<()>>,
}

impl TcpTransport {
    /// Connect to `host:port` with a 10-second timeout, set `TCP_NODELAY`, and
    /// spawn a background reader thread forwarding bytes to `tx`.
    pub fn connect(
        session_name: String,
        host: &str,
        port: u16,
        tx: Sender<NetMessage>,
        on_wake: Option<Box<dyn Fn() + Send + 'static>>,
    ) -> io::Result<Self> {
        let addrs: Vec<_> = (host, port).to_socket_addrs()?.collect();
        if addrs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                format!("Could not resolve host '{host}'"),
            ));
        }

        let mut last_err = None;
        let mut connected = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
                Ok(stream) => {
                    connected = Some(stream);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }

        let stream = match connected {
            Some(s) => s,
            None => {
                return Err(last_err.unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::ConnectionRefused, "Connection failed")
                }))
            }
        };

        let _ = stream.set_nodelay(true);
        let mut reader = stream.try_clone()?;
        let mut writer = stream.try_clone()?;
        // Bound blocking writes so a blackholed/stalled TCP socket can never deadlock `close()`.
        let _ = writer.set_write_timeout(Some(Duration::from_millis(500)));

        let (write_tx, write_rx) = mpsc::channel::<Vec<u8>>();
        let writer_name = session_name.clone();
        let writer_thread = thread::Builder::new()
            .name(format!("wintin-tx-{writer_name}"))
            .spawn(move || {
                while let Ok(mut batch) = write_rx.recv() {
                    // Coalesce any commands queued back-to-back into a single TCP_NODELAY write.
                    while let Ok(more) = write_rx.try_recv() {
                        batch.extend_from_slice(&more);
                    }
                    if writer.write_all(&batch).is_err() {
                        break;
                    }
                }
            })?;

        let reader_name = session_name.clone();
        let reader_thread = thread::Builder::new()
            .name(format!("wintin-net-{reader_name}"))
            .spawn(move || {
                let mut buf = [0u8; 16_384];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => {
                            let _ = tx.send(NetMessage::Disconnected {
                                session_name: reader_name,
                                reason: "Remote host closed the connection.".to_string(),
                            });
                            if let Some(wake) = &on_wake {
                                wake();
                            }
                            break;
                        }
                        Ok(n) => {
                            if tx
                                .send(NetMessage::Data {
                                    session_name: reader_name.clone(),
                                    bytes: buf[..n].to_vec(),
                                })
                                .is_err()
                            {
                                break;
                            }
                            if let Some(wake) = &on_wake {
                                wake();
                            }
                        }
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        Err(err) => {
                            let _ = tx.send(NetMessage::Disconnected {
                                session_name: reader_name,
                                reason: err.to_string(),
                            });
                            if let Some(wake) = &on_wake {
                                wake();
                            }
                            break;
                        }
                    }
                }
            })?;

        Ok(Self {
            socket: stream,
            write_tx: Some(write_tx),
            _reader_thread: Some(reader_thread),
            _writer_thread: Some(writer_thread),
        })
    }

    pub fn send_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        let tx = self
            .write_tx
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "TCP writer closed"))?;
        tx.send(bytes.to_vec())
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "TCP writer closed"))
    }

    pub fn send_line(&mut self, line: &str) -> io::Result<()> {
        let tx = self
            .write_tx
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "TCP writer closed"))?;
        let raw = line.as_bytes();
        let payload = if raw.contains(&IAC) {
            let mut escaped = TelnetCodec::escape_outbound(raw);
            escaped.extend_from_slice(b"\r\n");
            escaped
        } else {
            let mut buf = Vec::with_capacity(raw.len() + 2);
            buf.extend_from_slice(raw);
            buf.extend_from_slice(b"\r\n");
            buf
        };
        tx.send(payload)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "TCP writer closed"))
    }

    pub fn close(&mut self) {
        // Drop the writer channel first so any already-queued commands (e.g. `quit`)
        // flush to the socket before shutting down the connection.
        self.write_tx.take();
        if let Some(h) = self._writer_thread.take() {
            let _ = h.join();
        }
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

/// Helper channel pair for managing asynchronous network events across sessions.
pub fn net_channel() -> (Sender<NetMessage>, Receiver<NetMessage>) {
    mpsc::channel()
}
