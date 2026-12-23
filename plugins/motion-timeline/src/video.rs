//! `video` tracks: validation, media lookup and the FFmpeg filtergraph.
use super::*;

pub const MAX_TRACKS: usize = 16;
pub const FORMATS: &str = "mov,matroska";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Contain,
    Cover,
    Fill,
}
/// One validated clip. Times are seconds, x and y are the clip centre in pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub file: PathBuf,
    pub start: f64,
    pub end: f64,
    pub trim_start: f64,
    pub trim_end: Option<f64>,
    pub rate: f64,
    pub volume: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub fit: Fit,
    /// The file has an audio stream and the track is not muted.
    pub audible: bool,
}

fn number(track: &V, key: &str) -> Result<Option<f64>> {
    match &track[key] {
        V::Null => Ok(None),
        v => v
            .as_f64()
            .map(Some)
            .with_context(|| format!("{key} must be a number")),
    }
}
fn bounded(track: &V, key: &str, default: f64, min: f64, max: f64) -> Result<f64> {
    let n = number(track, key)?.unwrap_or(default);
    ensure!((min..=max).contains(&n), "{key} must be {min} to {max}");
    Ok(n)
}
/// Every track may give `duration` instead of `end`. A trimmed video needs neither.
pub fn end(track: &V) -> Result<f64> {
    if let Some(end) = number(track, "end")? {
        return Ok(end);
    }
    let start = number(track, "start")?.context("Missing start")?;
    if let Some(duration) = number(track, "duration")? {
        return Ok(start + duration);
    }
    let trim_end = (track["type"] == "video")
        .then(|| number(track, "trimEnd"))
        .transpose()?
        .flatten()
        .context("Missing end or duration")?;
    let trim_start = number(track, "trimStart")?.unwrap_or(0.);
    let rate = number(track, "playbackRate")?.unwrap_or(1.);
    Ok(start + (trim_end - trim_start) / rate)
}

/// Checks everything except the media file. `size` supplies the default box.
pub fn parse(track: &V, size: (u64, u64)) -> Result<Clip> {
    ensure!(
        field(track, "artifactId").is_some() || field(track, "src").is_some(),
        "video needs artifactId or src"
    );
    let start = number(track, "start")?.context("Missing start")?;
    let end = end(track)?;
    ensure!(start >= 0. && end > start, "Invalid clip timing");
    let trim_start = bounded(track, "trimStart", 0., 0., 86400.)?;
    let trim_end = number(track, "trimEnd")?;
    ensure!(
        trim_end.is_none_or(|n| n > trim_start),
        "trimEnd must be after trimStart"
    );
    let muted = match &track["muted"] {
        V::Null => false,
        v => v.as_bool().context("muted must be true or false")?,
    };
    let volume = bounded(track, "volume", 1., 0., 1.)?;
    let (w, h) = (size.0 as f64, size.1 as f64);
    let scale = number(track, "scale")?.unwrap_or(1.);
    Ok(Clip {
        file: PathBuf::new(),
        start,
        end,
        trim_start,
        trim_end,
        rate: bounded(track, "playbackRate", 1., 0.0625, 16.)?,
        volume,
        x: number(track, "x")?.unwrap_or(w / 2.),
        y: number(track, "y")?.unwrap_or(h / 2.),
        width: bounded(track, "width", w, 0., 16384.)?,
        height: bounded(track, "height", h, 0., 16384.)?,
        scale_x: scale * number(track, "scaleX")?.unwrap_or(1.),
        scale_y: scale * number(track, "scaleY")?.unwrap_or(1.),
        rotation: number(track, "rotation")?.unwrap_or(0.),
        opacity: bounded(track, "opacity", 1., 0., 1.)?,
        fit: match &track["fit"] {
            V::Null => Fit::Contain,
            v => match v.as_str() {
                Some("contain") => Fit::Contain,
                Some("cover") => Fit::Cover,
                Some("fill") => Fit::Fill,
                _ => bail!("fit must be contain, cover or fill"),
            },
        },
        audible: !muted && volume > 0.,
    })
}

fn is_video(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "mp4" | "m4v" | "mov" | "webm"
        )
    })
}
/// A video anywhere in the Space, by relative path.
pub fn source(root: &Path, path: &str) -> Result<PathBuf> {
    ensure!(is_video(path), "src must be an mp4, m4v, mov or webm file");
    let file = existing(root, path).with_context(|| format!("Video not found: {path}"))?;
    ensure!(file.is_file(), "Expected video file");
    Ok(file)
}
/// A Canvas artifact. The path always comes from its filename, never from the
/// absolute path stored on the board.
fn artifact(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        id.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "Invalid artifactId"
    );
    let board = existing(root, "board.json")
        .and_then(|p| Ok(serde_json::from_slice::<V>(&fs::read(p)?)?))
        .unwrap_or(V::Null);
    let listed = board["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["id"] == id)
        .and_then(|a| field(a, "filename"))
        .map(str::to_owned);
    let name = match listed {
        Some(name) => name,
        // Asset files are named "<label>-<artifact id>.<ext>".
        None => fs::read_dir(existing(root, "assets")?)?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|name| {
                is_video(name)
                    && name.rsplit_once('.').is_some_and(|(stem, _)| {
                        stem == id || stem.strip_suffix(id).is_some_and(|s| s.ends_with('-'))
                    })
            })
            .with_context(|| format!("Video artifact not found: {id}"))?,
    };
    source(root, &format!("assets/{name}"))
}
/// Validates a track and finds its file. `artifactId` wins over `src`.
pub fn resolve(root: &Path, track: &V, size: (u64, u64)) -> Result<Clip> {
    let run = || -> Result<Clip> {
        let mut clip = parse(track, size)?;
        clip.file = match field(track, "artifactId") {
            Some(id) => artifact(root, id)?,
            None => source(root, field(track, "src").unwrap_or_default())?,
        };
        Ok(clip)
    };
    run().with_context(|| format!("Track {}", field(track, "id").unwrap_or("video")))
}

/// atempo stays clean within 0.5 to 2, so larger changes are chained.
fn atempo(mut rate: f64) -> String {
    let mut out = String::new();
    while rate < 0.5 {
        out += "atempo=0.5,";
        rate /= 0.5;
    }
    while rate > 2. {
        out += "atempo=2,";
        rate /= 2.;
    }
    if rate != 1. {
        out += &format!("atempo={rate},");
    }
    out
}

/// What FFmpeg has to do besides reading its inputs. Input 0 is the picture.
pub struct Plan<'a> {
    pub clips: &'a [Clip],
    /// Start, end and volume of the audio track, which is input 1.
    pub sound: Option<(f64, f64, f64)>,
    pub fps: u64,
    /// False when the pushed frames already contain the video tracks.
    pub draw: bool,
}
impl Plan<'_> {
    /// Returns the filtergraph and the labels to map. No audio gives no second label.
    pub fn graph(&self) -> (String, String, Option<String>) {
        let mut chains = vec![];
        let mut picture = "[0:v:0]".to_owned();
        let mut voices = vec![];
        if let Some((start, end, volume)) = self.sound {
            chains.push(format!(
                "[1:a:0]atrim=duration={},asetpts=PTS-STARTPTS,{}[a]",
                end - start,
                voice(volume, start)
            ));
            voices.push("[a]".to_owned());
        }
        let first = 1 + usize::from(self.sound.is_some());
        for (i, clip) in self.clips.iter().enumerate() {
            let input = first + i;
            if self.draw {
                if let Some(chain) = self.layer(clip) {
                    // RGB keeps odd offsets and colours exact until the final conversion.
                    chains.push(format!("[{input}:v:0]{chain}[c{i}]"));
                    chains.push(format!(
                        "{picture}[c{i}]overlay=x={}-overlay_w/2:y={}-overlay_h/2:format=gbrp:eof_action=pass:enable='gte(t,{})*lt(t,{})'[v{i}]",
                        clip.x,
                        clip.y,
                        clip.start - 1e-6,
                        clip.end - 1e-6
                    ));
                    picture = format!("[v{i}]");
                }
            }
            if clip.audible {
                let until = clip
                    .trim_end
                    .map(|n| format!(":end={n}"))
                    .unwrap_or_default();
                chains.push(format!(
                    "[{input}:a:0]atrim=start={s}{until},asetpts=PTS-{s}/TB,aresample=48000:async=1:first_pts=0,{}atrim=duration={},{}[a{i}]",
                    atempo(clip.rate),
                    clip.end - clip.start,
                    voice(clip.volume, clip.start),
                    s = clip.trim_start,
                ));
                voices.push(format!("[a{i}]"));
            }
        }
        let audio = (!voices.is_empty()).then(|| {
            chains.push(format!(
                "{}amix=inputs={}:duration=longest:normalize=0,apad[aout]",
                voices.concat(),
                voices.len()
            ));
            "[aout]".to_owned()
        });
        if picture == "[0:v:0]" {
            picture = "0:v:0".into(); // -map takes an untouched stream without brackets
        }
        (chains.join(";"), picture, audio)
    }
    /// Trim, retime, fit, flip, rotate and fade one clip. None when it has no area.
    fn layer(&self, c: &Clip) -> Option<String> {
        let w = (c.width * c.scale_x.abs()).round() as u64;
        let h = (c.height * c.scale_y.abs()).round() as u64;
        if w == 0 || h == 0 {
            return None;
        }
        let mut length = c.end - c.start;
        if let Some(end) = c.trim_end {
            length = length.min((end - c.trim_start) / c.rate);
        }
        // fps holds the frame shown at trimStart, which a plain trim would drop.
        let mut f = format!(
            "setpts=(PTS-{}/TB)/{},fps={}:start_time=0,trim=end={length},settb=AVTB,setpts=PTS+{}/TB,scale=iw*sar:ih,setsar=1,",
            c.trim_start, c.rate, self.fps, c.start
        );
        f += &match c.fit {
            Fit::Fill => format!("scale={w}:{h}"),
            Fit::Contain => format!("scale={w}:{h}:force_original_aspect_ratio=decrease"),
            Fit::Cover => {
                format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}")
            }
        };
        f += ",setsar=1,format=gbrap";
        if c.scale_x < 0. {
            f += ",hflip";
        }
        if c.scale_y < 0. {
            f += ",vflip";
        }
        if c.rotation % 360. != 0. {
            let a = c.rotation.to_radians();
            f += &format!(",format=rgba,rotate={a}:ow='rotw({a})':oh='roth({a})':c=black@0");
        }
        if c.opacity < 1. {
            f += &format!(",format=rgba,colorchannelmixer=aa={}", c.opacity);
        }
        Some(f)
    }
}
/// adelay leaves timestamps that amix cannot use, so they are counted again.
fn voice(volume: f64, start: f64) -> String {
    format!(
        "aresample=48000,aformat=channel_layouts=stereo,volume={volume},adelay={}:all=1,asetpts=N/SR/TB",
        (start * 1000.).round()
    )
}
