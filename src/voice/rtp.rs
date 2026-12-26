//! Transport média : chiffrement des paquets, découpe et réassemblage H264.
use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm,
};
use chacha20poly1305::XChaCha20Poly1305;
use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

pub const OPUS_PT: u8 = 120;
pub const H264_PT: u8 = 101;
pub const RTX_PT: u8 = 102;
const MTU: usize = 1150;

pub const MODES: [&str; 2] = ["aead_aes256_gcm_rtpsize", "aead_xchacha20_poly1305_rtpsize"];

enum Cipher {
    Aes(Box<Aes256Gcm>),
    XChaCha(XChaCha20Poly1305),
}
pub struct Crypto {
    cipher: Cipher,
    counter: u32,
}

#[derive(Debug, PartialEq)]
pub struct Packet {
    pub pt: u8,
    pub marker: bool,
    pub seq: u16,
    pub ts: u32,
    pub ssrc: u32,
    pub payload: Vec<u8>,
}

impl Crypto {
    pub fn new(mode: &str, key: &[u8]) -> Option<Self> {
        let cipher = match mode {
            m if m == MODES[0] => Cipher::Aes(Box::new(Aes256Gcm::new_from_slice(key).ok()?)),
            m if m == MODES[1] => Cipher::XChaCha(XChaCha20Poly1305::new_from_slice(key).ok()?),
            _ => return None,
        };
        Some(Self { cipher, counter: 0 })
    }

    /// `aad` reste lisible ; le compteur de 4 octets est ajouté à la fin.
    fn seal(&mut self, aad: &[u8], msg: &[u8]) -> Vec<u8> {
        self.counter = self.counter.wrapping_add(1);
        let suffix = self.counter.to_be_bytes();
        let mut nonce = [0u8; 24];
        nonce[..4].copy_from_slice(&suffix);
        let p = Payload { msg, aad };
        let body = match &self.cipher {
            Cipher::Aes(c) => c.encrypt(nonce[..12].into(), p),
            Cipher::XChaCha(c) => c.encrypt(nonce[..].into(), p),
        }
        .expect("chiffrement d'un paquet");
        [aad, &body, &suffix].concat()
    }
    fn open(&self, packet: &[u8], clear: usize) -> Option<Vec<u8>> {
        let end = packet.len().checked_sub(4).filter(|e| *e >= clear + 16)?;
        let mut nonce = [0u8; 24];
        nonce[..4].copy_from_slice(&packet[end..]);
        let p = Payload { msg: &packet[clear..end], aad: &packet[..clear] };
        match &self.cipher {
            Cipher::Aes(c) => c.decrypt(nonce[..12].into(), p),
            Cipher::XChaCha(c) => c.decrypt(nonce[..].into(), p),
        }
        .ok()
    }

    pub fn seal_rtp(&mut self, p: &Packet) -> Vec<u8> {
        let video = p.pt != OPUS_PT;
        let mut head = Vec::with_capacity(16);
        head.push(if video { 0x90 } else { 0x80 });
        head.push(p.pt | (p.marker as u8) << 7);
        head.extend(p.seq.to_be_bytes());
        head.extend(p.ts.to_be_bytes());
        head.extend(p.ssrc.to_be_bytes());
        if !video {
            return self.seal(&head, &p.payload);
        }
        // Extensions : playout-delay (6) à zéro, et identifiant de qualité « 100 ».
        head.extend([0xBE, 0xDE, 0, 2]);
        let rid = if p.pt == RTX_PT { 12 } else { 11 };
        let mut body = vec![6 << 4 | 2, 0, 0, 0, rid << 4 | 2, b'1', b'0', b'0'];
        body.extend(&p.payload);
        self.seal(&head, &body)
    }

    pub fn open_rtp(&self, raw: &[u8]) -> Option<Packet> {
        if raw.len() < 12 || raw[0] >> 6 != 2 {
            return None;
        }
        let (ext, pad) = (raw[0] & 0x10 != 0, raw[0] & 0x20 != 0);
        let mut clear = 12 + (raw[0] & 0x0F) as usize * 4;
        let mut ext_len = 0;
        if ext {
            let e = raw.get(clear..clear + 4)?;
            ext_len = u16::from_be_bytes([e[2], e[3]]) as usize * 4;
            clear += 4;
        }
        let mut payload = self.open(raw, clear)?;
        if ext_len > payload.len() {
            return None;
        }
        payload.drain(..ext_len);
        if pad {
            let n = *payload.last()? as usize;
            payload.truncate(payload.len().checked_sub(n)?);
        }
        Some(Packet {
            pt: raw[1] & 0x7F,
            marker: raw[1] & 0x80 != 0,
            seq: u16::from_be_bytes([raw[2], raw[3]]),
            ts: u32::from_be_bytes(raw[4..8].try_into().ok()?),
            ssrc: u32::from_be_bytes(raw[8..12].try_into().ok()?),
            payload,
        })
    }

    pub fn seal_rtcp(&mut self, kind: u8, count: u8, sender: u32, body: &[u8]) -> Vec<u8> {
        let words = (4 + body.len()) / 4;
        let mut head = vec![0x80 | count, kind, (words >> 8) as u8, words as u8];
        head.extend(sender.to_be_bytes());
        self.seal(&head, body)
    }
    /// Retours utiles d'un paquet RTCP composé.
    pub fn open_rtcp(&self, raw: &[u8]) -> Vec<Feedback> {
        let Some(body) = self.open(raw, 8) else { return vec![] };
        let all = [&raw[..8], &body].concat();
        let (mut rest, mut out) = (&all[..], vec![]);
        while rest.len() >= 8 {
            let len = (u16::from_be_bytes([rest[2], rest[3]]) as usize + 1) * 4;
            let Some(p) = rest.get(..len) else { break };
            match (p[1], p[0] & 0x1F) {
                (206, 1 | 4) => out.push(Feedback::Keyframe),
                (205, 1) if len >= 16 => {
                    for f in p[12..].chunks_exact(4) {
                        let (pid, mask) = (u16::from_be_bytes([f[0], f[1]]), u16::from_be_bytes([f[2], f[3]]));
                        out.push(Feedback::Lost(pid));
                        let more = (0..16).filter(|i| mask >> i & 1 == 1);
                        out.extend(more.map(|i| Feedback::Lost(pid.wrapping_add(i + 1))));
                    }
                }
                _ => {}
            }
            rest = &rest[len..];
        }
        out
    }
}

#[derive(Debug, PartialEq)]
pub enum Feedback {
    Keyframe,
    Lost(u16),
}

pub fn is_rtcp(raw: &[u8]) -> bool {
    raw.len() > 8 && raw[0] >> 6 == 2 && (200..=206).contains(&raw[1])
}

/// Unités NAL d'un flux Annex B, sans leurs marqueurs de début.
fn nals(frame: &[u8]) -> Vec<&[u8]> {
    let (mut starts, mut i) = (vec![], 0);
    while i + 3 <= frame.len() {
        if frame[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, s)| {
            let end = match starts.get(n + 1) {
                // Marqueur long : le zéro de tête n'appartient pas à l'unité.
                Some(e) if frame[e - 1] == 0 => e - 1,
                Some(e) => *e,
                None => frame.len(),
            };
            &frame[s + 3..end]
        })
        .filter(|n| !n.is_empty())
        .collect()
}
pub fn has_keyframe(frame: &[u8]) -> bool {
    nals(frame).iter().any(|n| n[0] & 0x1F == 5)
}

pub fn packetize(frame: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    for nal in nals(frame) {
        if nal.len() <= MTU {
            out.push(nal.to_vec());
            continue;
        }
        let (head, chunks) = (nal[0], nal[1..].chunks(MTU - 2));
        let last = chunks.len() - 1;
        for (i, c) in chunks.enumerate() {
            let flags = ((i == 0) as u8) << 7 | ((i == last) as u8) << 6;
            out.push([&[head & 0xE0 | 28, flags | head & 0x1F], c].concat());
        }
    }
    out
}

fn depacketize<'a>(payloads: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    const START: [u8; 4] = [0, 0, 0, 1];
    let mut out = vec![];
    for p in payloads.filter(|p| !p.is_empty()) {
        match p[0] & 0x1F {
            24 => {
                let mut r = &p[1..];
                while r.len() > 2 {
                    let n = u16::from_be_bytes([r[0], r[1]]) as usize;
                    let Some(nal) = r.get(2..2 + n) else { break };
                    out.extend(START);
                    out.extend(nal);
                    r = &r[2 + n..];
                }
            }
            28 if p.len() > 2 => {
                if p[1] & 0x80 != 0 {
                    out.extend(START);
                    out.push(p[0] & 0xE0 | p[1] & 0x1F);
                }
                out.extend(&p[2..]);
            }
            _ => {
                out.extend(START);
                out.extend(p);
            }
        }
    }
    out
}

/// Remet les paquets vidéo dans l'ordre et en ressort des images complètes.
#[derive(Default)]
pub struct Assembler {
    next: Option<u64>,
    newest: u64,
    pending: BTreeMap<u64, (bool, Vec<u8>)>,
    asked: HashMap<u64, Instant>,
    gap_since: Option<Instant>,
    /// Une image a été perdue : il faut en redemander une complète.
    pub need_key: bool,
}
impl Assembler {
    const PATIENCE: Duration = Duration::from_millis(250);

    pub fn push(&mut self, seq: u16, marker: bool, payload: Vec<u8>) -> Vec<Vec<u8>> {
        let ext = match self.next {
            None => {
                // Marge pour des paquets arrivés dans le désordre au début.
                let e = (1 << 20) + seq as u64;
                self.next = Some(e);
                self.newest = e;
                e
            }
            Some(_) => {
                let e = self.newest as i64 + seq.wrapping_sub(self.newest as u16) as i16 as i64;
                self.newest = self.newest.max(e as u64);
                e as u64
            }
        };
        if Some(ext) >= self.next {
            self.pending.insert(ext, (marker, payload));
        }
        self.drain()
    }

    fn drain(&mut self) -> Vec<Vec<u8>> {
        let mut out = vec![];
        while let Some(start) = self.next {
            let mut n = 0;
            let mut end = None;
            for (seq, (marker, _)) in &self.pending {
                if *seq != start + n {
                    break;
                }
                n += 1;
                if *marker {
                    end = Some(*seq);
                    break;
                }
            }
            let Some(end) = end else { break };
            let rest = self.pending.split_off(&(end + 1));
            let done = std::mem::replace(&mut self.pending, rest);
            self.next = Some(end + 1);
            let frame = depacketize(done.values().map(|p| &p.1[..]));
            if !frame.is_empty() {
                out.push(frame);
            }
        }
        self.gap_since = match self.missing().is_empty() {
            true => None,
            // Une image vient de passer : le trou restant est plus récent.
            false if !out.is_empty() => Some(Instant::now()),
            false => self.gap_since.or(Some(Instant::now())),
        };
        out
    }

    fn missing(&self) -> Vec<u64> {
        let (Some(a), Some((b, _))) = (self.next, self.pending.last_key_value()) else { return vec![] };
        (a..*b).filter(|s| !self.pending.contains_key(s)).take(64).collect()
    }

    /// À appeler régulièrement. Renvoie les paquets à redemander.
    pub fn tick(&mut self) -> Vec<u16> {
        if self.gap_since.is_some_and(|t| t.elapsed() > Self::PATIENCE) || self.pending.len() > 2000 {
            self.pending.clear();
            self.asked.clear();
            self.next = Some(self.newest + 1);
            self.gap_since = None;
            self.need_key = true;
            return vec![];
        }
        self.asked.retain(|_, t| t.elapsed() < Self::PATIENCE);
        let now = Instant::now();
        let ask: Vec<u64> = self.missing().into_iter().filter(|s| !self.asked.contains_key(s)).collect();
        self.asked.extend(ask.iter().map(|s| (*s, now)));
        ask.into_iter().map(|s| s as u16).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(size: usize) -> Vec<u8> {
        let mut f = vec![0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x65];
        f.extend((0..size).map(|i| (i % 250) as u8 + 2));
        f
    }

    #[test]
    fn packets_round_trip_in_both_modes() {
        for mode in MODES {
            let mut c = Crypto::new(mode, &[7; 32]).unwrap();
            for pt in [OPUS_PT, H264_PT] {
                let p = Packet { pt, marker: true, seq: 9, ts: 77, ssrc: 5, payload: vec![1, 2, 3] };
                let mut raw = c.seal_rtp(&p);
                assert!(!is_rtcp(&raw));
                assert_eq!(c.open_rtp(&raw).unwrap(), p);
                raw[3] ^= 1;
                assert!(c.open_rtp(&raw).is_none(), "en-tête falsifié accepté");
            }
            let raw = c.seal_rtcp(205, 1, 1, &[0, 0, 0, 2, 0, 10, 0, 0b101]);
            assert!(is_rtcp(&raw));
            assert_eq!(c.open_rtcp(&raw), [Feedback::Lost(10), Feedback::Lost(11), Feedback::Lost(13)]);
        }
    }

    #[test]
    fn video_survives_reordering_and_recovers_from_loss() {
        let f = frame(5000);
        let parts = packetize(&f);
        assert!(parts.len() > 4 && parts.iter().all(|p| p.len() <= MTU));
        let mut a = Assembler::default();
        let first = 65_534u16; // passe par le retour à zéro
        let mut order: Vec<usize> = (0..parts.len()).collect();
        order.swap(2, 3);
        let mut got = vec![];
        for i in order {
            got.extend(a.push(first.wrapping_add(i as u16), i == parts.len() - 1, parts[i].clone()));
        }
        assert_eq!(got, [f.clone()]);

        let base = first.wrapping_add(parts.len() as u16);
        for (i, p) in parts.iter().enumerate().filter(|(i, _)| *i != 1) {
            assert!(a.push(base.wrapping_add(i as u16), i == parts.len() - 1, p.clone()).is_empty());
        }
        assert_eq!(a.tick(), [base.wrapping_add(1)]);
        assert!(a.tick().is_empty(), "redemandé deux fois");
        assert_eq!(a.push(base.wrapping_add(1), false, parts[1].clone()), [f]);
    }
}
