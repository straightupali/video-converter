//! Everything that talks to ffmpeg. No UI code here.

use std::{
    collections::VecDeque,
    ffi::OsString,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

#[derive(Clone, Copy, PartialEq)]
enum Video {
    H264,
    Vp9,
    Mpeg4,
    Wmv2,
    Mpeg2,
    Theora,
    Gif,
    None,
}

pub struct Format {
    pub ext: &'static str,
    pub about: &'static str,
    /// Shown when hovering: where it plays, when to pick it, what to watch out for.
    pub help: &'static str,
    muxer: &'static str,
    video: Video,
    /// ffmpeg audio encoder options. Empty = the format has no sound.
    audio: &'static [&'static str],
    /// Codecs that can go into this format untouched. Kept to what players really open.
    copy_video: &'static [&'static str],
    copy_audio: &'static [&'static str],
}

impl Format {
    pub fn audio_only(&self) -> bool {
        self.video == Video::None
    }
}

const AAC: &[&str] = &["aac", "-b:a", "192k"];
const MP3: &[&str] = &["libmp3lame", "-q:a", "2", "-ac", "2"];
const OPUS: &[&str] = &["libopus", "-b:a", "160k", "-af", "aformat=channel_layouts=7.1|5.1|stereo|mono"];

#[rustfmt::skip]
pub const FORMATS: &[Format] = &[
    Format { ext: "mp4", about: "plays everywhere", help: "The safe choice. Plays on phones, computers, TVs, websites and social apps. Pick this if you are not sure.",
        muxer: "mp4", video: Video::H264, audio: AAC,
        copy_video: &["h264", "hevc", "av1", "mpeg4"], copy_audio: &["aac", "mp3", "ac3", "eac3"] },
    Format { ext: "mkv", about: "keeps every track", help: "Holds many sound tracks and subtitles in one file, so it is popular for films. Some TVs, phones and editing apps cannot open it.",
        muxer: "matroska", video: Video::H264, audio: AAC,
        copy_video: &["h264", "hevc", "av1", "vp8", "vp9", "mpeg4", "mpeg2video", "mpeg1video", "mjpeg", "prores", "theora", "ffv1"],
        copy_audio: &["aac", "mp3", "ac3", "eac3", "dts", "truehd", "opus", "vorbis", "flac", "alac", "mp2", "pcm_s16le", "pcm_s24le"] },
    Format { ext: "mov", about: "Apple, video editors", help: "Apple's format. Good for iPhone, Mac and editing apps such as Premiere or Final Cut. For sharing with others, MP4 is safer.",
        muxer: "mov", video: Video::H264, audio: AAC,
        copy_video: &["h264", "hevc", "mpeg4", "prores", "mjpeg", "dnxhd"], copy_audio: &["aac", "mp3", "ac3", "alac", "pcm_s16le", "pcm_s24le"] },
    Format { ext: "webm", about: "websites", help: "Made for web pages. Small files that play in modern browsers. Takes much longer to make, and older TVs and players may not open it.",
        muxer: "webm", video: Video::Vp9, audio: OPUS,
        copy_video: &["vp8", "vp9", "av1"], copy_audio: &["opus", "vorbis"] },
    Format { ext: "avi", about: "old players", help: "A format from the 1990s. Only pick it for an old player or program that asks for it. Files are bigger than MP4 for the same picture.",
        muxer: "avi", video: Video::Mpeg4, audio: MP3,
        copy_video: &["mpeg4", "mjpeg", "msmpeg4v3", "msmpeg4v2"], copy_audio: &["mp3", "ac3", "mp2", "pcm_s16le"] },
    Format { ext: "wmv", about: "old Windows", help: "Microsoft's old format. Only pick it for old Windows programs or old PowerPoint versions. Phones and Macs often cannot open it.",
        muxer: "asf", video: Video::Wmv2, audio: &["wmav2", "-b:a", "192k", "-ac", "2", "-ar", "48000"],
        copy_video: &["wmv1", "wmv2", "wmv3", "vc1"], copy_audio: &["wmav1", "wmav2", "wmapro"] },
    Format { ext: "m4v", about: "iTunes, Apple TV", help: "MP4 with Apple's file ending. Pick it for iTunes and Apple TV libraries. Everywhere else, MP4 is the better name.",
        muxer: "mp4", video: Video::H264, audio: AAC,
        copy_video: &["h264", "hevc", "mpeg4"], copy_audio: &["aac", "ac3"] },
    Format { ext: "flv", about: "Flash, streaming", help: "From the days of Flash. Browsers no longer play it. Only pick it for a streaming or older tool that asks for it.",
        muxer: "flv", video: Video::H264, audio: AAC,
        copy_video: &["h264", "flv1"], copy_audio: &["aac", "mp3"] },
    Format { ext: "ts", about: "TV, broadcast", help: "Used by TV recorders and live streams. The file still plays if it gets cut off halfway. Many phones and apps do not open it.",
        muxer: "mpegts", video: Video::H264, audio: AAC,
        copy_video: &["h264", "hevc", "mpeg2video"], copy_audio: &["aac", "mp3", "ac3", "eac3", "mp2"] },
    Format { ext: "mpg", about: "DVD-era players", help: "The format of the DVD age. Pick it for old DVD players, TVs and car screens. Files are large for the picture you get.",
        muxer: "mpeg", video: Video::Mpeg2, audio: &["mp2", "-b:a", "192k", "-ac", "2", "-ar", "48000"],
        copy_video: &["mpeg2video", "mpeg1video"], copy_audio: &["mp2", "ac3"] },
    Format { ext: "3gp", about: "old phones", help: "For mobile phones from before smartphones. Any newer phone should get MP4.",
        muxer: "3gp", video: Video::H264, audio: &["aac", "-b:a", "128k", "-ac", "2"],
        copy_video: &["h264", "h263", "mpeg4"], copy_audio: &["aac", "amr_nb"] },
    Format { ext: "ogv", about: "open web video", help: "A free, open format used by some wikis and Linux programs. WEBM is its modern replacement.",
        muxer: "ogg", video: Video::Theora, audio: &["libvorbis", "-q:a", "6"],
        copy_video: &["theora"], copy_audio: &["vorbis", "opus"] },
    Format { ext: "gif", about: "animation, no sound", help: "A silent picture that moves and loops, for chats and web pages. Files get huge fast, so use it for clips under about 10 seconds.",
        muxer: "gif", video: Video::Gif, audio: &[], copy_video: &[], copy_audio: &[] },
    Format { ext: "mp3", about: "sound only", help: "Saves only the sound. Plays on everything, with a tiny loss in quality.",
        muxer: "mp3", video: Video::None, audio: MP3, copy_video: &[], copy_audio: &["mp3"] },
    Format { ext: "m4a", about: "sound only, Apple", help: "Saves only the sound. Often an exact copy of the video's own sound, so nothing is lost. Plays on phones and in most apps.",
        muxer: "ipod", video: Video::None, audio: AAC, copy_video: &[], copy_audio: &["aac", "alac"] },
    Format { ext: "wav", about: "sound only, uncompressed", help: "Saves only the sound, uncompressed. Best for editing music or voice. Large: about 11 MB for each minute.",
        muxer: "wav", video: Video::None, audio: &["pcm_s16le"], copy_video: &[], copy_audio: &["pcm_s16le"] },
];

#[derive(Clone, Copy, PartialEq)]
pub enum Quality {
    /// Copy the streams when the format allows it, otherwise re-encode at high quality.
    Original,
    High,
    Medium,
    Small,
}

impl Quality {
    fn pick<T>(self, high: T, medium: T, small: T) -> T {
        match self {
            Quality::Original | Quality::High => high,
            Quality::Medium => medium,
            Quality::Small => small,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub format: &'static Format,
    pub quality: Quality,
    pub gpu: bool,
    /// Remove light noise and sharpen a little.
    pub enhance: bool,
    /// Double the frame rate with generated in-between frames.
    pub smooth: bool,
}

#[derive(Default, Debug)]
pub struct Info {
    pub duration: Option<f64>,
    pub video: Option<VideoInfo>,
    /// (index among the audio streams, codec), only the ones ffmpeg can read.
    audio: Vec<(usize, String)>,
    subs: Vec<String>,
}

#[derive(Default, Debug)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// 0 = unknown
    pub fps: f64,
    rotated: bool,
    /// The HDR transfer curve, if the video is HDR.
    hdr: Option<String>,
}

fn command(program: &str) -> Command {
    // Windows looks next to our own exe before PATH, so a bundled ffmpeg.exe also works.
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    c
}

pub fn ffmpeg_installed() -> bool {
    ["ffmpeg", "ffprobe"].iter().all(|p| command(p).arg("-version").output().is_ok_and(|o| o.status.success()))
}

/// Encoders can be listed but not work on this PC, so really encode a few frames.
pub fn gpu_works() -> bool {
    command("ffmpeg")
        .args("-v error -f lavfi -i testsrc2=s=640x360:d=0.2 -vf format=nv12 -c:v h264_mf -hw_encoding 1 -f null -".split(' '))
        .output()
        .is_ok_and(|o| o.status.success())
}

const VULKAN: &[&str] = &["-init_hw_device", "vulkan=vk:NVIDIA", "-filter_hw_device", "vk"];

/// Can the graphics card make in-between frames? Without it the processor does the same job many times slower.
/// Slow on the first call; `SMOOTH_ON_GPU.get()` never waits.
pub static SMOOTH_ON_GPU: OnceLock<bool> = OnceLock::new();
pub fn smooth_on_gpu() -> bool {
    *SMOOTH_ON_GPU.get_or_init(|| {
        command("ffmpeg")
            .args(["-v", "error"])
            .args(VULKAN)
            .args("-f lavfi -i testsrc2=s=640x360:r=25:d=0.4 -vf format=nv12,hwupload,fruc_vulkan=fps=50,hwdownload,format=nv12 -f null -".split(' '))
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

pub fn probe(path: &Path) -> Result<Info, String> {
    let out = command("ffprobe")
        .args(["-v", "error", "-of", "compact", "-show_entries"])
        .arg("stream=codec_type,codec_name,width,height,avg_frame_rate,color_transfer:stream_disposition=attached_pic:stream_side_data=rotation:format=duration")
        .arg(path)
        .output()
        .map_err(|e| format!("Could not start ffprobe: {e}"))?;
    if !out.status.success() {
        return Err("Not a video, or the file is damaged".into());
    }
    let info = parse_probe(&String::from_utf8_lossy(&out.stdout));
    if info.video.is_none() && info.audio.is_empty() {
        return Err("No video or sound in this file".into());
    }
    Ok(info)
}

fn parse_probe(text: &str) -> Info {
    let mut info = Info::default();
    let mut audio_index = 0;
    for line in text.lines() {
        let get = |key: &str| line.split('|').find_map(|f| f.strip_prefix(key)?.strip_prefix('=')).unwrap_or("");
        if line.starts_with("format|") {
            info.duration = get("duration").parse().ok().filter(|d| *d > 0.0);
            continue;
        }
        let codec = get("codec_name").to_owned();
        match get("codec_type") {
            "video" if info.video.is_none() && get("disposition:attached_pic") != "1" => {
                let transfer = get("color_transfer");
                info.video = Some(VideoInfo {
                    codec,
                    width: get("width").parse().unwrap_or(0),
                    height: get("height").parse().unwrap_or(0),
                    fps: get("avg_frame_rate").split_once('/').map_or(0.0, |(n, d)| {
                        let fps: f64 = n.parse().unwrap_or(0.0) / d.parse().unwrap_or(1.0);
                        if fps.is_finite() { fps } else { 0.0 }
                    }),
                    rotated: line.split('|').any(|f| f.contains("rotation=") && !f.ends_with("rotation=0")),
                    hdr: ["arib-std-b67", "smpte2084"].contains(&transfer).then(|| transfer.to_owned()),
                });
            }
            "audio" => {
                // iPhones add a spatial audio track ffmpeg cannot read; skip it, the normal one is there too.
                if !codec.is_empty() && codec != "unknown" {
                    info.audio.push((audio_index, codec));
                }
                audio_index += 1;
            }
            "subtitle" => info.subs.push(codec),
            _ => {}
        }
    }
    info
}

pub struct Plan {
    args: Vec<String>,
    /// Picture filters, empty when the picture is copied.
    filter: String,
    /// What happens to the video, in words for the user, and the longer explanation.
    pub summary: String,
    pub help: &'static str,
    copies_anything: bool,
    subs_dropped: bool,
}

/// The frame rate "smoother motion" would give, or None if it does not apply.
fn smooth_rate(v: &VideoInfo, s: Settings) -> Option<&'static str> {
    if !s.smooth || matches!(s.format.video, Video::Gif | Video::None) || !(1.0..31.0).contains(&v.fps) {
        return None;
    }
    // Phones record 29.8 or so. Exact standard rates keep every player and format happy.
    let near = |(fps, _): &&(f64, &str)| ((fps - v.fps).abs() * 1000.0) as u32;
    const RATES: &[(f64, &str)] = &[
        (5.0, "10"), (10.0, "20"), (12.0, "24"), (12.5, "25"), (15.0, "30"), (20.0, "40"),
        (23.976, "48000/1001"), (24.0, "48"), (25.0, "50"), (29.97, "60000/1001"), (30.0, "60"),
    ];
    RATES.iter().min_by_key(near).map(|r| r.1)
}

/// Moments (in seconds) between the last frame of one shot and the first frame of the next.
type Cut = (f64, f64);

/// `gpu_cuts`: make in-between frames on the graphics card, holding still at these cuts. None = use the processor.
/// `safe`: the second try after a failure. Copies nothing and stays off the graphics card.
pub fn plan(info: &Info, s: Settings, gpu_cuts: Option<&[Cut]>, safe: bool) -> Result<Plan, String> {
    let f = s.format;
    let copy_ok = !safe && s.quality == Quality::Original;
    let mut args: Vec<String> = vec![];
    let mut add = |list: &[&str]| args.extend(list.iter().map(|a| a.to_string()));
    let mov_family = ["mp4", "mov", "m4v", "3gp"].contains(&f.ext);

    let mut copy_video = false;
    let mut filter = String::new();
    let mut extras = String::new();
    if !f.audio_only() {
        let v = info.video.as_ref().ok_or("This file has sound but no video")?;
        // Only the MP4 family reliably stores "this video is rotated"; elsewhere it would play sideways.
        let smooth = smooth_rate(v, s);
        let untouched = !s.enhance && smooth.is_none();
        copy_video = copy_ok && untouched && f.copy_video.contains(&v.codec.as_str()) && (!v.rotated || mov_family);
        add(&["-map", "0:V:0"]);
        if copy_video {
            add(&["-c:v", "copy"]);
            if v.codec == "hevc" && mov_family {
                add(&["-tag:v", "hvc1"]); // Apple players refuse the default tag
            }
        } else {
            let gpu = s.gpu && !safe && f.video == Video::H264;
            filter = picture_filter(v, s, smooth, gpu_cuts, gpu);
            encode_video(&mut add, s, gpu);
        }
        if s.enhance {
            extras += ", enhanced";
        }
        if smooth.is_some() {
            extras += &format!(", {:.0} fps instead of {:.0}", v.fps * 2.0, v.fps);
        } else if s.smooth && v.fps >= 31.0 {
            extras += &format!(", already smooth at {:.0} fps", v.fps);
        }
        if mov_family {
            add(&["-movflags", "+faststart"]);
        }
    }

    let one_track = f.audio_only() || f.ext == "flv";
    let audio = &info.audio[..if one_track { info.audio.len().min(1) } else { info.audio.len() }];
    if f.audio_only() && audio.is_empty() {
        return Err("This video has no sound".into());
    }
    let copy_audio = copy_ok && audio.iter().all(|(_, c)| f.copy_audio.contains(&c.as_str()));
    if !f.audio.is_empty() && !audio.is_empty() {
        for (i, _) in audio {
            add(&["-map", &format!("0:a:{i}")]);
        }
        add(&["-c:a"]);
        add(if copy_audio { &["copy"] } else { f.audio });
    }

    let mut subs_dropped = false;
    let mut kept = 0;
    for (i, codec) in info.subs.iter().enumerate().filter(|_| !f.audio_only()) {
        let is_text = ["subrip", "ass", "ssa", "webvtt", "mov_text", "text"].contains(&codec.as_str());
        let target = match f.ext {
            "mp4" | "m4v" | "mov" if is_text => "mov_text",
            "webm" if is_text => "webvtt",
            "mkv" if codec == "mov_text" => "srt",
            "mkv" if is_text || ["hdmv_pgs_subtitle", "dvd_subtitle"].contains(&codec.as_str()) => "copy",
            _ => {
                subs_dropped = true;
                continue;
            }
        };
        add(&["-map", &format!("0:s:{i}"), &format!("-c:s:{kept}"), target]);
        kept += 1;
    }

    add(&["-f", f.muxer]);
    let (what, help) = match (copy_video || f.audio_only(), copy_audio) {
        (true, true) => ("no quality loss", "Everything is copied exactly as it is into the new file. This takes seconds."),
        (true, false) if !f.audio_only() => (
            "picture unchanged, sound re-encoded",
            "The picture is copied exactly. The sound has to be rebuilt because this format cannot hold the original kind.",
        ),
        _ => (
            "re-encoded",
            "The video is rebuilt for the new format or for your settings. This takes longer and can lose a little quality.",
        ),
    };
    Ok(Plan {
        args,
        filter,
        summary: format!("{what}{extras}"),
        help,
        copies_anything: copy_video || (copy_audio && !audio.is_empty()),
        subs_dropped,
    })
}

/// Everything done to the picture, in order.
fn picture_filter(v: &VideoInfo, s: Settings, smooth: Option<&str>, gpu_cuts: Option<&[Cut]>, gpu: bool) -> String {
    let gif = s.format.video == Video::Gif;
    let mut steps: Vec<String> = vec![];
    if let Some(curve) = &v.hdr {
        // Without this, HDR phone videos come out grey and washed out.
        steps.push(format!(
            "zscale=tin={curve}:pin=bt2020:min=bt2020nc:t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,\
             tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv"
        ));
    }
    if !gif {
        // Encoders need even sizes and 8-bit 4:2:0 for normal players to open the result.
        steps.push("scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p".into());
    }
    if s.enhance {
        // Stronger settings smear around moving things, or wash out small coloured details (the second number).
        steps.push("hqdn3d=1.5:0.5:4:4".into());
    }
    if let Some(rate) = smooth {
        steps.push(match gpu_cuts {
            None => format!("tpad=stop_mode=clone:stop=1,minterpolate=fps={rate}"), // without the extra frame it drops the ending
            Some(cuts) => {
                // Finer grids take twice as long and measured no closer to real frames.
                let make = format!("format=nv12,hwupload,fruc_vulkan=fps={rate}:grid=4,hwdownload,format=nv12,format=yuv420p");
                // The card would melt two shots into each other at a cut, so show the last real frame there.
                let mut held: Vec<_> = cuts.iter().map(|(a, b)| format!("between(t,{a:.4},{:.4})", b - 0.002)).collect();
                // ffmpeg refuses more than about 100 terms in a row, so nest them in pairs: ((a+b)+(c+d))
                while held.len() > 1 {
                    held = held.chunks(2).map(|p| if let [a, b] = p { format!("({a}+{b})") } else { p[0].clone() }).collect();
                }
                match held.pop() {
                    Some(when) => format!("split[a][b];[a]{make}[m];[m][b]overlay=enable='{when}'"),
                    None => make,
                }
            }
        });
    }
    if s.enhance {
        // Sharpens edges only, and only brightness. Plain sharpening (unsharp) made grainy videos grainier.
        steps.push("smartblur=lr=1.6:ls=-0.6:lt=-20:cr=0.1:cs=0:ct=0".into());
    }
    if gif {
        // shortcut: one palette per frame keeps memory flat but files bigger; use two passes if size matters.
        let (fps, width) = s.quality.pick((20, 800), (15, 640), (10, 400));
        steps.push(format!(
            "fps={fps},scale='min({width},iw)':-1:flags=lanczos,split[a][b];\
             [a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1"
        ));
    } else if gpu {
        steps.push("format=nv12".into());
    }
    steps.join(",")
}

fn encode_video(add: &mut impl FnMut(&[&str]), s: Settings, gpu: bool) {
    let q = s.quality;
    let enc = s.format.video;
    match enc {
        Video::H264 if gpu => {
            add(&["-c:v", "h264_mf", "-hw_encoding", "1", "-rate_control", "quality", "-quality", q.pick("80", "55", "35")])
        }
        Video::H264 => add(&["-c:v", "libx264", "-crf", q.pick("18", "23", "28")]),
        Video::Vp9 => add(&[
            "-c:v", "libvpx-vp9", "-b:v", "0", "-crf", q.pick("24", "32", "40"),
            "-row-mt", "1", "-tile-columns", "2", "-cpu-used", "4",
        ]),
        Video::Mpeg4 => add(&["-c:v", "mpeg4", "-vtag", "xvid", "-q:v", q.pick("3", "5", "9")]),
        Video::Wmv2 => add(&["-c:v", "wmv2", "-q:v", q.pick("3", "5", "9")]),
        Video::Mpeg2 => add(&["-c:v", "mpeg2video", "-q:v", q.pick("3", "5", "9")]),
        Video::Theora => add(&["-c:v", "libtheora", "-q:v", q.pick("8", "6", "4")]),
        Video::Gif | Video::None => {}
    }
    if matches!(enc, Video::Mpeg4 | Video::Wmv2 | Video::Mpeg2) {
        add(&["-fpsmax", "60"]); // screen recordings can claim 1000 fps, and these formats would really write that
    }
}

/// Lets the UI stop a conversion from another thread.
#[derive(Default)]
pub struct Handle {
    stopped: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Handle {
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

pub struct Done {
    pub path: PathBuf,
    pub note: String,
    pub help: &'static str,
}

/// Converts `src` into `dir/name.ext`. Never overwrites: a taken name becomes "name (1).ext".
pub fn convert(
    src: &Path, info: &Info, s: Settings, dir: &Path, name: &str, handle: &Handle, progress: impl Fn(f32),
) -> Result<Done, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot use the output folder: {e}"))?;
    let name = clean_name(name);
    // Work in a separate file so a half-finished video never looks finished.
    let part = free_path(dir, &format!("{name}.part"), s.format.ext);

    let on_card = info.video.as_ref().is_some_and(|v| smooth_rate(v, s).is_some()) && smooth_on_gpu();
    let scan_share = if on_card { 0.15 } else { 0.0 };
    let cuts = on_card.then(|| find_cuts(src, info.duration, handle, |p| progress(p * scan_share)).ok()).flatten();
    let encode_progress = |p: f32| progress(scan_share + p * (1.0 - scan_share));

    let mut plan = plan(info, s, cuts.as_deref(), false)?;
    let mut result = encode(src, &plan, &part, info.duration, handle, encode_progress);
    if result.is_err() && (plan.copies_anything || s.gpu || on_card) && !handle.stopped() {
        plan = self::plan(info, s, None, true)?;
        result = encode(src, &plan, &part, info.duration, handle, encode_progress);
    }
    let finished = result.and_then(|()| {
        let path = free_path(dir, &name, s.format.ext);
        fs::rename(&part, &path).map_err(|e| format!("Could not save the file: {e}"))?;
        Ok(path)
    });
    if finished.is_err() {
        let _ = fs::remove_file(&part);
    }
    let mut note = plan.summary;
    if plan.subs_dropped {
        note += ", subtitles left out";
    }
    Ok(Done { path: finished?, note, help: plan.help })
}

/// Finds hard cuts by looking for frames that suddenly differ from the one before.
fn find_cuts(src: &Path, duration: Option<f64>, handle: &Handle, progress: impl Fn(f32)) -> Result<Vec<Cut>, String> {
    let mut args: Vec<OsString> = ["-v", "error", "-i"].map(Into::into).into();
    args.push(src.into());
    args.extend(
        ["-map", "0:V:0", "-vf", "scale=160:-2:flags=fast_bilinear,format=yuv420p,select='gte(scene,0)',metadata=print:file=-", "-f", "null", "-"]
            .map(Into::into),
    );
    let (mut cuts, mut before, mut now) = (vec![], 0.0, 0.0);
    run(args, handle, |line| {
        if let Some(time) = line.split("pts_time:").nth(1).and_then(|v| v.trim().parse().ok()) {
            (before, now) = (now, time);
            progress(duration.map_or(0.0, |d| (now / d).clamp(0.0, 1.0) as f32));
        } else if let Some(score) = line.split("scene_score=").nth(1).and_then(|v| v.trim().parse::<f64>().ok()) {
            // Real cuts score 0.3 and up. Being too eager only repeats one frame, so stay well below.
            if score >= 0.05 {
                cuts.push((before, now));
            }
        }
    })?;
    Ok(cuts)
}

/// Windows allows about 32,000 characters per command. A film with many cuts needs more, so long filters go in a file.
const INLINE_FILTER: usize = if cfg!(test) { 300 } else { 8000 };

fn encode(
    src: &Path, plan: &Plan, out: &Path, duration: Option<f64>, handle: &Handle, progress: impl Fn(f32),
) -> Result<(), String> {
    let mut args: Vec<OsString> = ["-y", "-nostdin", "-v", "error", "-nostats", "-progress", "pipe:1"].map(Into::into).into();
    if plan.filter.contains("_vulkan") {
        args.extend(VULKAN.iter().map(Into::into));
    }
    args.extend(["-i".into(), src.into()]);
    let mut filter_file = None;
    if plan.filter.len() > INLINE_FILTER {
        let file = free_path(out.parent().unwrap(), &out.file_name().unwrap().to_string_lossy(), "txt");
        fs::write(&file, &plan.filter).map_err(|e| format!("Cannot write to the output folder: {e}"))?;
        args.extend(["-/filter:v".into(), file.clone().into()]);
        filter_file = Some(file);
    } else if !plan.filter.is_empty() {
        args.extend(["-filter:v".into(), OsString::from(&plan.filter)]);
    }
    args.extend(plan.args.iter().map(Into::into));
    args.push(out.into());

    let result = run(args, handle, |line| {
        if let (Some(us), Some(total)) = (line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()), duration) {
            progress((us / 1e6 / total).clamp(0.0, 1.0) as f32);
        }
    });
    if let Some(file) = filter_file {
        let _ = fs::remove_file(file);
    }
    result?;
    if fs::metadata(out).is_ok_and(|m| m.len() > 0) { Ok(()) } else { Err("ffmpeg made an empty file".into()) }
}

/// Runs ffmpeg to the end, passing on each line it prints.
fn run(args: Vec<OsString>, handle: &Handle, mut on_line: impl FnMut(&str)) -> Result<(), String> {
    let mut slot = handle.child.lock().unwrap();
    if handle.stopped() {
        return Err("Stopped".into());
    }
    let mut child = command("ffmpeg")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    *slot = Some(child);
    drop(slot);

    // Read errors on their own thread: a full pipe would freeze ffmpeg.
    let errors = thread::spawn(move || {
        let mut last = VecDeque::new();
        for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
            if last.len() == 4 {
                last.pop_front();
            }
            last.push_back(String::from_utf8_lossy(&line).trim().to_owned());
        }
        Vec::from(last).join("\n")
    });
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        on_line(&line);
    }
    let errors = errors.join().unwrap_or_default();
    let mut child = handle.child.lock().unwrap().take().unwrap();
    let status = child.wait().map_err(|e| e.to_string())?;
    if handle.stopped() {
        Err("Stopped".into())
    } else if status.success() {
        Ok(())
    } else if errors.is_empty() {
        Err(format!("ffmpeg stopped ({status})"))
    } else {
        Err(errors)
    }
}

pub const ILLEGAL: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !ILLEGAL.contains(c) && !c.is_control()).collect();
    let name = name.trim();
    let base = name.split('.').next().unwrap().trim_end().to_uppercase();
    let numbered = |p| base.strip_prefix(p).is_some_and(|n: &str| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if name.is_empty() {
        "video".into()
    } else if ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || numbered("COM") || numbered("LPT") {
        format!("_{name}") // Windows reserves these names
    } else {
        name.into()
    }
}

fn free_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    (0..)
        .map(|n| dir.join(if n == 0 { format!("{name}.{ext}") } else { format!("{name} ({n}).{ext}") }))
        .find(|p| !p.exists())
        .unwrap()
}

#[cfg(test)]
mod tests;
