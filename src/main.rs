extern crate ffmpeg_next as ffmpeg;

use clap::{Parser, ValueEnum};
use ffmpeg::{
    format::{Pixel, input},
    frame::Video,
    media::Type,
    software::scaling::flag::Flags,
};
use itertools::Itertools;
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

fn render_frame(
    decoded: &Video,
    target_w: Width,
    target_h: Height,
    char_type: &Block,
    mut last_target_wh: (Width, Height),
) -> Result<(Width, Height), ffmpeg::Error> {
    let resized = resize(&decoded, target_w, target_h, Pixel::RGB24)?;
    if last_target_wh != (target_w, target_h) {
        print!("\x1b[2J"); // 画面をクリア
        last_target_wh = (target_w, target_h);
    }
    print!("\x1b[H"); // カーソルを(0, 0)に移動
    let frame = resized
        .data(0)
        .par_chunks(resized.stride(0))
        .map(|chunk| chunk[..target_w.0 as usize * 3].chunks_exact(3));
    println!(
        "{}",
        match char_type {
            Block::Full => frame
                .map(|chunk| {
                    chunk
                        .fold(
                            ("\x1b[38;2;255;255;255m".to_string(), [255u8; 3]),
                            |(mut s, prev), chunk| {
                                let rgb: [u8; 3] = chunk.try_into().unwrap();
                                if rgb != prev {
                                    write!(s, "\x1b[38;2;{};{};{}m", rgb[0], rgb[1], rgb[2])
                                        .unwrap();
                                }
                                s.push('█');
                                (s, rgb)
                            },
                        )
                        .0
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Half => frame
                .chunks(2)
                .filter(|chunks| chunks.len() == 2)
                .map(|chunks| {
                    let [upper, lower] = chunks.try_into().unwrap();
                    let mut s = upper
                        .zip(lower)
                        .map(|(upper, lower)| {
                            (upper.try_into().unwrap(), lower.try_into().unwrap())
                        })
                        .fold(
                            (
                                "\x1b[38;2;255;255;255m\x1b[48;2;255;255;255m".to_string(),
                                [255u8; 3],
                                [255u8; 3],
                            ),
                            |(mut s, prev_upper, prev_lower),
                             (upper, lower): ([u8; 3], [u8; 3])| {
                                if upper != prev_upper {
                                    write!(s, "\x1b[48;2;{};{};{}m", upper[0], upper[1], upper[2])
                                        .unwrap();
                                }
                                if lower != prev_lower {
                                    write!(s, "\x1b[38;2;{};{};{}m", lower[0], lower[1], lower[2])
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
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Quadrant => frame
                .chunks(2)
                .filter(|chunk| chunk.len() == 2)
                .map(|chunk| {
                    let [upper, lower] = chunk.try_into().unwrap();
                    let mut s = upper
                        .zip(lower)
                        .collect::<Vec<_>>()
                        .chunks_exact(2)
                        .map(|chunks| {
                            [
                                chunks[0].0.try_into().unwrap(),
                                chunks[0].1.try_into().unwrap(),
                                chunks[1].0.try_into().unwrap(),
                                chunks[1].1.try_into().unwrap(),
                            ]
                        })
                        .fold(
                            (
                                "\x1b[38;2;255;255;255m\x1b[48;2;255;255;255m".to_string(),
                                [255u8; 3],
                                [255u8; 3],
                            ),
                            |(mut s, prev_char, prev_back), pixels: [[u8; 3]; 4]| {
                                let head_pair = pixels
                                    .iter()
                                    .enumerate()
                                    .combinations(2)
                                    .map(|comb| {
                                        let [a, b] = comb.try_into().unwrap();
                                        let res =
                                            a.1.iter()
                                                .zip_eq(b.1.iter())
                                                .map(|(a, b)| *b as i16 - *a as i16);
                                        ((a.0, b.0), res.collect::<Vec<_>>())
                                    })
                                    .max_by_key(|res| {
                                        res.1.iter().map(|n| n.abs() as u16).sum::<u16>()
                                    })
                                    .unwrap()
                                    .0;
                                let head_pair = (
                                    (head_pair.0, pixels[head_pair.0]),
                                    (head_pair.1, pixels[head_pair.1]),
                                );
                                let (char, back): (Vec<_>, Vec<_>) =
                                    pixels.iter().enumerate().partition(|pix| {
                                        pix.1
                                            .iter()
                                            .zip_eq(head_pair.0.1.iter())
                                            .map(|(a, b)| (*b as i16 - *a as i16) as u16)
                                            .sum::<u16>()
                                            <= pix
                                                .1
                                                .iter()
                                                .zip_eq(head_pair.1.1.iter())
                                                .map(|(a, b)| (*b as i16 - *a as i16) as u16)
                                                .sum::<u16>()
                                    });
                                let (char_color, back_color) = (
                                    if char.len() == 0 {
                                        prev_char
                                    } else {
                                        let arr =
                                            char.iter().map(|c| c.1).fold([0u16; 3], |state, c| {
                                                [
                                                    state[0] + c[0] as u16,
                                                    state[1] + c[1] as u16,
                                                    state[2] + c[2] as u16,
                                                ]
                                            });
                                        let avg = [
                                            (arr[0] / char.len() as u16) as u8,
                                            (arr[1] / char.len() as u16) as u8,
                                            (arr[2] / char.len() as u16) as u8,
                                        ];
                                        *char
                                            .iter()
                                            .min_by_key(|(_, c)| {
                                                c.iter()
                                                    .zip(avg.iter())
                                                    .map(|(c, avg)| {
                                                        (*c as i16 - *avg as i16).abs() as u16
                                                    })
                                                    .sum::<u16>()
                                            })
                                            .unwrap()
                                            .1
                                    },
                                    if back.len() == 0 {
                                        prev_back
                                    } else {
                                        let arr =
                                            back.iter().map(|c| c.1).fold([0u16; 3], |state, c| {
                                                [
                                                    state[0] + c[0] as u16,
                                                    state[1] + c[1] as u16,
                                                    state[2] + c[2] as u16,
                                                ]
                                            });
                                        let avg = [
                                            (arr[0] / back.len() as u16) as u8,
                                            (arr[1] / back.len() as u16) as u8,
                                            (arr[2] / back.len() as u16) as u8,
                                        ];
                                        *back
                                            .iter()
                                            .min_by_key(|(_, c)| {
                                                c.iter()
                                                    .zip(avg.iter())
                                                    .map(|(c, avg)| {
                                                        (*c as i16 - *avg as i16).abs() as u16
                                                    })
                                                    .sum::<u16>()
                                            })
                                            .unwrap()
                                            .1
                                    },
                                );
                                if char_color != prev_back {
                                    write!(
                                        s,
                                        "\x1b[48;2;{};{};{}m",
                                        back_color[0], back_color[1], back_color[2]
                                    )
                                    .unwrap();
                                }
                                if char_color != prev_char {
                                    write!(
                                        s,
                                        "\x1b[38;2;{};{};{}m",
                                        char_color[0], char_color[1], char_color[2]
                                    )
                                    .unwrap();
                                }

                                let mut tmp = char.iter().map(|v| v.0);
                                s.push(
                                    match (0..=3).map(|n| tmp.contains(&n)).collect_array().unwrap()
                                    {
                                        [false, false, false, false] => ' ',
                                        [false, false, false, true] => '▗',
                                        [false, false, true, false] => '▖',
                                        [false, false, true, true] => '▄',
                                        [false, true, false, false] => '▝',
                                        [false, true, false, true] => '▐',
                                        [false, true, true, false] => '▞',
                                        [false, true, true, true] => '▟',
                                        [true, false, false, false] => '▘',
                                        [true, false, false, true] => '▚',
                                        [true, false, true, false] => '▌',
                                        [true, false, true, true] => '▙',
                                        [true, true, false, false] => '▀',
                                        [true, true, false, true] => '▜',
                                        [true, true, true, false] => '▛',
                                        [true, true, true, true] => '█',
                                    },
                                );
                                (s, prev_char, prev_back)
                            },
                        )
                        .0;
                    s += "\x1b[m";
                    s
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    );
    Ok(last_target_wh)
}

fn calculate_target_size(
    decoded: &Video,
    aspect_ratio: f64,
    (w_draw_ratio, h_draw_ratio): (f64, f64),
) -> Option<(Width, Height)> {
    let (terminal_size_w, terminal_size_h) = terminal_size::terminal_size()?;

    if terminal_size_w.0 == 0 || terminal_size_h.0 <= 1 {
        return None;
    }

    let available_chars_w = terminal_size_w.0 as f64;
    let available_chars_h = (terminal_size_h.0 - 1) as f64;
    if available_chars_h < 1.0 {
        return None;
    }

    let (video_w, video_h) = (decoded.width() as f64, decoded.height() as f64);
    if video_h == 0.0 {
        return None;
    }

    let char_grid_aspect = video_w * aspect_ratio / video_h;

    let (target_w, target_h) = if char_grid_aspect > (available_chars_w / available_chars_h) {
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
        None
    } else {
        Some((Width(target_w), Height(target_h)))
    }
}

#[derive(Parser)]
struct Args {
    #[arg(help = "動画ファイルへのパス")]
    file: String,
    #[arg(
        short,
        long,
        default_value_t = 2.0,
        help = "ターミナルのフォントの縦横比(縦/横)"
    )]
    aspect: f64,
    #[arg(short, long, value_enum, default_value_t = Block::Half, help = "描画に使用する文字の選択")]
    char_type: Block,
}

#[derive(Clone, ValueEnum)]
enum Block {
    Full,
    Half,
    Quadrant,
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
    let mut last_target_wh = (Width(0u16), Height(0u16));
    for (stream, packet) in ictx.packets() {
        if stream.index() == video_stream_index {
            decoder.send_packet(&packet)?;
            while decoder.receive_frame(&mut decoded).is_ok() {
                fps_clock.tick();
                if fps_clock.is_ahead() {
                    continue;
                }

                let (target_w, target_h) = if let Some(size) = calculate_target_size(
                    &decoded,
                    args.aspect,
                    match args.char_type {
                        Block::Half => (1.0, 2.0),
                        Block::Full => (1.0, 1.0),
                        Block::Quadrant => (2.0, 2.0),
                    },
                ) {
                    size
                } else {
                    continue;
                };

                /*
                if device_state.get_keys().contains(&device_query::Keycode::Right) {
                    println!("\x1b[2J\x1b[H");
                    continue;
                } else if device_state.get_keys().contains(&device_query::Keycode::Escape) {
                    println!("\x1b[2J\x1b[H");
                    return Ok(());
                }
                */
                last_target_wh = render_frame(
                    &decoded,
                    target_w,
                    target_h,
                    &args.char_type,
                    last_target_wh,
                )?;
                fps_clock.wait();
            }
        }
    }
    decoder.send_eof()?;
    while decoder.receive_frame(&mut decoded).is_ok() {
        fps_clock.tick();
        if fps_clock.is_ahead() {
            continue;
        }
        let (target_w, target_h) = if let Some(size) = calculate_target_size(
            &decoded,
            args.aspect,
            match args.char_type {
                Block::Half => (1.0, 2.0),
                Block::Full => (1.0, 1.0),
                Block::Quadrant => (2.0, 2.0),
            },
        ) {
            size
        } else {
            continue;
        };
        last_target_wh = render_frame(
            &decoded,
            target_w,
            target_h,
            &args.char_type,
            last_target_wh,
        )?;
        fps_clock.wait();
    }
    Ok(())
}
