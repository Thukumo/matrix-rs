extern crate ffmpeg_next as ffmpeg;

use clap::Parser;
use ffmpeg::{
    format::{Pixel, input},
    frame::Video,
    media::Type,
    software::scaling::flag::Flags,
};
use rayon::{
    iter::{IndexedParallelIterator, ParallelIterator},
    slice::ParallelSlice,
};
use std::{
    fmt::Write,
    thread::sleep,
    time::{Duration, Instant},
};
use terminal_size::{Height, Width};

struct FpsClock {
    start: Instant,
    fps: f64,
    count: f64,
}
impl FpsClock {
    fn new(fps: f64) -> Self {
        FpsClock {
            start: Instant::now(),
            fps,
            count: 0.0,
        }
    }
    fn is_ahead(&self) -> bool {
        self.count / self.fps < self.start.elapsed().as_secs_f64()
    }
    fn tick(&mut self) {
        self.count += 1.0;
    }
    fn wait(&self) {
        let target_time = self.count / self.fps;
        let elapsed = self.start.elapsed().as_secs_f64();
        if 0.0 < target_time - elapsed {
            sleep(Duration::from_secs_f64(target_time - elapsed));
        }
    }
}

fn resize(
    frame: &Video,
    new_width: Width,
    new_height: Height,
    format: Pixel,
) -> Result<Video, ffmpeg::Error> {
    let mut resized_frame = Video::empty();
    resized_frame.set_width(new_width.0 as u32);
    resized_frame.set_height(new_height.0 as u32);
    ffmpeg::software::scaling::Context::get(
        frame.format(),
        frame.width(),
        frame.height(),
        format,
        new_width.0 as u32,
        new_height.0 as u32,
        Flags::BICUBIC,
    )?
    .run(frame, &mut resized_frame)?;
    Ok(resized_frame)
}

#[derive(Parser)]
struct Args {
    #[arg(help = "動画ファイルへのパス")]
    file: String,
    #[arg(
        short,
        long,
        default_value_t = 1.5,
        help = "ターミナルのフォントの縦横比(縦/横)"
    )]
    aspect: f64,
    #[arg(short, long, help = "LOWER HALF BLOCKを使用するか")]
    half: bool,
}

fn main() -> Result<(), ffmpeg::Error> {
    ffmpeg::init().unwrap();
    let args = Args::parse();

    let mut ictx = input(&args.file).expect("Cannot open file.");
    let input = ictx
        .streams()
        .best(Type::Video)
        .ok_or(ffmpeg::Error::StreamNotFound)?;
    let video_stream_index = input.index();

    let context_decoder = ffmpeg::codec::context::Context::from_parameters(input.parameters())?;
    let mut decoder = context_decoder.decoder().video()?;

    let mut fps_clock =
        FpsClock::new(input.rate().numerator() as f64 / input.rate().denominator() as f64);

    let mut decoded = Video::empty();
    let mut last_target_hw = (0u16, 0u16);
    for (stream, packet) in ictx.packets() {
        if stream.index() == video_stream_index {
            decoder.send_packet(&packet)?;
            while decoder.receive_frame(&mut decoded).is_ok() {
                fps_clock.tick();
                if fps_clock.is_ahead() {
                    continue;
                }
                let (terminal_size_w, terminal_size_h) =
                    if let Some(size) = terminal_size::terminal_size() {
                        size
                    } else {
                        continue;
                    };
                if terminal_size_w.0 == 0 || terminal_size_h.0 <= 1 {
                    continue;
                }

                let available_chars_w = terminal_size_w.0 as f64;
                let available_chars_h = (terminal_size_h.0 - 1) as f64;
                if available_chars_h < 1.0 {
                    continue;
                }

                let (video_w, video_h) = (decoded.width() as f64, decoded.height() as f64);
                if video_h == 0.0 {
                    continue;
                }

                let (w_draw_ratio, h_draw_ratio) = if args.half { (1.0, 2.0) } else { (1.0, 1.0) };
                let char_grid_aspect = video_w * args.aspect / video_h;

                let (target_w, target_h) =
                    if char_grid_aspect > (available_chars_w / available_chars_h) {
                        // 横幅に合わせる
                        (
                            available_chars_w * w_draw_ratio,
                            available_chars_w / char_grid_aspect * h_draw_ratio,
                        )
                    } else {
                        // 高さに合わせる
                        (
                            available_chars_h * char_grid_aspect * w_draw_ratio,
                            available_chars_h * h_draw_ratio,
                        )
                    };
                let (target_w, target_h) = (target_w.round() as u16, target_h.round() as u16);
                if target_w == 0 || target_h == 0 {
                    continue;
                }

                let resized = resize(&decoded, Width(target_w), Height(target_h), Pixel::RGB24)?;

                /*
                if device_state.get_keys().contains(&device_query::Keycode::Right) {
                    println!("\x1b[2J\x1b[H");
                    continue;
                } else if device_state.get_keys().contains(&device_query::Keycode::Escape) {
                    println!("\x1b[2J\x1b[H");
                    return Ok(());
                }
                */
                if last_target_hw != (target_w, target_h) {
                    print!("\x1b[2J");
                    last_target_hw = (target_w, target_h);
                }
                print!("\x1b[H");
                if args.half {
                    println!(
                        "{}",
                        resized
                            .data(0)
                            .par_chunks(resized.stride(0))
                            .chunks(2)
                            .filter(|chunks| chunks.len() == 2)
                            .map(|chunks| {
                                let mut s = chunks[0][..target_w as usize * 3]
                                    .chunks_exact(3)
                                    .zip(chunks[1][..target_w as usize * 3].chunks_exact(3))
                                    .map(|(upper, lower)| {
                                        (upper.try_into().unwrap(), lower.try_into().unwrap())
                                    })
                                    .fold(
                                        (
                                            "\x1b[38;2;255;255;255m\x1b[48;2;255;255;255m"
                                                .to_string(),
                                            [255u8; 3],
                                            [255u8; 3],
                                        ),
                                        |(mut s, prev_upper, prev_lower), (upper, lower): ([u8; 3], [u8; 3])| {
                                            if upper != prev_upper {
                                                write!(
                                                    s,
                                                    "\x1b[48;2;{};{};{}m",
                                                    upper[0], upper[1], upper[2]
                                                )
                                                .unwrap();
                                            }
                                            if lower != prev_lower {
                                                write!(
                                                    s,
                                                    "\x1b[38;2;{};{};{}m",
                                                    lower[0], lower[1], lower[2]
                                                )
                                                .unwrap();
                                            }
                                            s.push('▄');
                                            (s, upper, lower)
                                        },
                                    )
                                    .0;
                                s += "\x1b[m";
                                s
                            })
                            .collect::<Vec<String>>()
                            .join("\n")
                    );
                } else {
                    println!(
                        "{}",
                        resized
                            .data(0)
                            .par_chunks(resized.stride(0))
                            .map(|chunk| {
                                chunk[..target_w as usize * 3]
                                    .chunks_exact(3)
                                    .fold(
                                        ("\x1b[38;2;255;255;255m".to_string(), [255u8; 3]),
                                        |(mut s, prev), chunk| {
                                            let rgb: [u8; 3] = chunk.try_into().unwrap();
                                            if rgb != prev {
                                                write!(
                                                    s,
                                                    "\x1b[38;2;{};{};{}m",
                                                    rgb[0], rgb[1], rgb[2]
                                                )
                                                .unwrap();
                                            }
                                            s.push('█');
                                            (s, rgb)
                                        },
                                    )
                                    .0
                            })
                            .collect::<Vec<String>>()
                            .join("\n")
                    );
                }
                fps_clock.wait();
            }
        }
    }
    decoder.send_eof()?;
    while decoder.receive_frame(&mut decoded).is_ok() {
        // 放置
    }
    Ok(())
}
