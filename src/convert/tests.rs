//! Runs the real ffmpeg on tiny generated clips. `cargo test`

use super::*;
use std::time::Duration;

/// A fresh folder per test, removed at the end.
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("video-converter-test-{}-{name}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    /// Makes a one second clip.
    fn clip(&self, file: &str, size: &str, args: &str) -> PathBuf {
        let path = self.0.join(file);
        let input = format!("-v error -f lavfi -i testsrc2=s={size}:r=25:d=1 -f lavfi -i sine=d=1");
        let ok = command("ffmpeg").args(input.split(' ')).args(args.split(' ')).arg(&path).status().unwrap();
        assert!(ok.success(), "could not make {file}");
        path
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const H264_AAC: &str = "-c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac";

fn format(ext: &str) -> &'static Format {
    FORMATS.iter().find(|f| f.ext == ext).unwrap()
}
fn to(ext: &str, quality: Quality) -> Settings {
    Settings { format: format(ext), quality, gpu: false, enhance: false, smooth: false }
}
fn go(src: &Path, dir: &Dir, name: &str, s: Settings) -> Result<Done, String> {
    convert(src, &probe(src)?, s, &dir.0, name, &Handle::default(), |_| {})
}

/// Converts to every format and checks the picture, sound and length of each result.
fn every_format(test: &str, size: &str, args: &str, has_sound: bool) {
    let dir = Dir::new(test);
    let src = dir.clip("source.mkv", size, args);
    // Four at a time per test: quicker, without flooding the CPU.
    thread::scope(|scope| {
        for formats in FORMATS.chunks(FORMATS.len() / 4) {
            let (dir, src) = (&dir, &src);
            scope.spawn(move || {
                for f in formats {
                    for quality in [Quality::Original, Quality::Small] {
                        let result = go(src, dir, f.ext, to(f.ext, quality));
                        if f.audio_only() && !has_sound {
                            assert_eq!(result.err().unwrap(), "This video has no sound");
                            continue;
                        }
                        let out = result.unwrap_or_else(|e| panic!("{test} -> {}: {e}", f.ext)).path;
                        let info = probe(&out).unwrap_or_else(|e| panic!("{test} -> {}: {e}", f.ext));
                        assert_eq!(info.video.is_some(), !f.audio_only(), "{test} -> {}: picture", f.ext);
                        assert_eq!(!info.audio.is_empty(), has_sound && f.ext != "gif", "{test} -> {}: sound", f.ext);
                        let d = info.duration.unwrap();
                        assert!((0.8..1.4).contains(&d), "{test} -> {}: lasts {d}", f.ext);
                    }
                }
            });
        }
    });
    assert!(!fs::read_dir(&dir.0).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".part")));
}

#[test]
fn h264_to_every_format() {
    every_format("h264", "320x240", H264_AAC, true);
}
#[test]
fn hevc_10bit_to_every_format() {
    every_format("hevc", "320x240", "-c:v libx265 -preset ultrafast -x265-params log-level=error -pix_fmt yuv420p10le -c:a flac", true);
}
#[test]
fn vp9_opus_to_every_format() {
    every_format("vp9", "320x240", "-c:v libvpx-vp9 -cpu-used 8 -c:a libopus", true);
}
#[test]
fn odd_size_without_sound_to_every_format() {
    every_format("odd", "321x241", "-map 0:v -c:v ffv1", false);
}
#[test]
fn surround_and_hdr_to_every_format() {
    every_format(
        "hdr", "320x240",
        "-vf format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc \
         -c:v libx265 -preset ultrafast -x265-params log-level=error -af aformat=channel_layouts=5.1(side) -c:a ac3",
        true,
    );
}

#[test]
fn copies_when_possible_and_only_when_asked() {
    let dir = Dir::new("copy");
    let src = dir.clip("a.mkv", "320x240", H264_AAC);
    assert_eq!(go(&src, &dir, "same", to("mp4", Quality::Original)).unwrap().note, "no quality loss");
    assert_eq!(go(&src, &dir, "small", to("mp4", Quality::Small)).unwrap().note, "re-encoded");
    assert_eq!(go(&src, &dir, "sound", to("m4a", Quality::Original)).unwrap().note, "no quality loss");
    assert_eq!(go(&src, &dir, "sound", to("mp3", Quality::Original)).unwrap().note, "re-encoded");
    let flac = dir.clip("flac.mkv", "320x240", "-c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a flac");
    assert_eq!(go(&flac, &dir, "flac", to("mp4", Quality::Original)).unwrap().note, "picture unchanged, sound re-encoded");
}

#[test]
fn never_overwrites_and_keeps_odd_names() {
    let dir = Dir::new("names");
    let src = dir.clip("عطلة my.clip.v2 100%d.mp4", "320x240", H264_AAC);
    let before = fs::read(&src).unwrap();
    let name = "عطلة my.clip.v2 100%d";
    let first = go(&src, &dir, name, to("mp4", Quality::Original)).unwrap().path;
    let second = go(&src, &dir, name, to("mp4", Quality::Original)).unwrap().path;
    assert_eq!(first, dir.0.join(format!("{name} (1).mp4")));
    assert_eq!(second, dir.0.join(format!("{name} (2).mp4")));
    assert_eq!(fs::read(&src).unwrap(), before, "source changed");

    assert_eq!(clean_name("a/b:c?"), "abc");
    assert_eq!(clean_name("  "), "video");
    assert_eq!(clean_name("con"), "_con");
    assert_eq!(clean_name("COM1.x"), "_COM1.x");
    assert_eq!(clean_name("concert"), "concert");
}

#[test]
fn rotated_video_is_not_sideways() {
    let dir = Dir::new("rotate");
    let flat = dir.clip("flat.mp4", "320x240", H264_AAC);
    let src = dir.0.join("phone.mp4");
    assert!(command("ffmpeg").args(["-v", "error", "-display_rotation", "90", "-i"]).arg(&flat).args(["-c", "copy"]).arg(&src).status().unwrap().success());
    let avi = probe(&go(&src, &dir, "a", to("avi", Quality::Original)).unwrap().path).unwrap().video.unwrap();
    assert_eq!((avi.width, avi.height), (240, 320));
    assert!(probe(&go(&src, &dir, "a", to("mov", Quality::Original)).unwrap().path).unwrap().video.unwrap().rotated);
}

#[test]
fn subtitles_are_kept_or_reported() {
    let dir = Dir::new("subs");
    let srt = dir.0.join("s.srt");
    fs::write(&srt, "1\n00:00:00,000 --> 00:00:01,000\nhello\n").unwrap();
    let plain = dir.clip("plain.mkv", "320x240", H264_AAC);
    let src = dir.0.join("subs.mkv");
    assert!(command("ffmpeg").args(["-v", "error", "-i"]).arg(&plain).arg("-i").arg(&srt)
        .args(["-map", "0", "-map", "1", "-map", "1", "-c", "copy"]).arg(&src).status().unwrap().success());
    for ext in ["mp4", "webm", "mkv", "mov"] {
        assert_eq!(probe(&go(&src, &dir, "a", to(ext, Quality::Original)).unwrap().path).unwrap().subs.len(), 2, "{ext}");
    }
    assert!(go(&src, &dir, "a", to("avi", Quality::Original)).unwrap().note.contains("subtitles left out"));
}

#[test]
fn stopping_kills_ffmpeg_and_cleans_up() {
    let dir = Dir::new("stop");
    let src = dir.0.join("long.mp4");
    let make = "-v error -f lavfi -i testsrc2=s=1280x720:r=30:d=60 -c:v libx264 -preset ultrafast -pix_fmt yuv420p";
    assert!(command("ffmpeg").args(make.split(' ')).arg(&src).status().unwrap().success());
    let (info, handle) = (probe(&src).unwrap(), Handle::default());
    let result = thread::scope(|s| {
        s.spawn(|| {
            thread::sleep(Duration::from_millis(700));
            handle.stop();
        });
        convert(&src, &info, to("webm", Quality::High), &dir.0, "out", &handle, |_| {})
    });
    assert_eq!(result.err().unwrap(), "Stopped");
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1, "leftover file");
}

#[test]
fn bad_files_give_a_clear_error() {
    let dir = Dir::new("bad");
    let junk = dir.0.join("junk.mp4");
    fs::write(&junk, "not a video").unwrap();
    assert_eq!(probe(&junk).unwrap_err(), "Not a video, or the file is damaged");
}

#[test]
fn skips_cover_art_and_unreadable_audio() {
    let info = parse_probe(
        "stream|codec_name=mjpeg|codec_type=video|width=9|height=9|disposition:attached_pic=1\n\
         stream|codec_name=hevc|codec_type=video|width=1920|height=1080|color_transfer=arib-std-b67|disposition:attached_pic=0|side_datum/display_matrix:rotation=-90\n\
         stream|codec_name=unknown|codec_type=audio|disposition:attached_pic=0\n\
         stream|codec_name=aac|codec_type=audio|disposition:attached_pic=0\n\
         format|duration=2.5\n",
    );
    let v = info.video.unwrap();
    assert!(v.codec == "hevc" && v.rotated && v.hdr.is_some());
    assert_eq!(info.audio, [(1, "aac".to_owned())]);
    assert_eq!(info.duration, Some(2.5));
}

#[test]
fn gpu_encode() {
    if !gpu_works() {
        return println!("no GPU encoder here, skipped");
    }
    let dir = Dir::new("gpu");
    let src = dir.clip("a.mkv", "641x361", "-c:v ffv1 -c:a flac");
    let gpu = Settings { gpu: true, ..to("mp4", Quality::High) };
    assert_eq!(probe(&go(&src, &dir, "a", gpu).unwrap().path).unwrap().video.unwrap().codec, "h264");
    // Too large for the graphics card, so this must fall back to the CPU.
    let huge = dir.clip("huge.mkv", "8200x4400", "-frames:v 2 -c:v mjpeg -c:a flac");
    assert_eq!(probe(&go(&huge, &dir, "huge", gpu).unwrap().path).unwrap().video.unwrap().width, 8200);
}

/// Average brightness (0 to 255) of every frame.
fn brightness(video: &Path) -> Vec<u8> {
    let args = "-vf scale=64:64,format=gray,scale=1:1:flags=area -fps_mode passthrough -f rawvideo -pix_fmt gray -";
    command("ffmpeg").args(["-v", "error", "-i"]).arg(video).args(args.split(' ')).output().unwrap().stdout
}

#[test]
fn enhanced_and_smoother_in_every_format() {
    let dir = Dir::new("extras");
    let src = dir.clip("source.mkv", "320x240", H264_AAC);
    thread::scope(|scope| {
        for formats in FORMATS.chunks(FORMATS.len() / 4) {
            let (dir, src) = (&dir, &src);
            scope.spawn(move || {
                for f in formats.iter().filter(|f| !f.audio_only()) {
                    let s = Settings { enhance: true, smooth: true, ..to(f.ext, Quality::Original) };
                    let done = go(src, dir, f.ext, s).unwrap_or_else(|e| panic!("{}: {e}", f.ext));
                    assert!(done.note.starts_with("re-encoded, enhanced"), "{}: {}", f.ext, done.note);
                    let info = probe(&done.path).unwrap();
                    assert!((0.8..1.4).contains(&info.duration.unwrap()), "{}: length", f.ext);
                    let frames = brightness(&done.path).len();
                    let wanted = if f.ext == "gif" { 18..=22 } else { 48..=52 };
                    assert!(wanted.contains(&frames), "{}: {frames} frames", f.ext);
                }
            });
        }
    });
}

#[test]
fn smoothing_on_the_processor_also_works() {
    let dir = Dir::new("cpu-smooth");
    let src = dir.clip("source.mkv", "320x240", H264_AAC);
    let info = probe(&src).unwrap();
    let plan = plan(&info, Settings { smooth: true, ..to("mp4", Quality::High) }, None, true).unwrap();
    assert!(plan.filter.contains("minterpolate"));
    let out = dir.0.join("out.mp4");
    encode(&src, &plan, &out, info.duration, &Handle::default(), |_| {}).unwrap();
    assert!((49..=51).contains(&brightness(&out).len()), "{} frames", brightness(&out).len());
}

#[test]
fn smoothing_never_mixes_two_shots() {
    let dir = Dir::new("cuts");
    let src = dir.0.join("even.mp4");
    // Black and white shots of 10 frames. Any grey frame would be a mix of the two.
    // Phones record odd rates and skip frames, so new frames do not always land halfway.
    let skip = ",select='not(eq(mod(n,7),3)+eq(mod(n,11),5))'";
    for (name, rate, skip) in [("even", "25", ""), ("odd", "2983/100", ""), ("skips", "30", skip)] {
        let clip = dir.0.join(format!("{name}.mp4"));
        let make = format!("-v error -f lavfi -i color=black:s=320x240:r={rate}:d=4,geq=lum='if(mod(floor(N/10),2),235,16)':cb=128:cr=128{skip} -fps_mode vfr -c:v libx264 -qp 10 -pix_fmt yuv420p");
        assert!(command("ffmpeg").args(make.split(' ')).arg(&clip).status().unwrap().success());
        let out = go(&clip, &dir, "out", Settings { smooth: true, ..to("mp4", Quality::High) }).unwrap().path;
        let frames = brightness(&out);
        assert!(frames.len() > 190, "{name}: {} frames", frames.len());
        let mixed: Vec<_> = frames.iter().enumerate().filter(|(_, b)| (30..225).contains(*b)).collect();
        assert!(mixed.is_empty(), "{name}: mixed frames {mixed:?}");
        assert!(frames.iter().any(|b| *b < 30) && frames.iter().any(|b| *b > 225));
    }

    // A long film has far more cuts than ffmpeg takes in one plain list.
    if smooth_on_gpu() {
        let cuts: Vec<Cut> = (0..3001).map(|i| (i as f64, i as f64 + 0.04)).collect();
        let info = probe(&src).unwrap();
        let plan = plan(&info, Settings { smooth: true, ..to("mp4", Quality::Small) }, Some(&cuts), false).unwrap();
        encode(&src, &plan, &dir.0.join("film.mp4"), info.duration, &Handle::default(), |_| {}).unwrap();
    }
}

#[test]
fn extras_stop_copying_only_when_they_apply() {
    let video = |fps| Info { duration: Some(1.0), video: Some(VideoInfo { codec: "h264".into(), fps, ..Default::default() }), ..Default::default() };
    let words = |fps, s| plan(&video(fps), s, None, false).unwrap().summary;
    let smooth = Settings { smooth: true, ..to("mp4", Quality::Original) };
    assert_eq!(words(25.0, smooth), "re-encoded, 50 fps instead of 25");
    assert_eq!(words(60.0, smooth), "no quality loss, already smooth at 60 fps");
    assert_eq!(words(0.0, smooth), "no quality loss");
    assert_eq!(words(25.0, Settings { enhance: true, ..to("mp4", Quality::Original) }), "re-encoded, enhanced");

    let rate = |fps| smooth_rate(video(fps).video.as_ref().unwrap(), smooth);
    assert_eq!((rate(29.97), rate(29.83), rate(23.976)), (Some("60000/1001"), Some("60000/1001"), Some("48000/1001")));
    assert_eq!((rate(30.0), rate(25.0), rate(50.0), rate(0.0)), (Some("60"), Some("50"), None, None));
}

#[test]
fn enhance_removes_grain_instead_of_adding_it() {
    let dir = Dir::new("grain");
    // Average difference between neighbouring pixels in one frame.
    let grain = |video: &Path| {
        let args = "-ss 0.5 -frames:v 1 -f rawvideo -pix_fmt gray -";
        let pixels = command("ffmpeg").args(["-v", "error", "-i"]).arg(video).args(args.split(' ')).output().unwrap().stdout;
        pixels.windows(2).map(|p| p[0].abs_diff(p[1]) as f64).sum::<f64>() / pixels.len() as f64
    };
    // Light grain must clearly drop. Heavy grain is more than a light clean-up can fix, but must not grow.
    for (strength, limit) in [(4, 0.8), (14, 1.0)] {
        let src = dir.0.join(format!("grain{strength}.mkv"));
        let make = format!("-v error -f lavfi -i color=gray:s=320x240:r=25:d=1,noise=alls={strength}:allf=t -c:v ffv1 -pix_fmt yuv420p");
        assert!(command("ffmpeg").args(make.split(' ')).arg(&src).status().unwrap().success());
        let out = go(&src, &dir, "out", Settings { enhance: true, ..to("mp4", Quality::High) }).unwrap().path;
        let (before, after) = (grain(&src), grain(&out));
        assert!(before > 1.0 && after < before * limit, "strength {strength}: grain went from {before:.2} to {after:.2}");
    }
}
