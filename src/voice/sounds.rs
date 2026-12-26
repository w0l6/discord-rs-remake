//! Sons du soundboard : Discord n'envoie que leur numéro, chaque application les joue.
use super::{audio, Hub};
use crate::model::{id, Id};
use serde_json::Value;
use std::{collections::HashMap, io::Cursor, sync::Arc};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions,
    probe::Hint,
};

type Clip = Arc<Vec<f32>>;
#[derive(Default, Clone)]
pub struct Sounds(Arc<tokio::sync::Mutex<HashMap<Id, Clip>>>);

/// Aucun son du soundboard n'approche cette taille.
const MAX_BYTES: usize = 4 << 20;
const MAX_SECONDS: usize = 10;

impl Sounds {
    pub fn play(&self, hub: Arc<Hub>, d: &Value) {
        let (user, sound) = (id(&d["user_id"]), id(&d["sound_id"]));
        if sound == 0 || !hub.wants_sound(user) {
            return;
        }
        let volume = d["sound_volume"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        let cache = self.0.clone();
        tokio::spawn(async move {
            let known = cache.lock().await.get(&sound).cloned();
            let clip = match known {
                Some(c) => c,
                None => match fetch(sound).await {
                    Ok(c) => {
                        cache.lock().await.insert(sound, c.clone());
                        c
                    }
                    Err(e) => return crate::journal::log(&format!("soundboard : {e}")),
                },
            };
            hub.mixer.lock().unwrap().play(user, clip, volume);
        });
    }
}

async fn fetch(sound: Id) -> Result<Clip, String> {
    let url = format!("https://cdn.discordapp.com/soundboard-sounds/{sound}");
    let text = |e: reqwest::Error| e.without_url().to_string();
    let r = reqwest::get(url).await.and_then(|r| r.error_for_status()).map_err(text)?;
    if r.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return Err("fichier trop gros".into());
    }
    let bytes = r.bytes().await.map_err(text)?.to_vec();
    tokio::task::spawn_blocking(move || decode(bytes)).await.map_err(|e| e.to_string())?.map(Arc::new)
}

/// MP3 ou Ogg vers stéréo 48 kHz.
fn decode(bytes: Vec<u8>) -> Result<Vec<f32>, String> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(&Hint::new(), source, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| e.to_string())?
        .format;
    let track = format.default_track().ok_or("aucune piste")?.clone();
    let mut dec = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut out = vec![];
    let mut rs = None;
    while let Ok(p) = format.next_packet() {
        if p.track_id() != track.id || out.len() > audio::RATE as usize * 2 * MAX_SECONDS {
            continue;
        }
        // Une trame abîmée ne gâche pas tout le son.
        let Ok(b) = dec.decode(&p) else { continue };
        let (spec, ch) = (*b.spec(), b.spec().channels.count().max(1));
        let mut pcm = SampleBuffer::<f32>::new(b.capacity() as u64, spec);
        pcm.copy_interleaved_ref(b);
        let rs = rs.get_or_insert_with(|| audio::Resampler::<2>::new(spec.rate, audio::RATE));
        for f in pcm.samples().chunks_exact(ch) {
            rs.push([f[0], f[1.min(ch - 1)]], |s| out.extend(s));
        }
    }
    if out.is_empty() {
        return Err("format non reconnu".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vrai son par défaut de Discord. `cargo test -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn real_sound() {
        let c = fetch(1).await.unwrap();
        let peak = c.iter().fold(0f32, |m, s| m.max(s.abs()));
        println!("{:.2} s, crête {peak:.2}", c.len() as f32 / 96_000.0);
        assert!(c.len() > 20_000 && peak > 0.05);
    }
    #[test]
    fn garbage_is_refused() {
        assert!(decode(vec![7; 5000]).is_err());
    }
}
