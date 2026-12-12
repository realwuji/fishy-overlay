//! Build and check the bundled chess.com piece sets from piece and board images kept OUTSIDE the
//! repository (`<assets>/pieces/<set>/{wp,wn,..,bk}.png`, `<assets>/boards/<board>.png`).
//!
//! `cargo run --release -p fishy-vision --example chesscom_sets -- train <assets> <out-dir>`
//!     renders the start position of every set and writes `<out-dir>/<set>.json`
//! `cargo run --release -p fishy-vision --example chesscom_sets -- eval <assets> <json-dir> [set..]`
//!     renders every set on every board (start position and a middlegame seen from Black), reads
//!     it with the set's own templates and reports which of all the sets ranks first
//!
//! Only the derived 32x32 colour-class masks are written; no image is copied anywhere.

use fishy_vision::{
    BoardRect, Frame, Orientation, Placement, Site, Templates, detect_board, learn_from_placement,
    read_board,
};
use image::{RgbaImage, imageops};
use std::path::Path;
use std::time::Instant;

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR";
const MIDDLE: &str = "r1bq1rk1/pp2bppp/2n1pn2/2pp4/3P1B2/2PBPN2/PP1N1PPP/R2QK2R";
const SQ: u32 = 96;
const OX: u32 = 140;
const OY: u32 = 110;

fn placement(s: &str) -> Placement {
    let mut p = ['.'; 64];
    let mut i = 0;
    for ch in s.chars() {
        match ch {
            '/' => {}
            d if d.is_ascii_digit() => i += d.to_digit(10).unwrap() as usize,
            c => {
                p[i] = c;
                i += 1;
            }
        }
    }
    p
}

struct Set {
    name: String,
    /// Order `PNBRQK pnbrqk`, each scaled to the square width (3D sets are taller than a square).
    imgs: Vec<RgbaImage>,
}

fn load_set(dir: &Path) -> Option<Set> {
    let mut imgs = Vec::new();
    for c in ["w", "b"] {
        for k in ["p", "n", "b", "r", "q", "k"] {
            let im = image::open(dir.join(format!("{c}{k}.png"))).ok()?.to_rgba8();
            let h = (im.height() as f32 * SQ as f32 / im.width() as f32).round() as u32;
            imgs.push(imageops::resize(&im, SQ, h, imageops::FilterType::CatmullRom));
        }
    }
    Some(Set { name: dir.file_name()?.to_str()?.to_string(), imgs })
}

fn over(dst: &mut RgbaImage, src: &RgbaImage, x: i64, y: i64) {
    for (sx, sy, p) in src.enumerate_pixels() {
        let (dx, dy) = (x + sx as i64, y + sy as i64);
        if dx < 0 || dy < 0 || dx >= dst.width() as i64 || dy >= dst.height() as i64 {
            continue;
        }
        let a = p[3] as f32 / 255.0;
        let d = dst.get_pixel_mut(dx as u32, dy as u32);
        for i in 0..3 {
            d[i] = (p[i] as f32 * a + d[i] as f32 * (1.0 - a)).round() as u8;
        }
    }
}

fn render(board: &RgbaImage, set: &Set, pos: &Placement, o: Orientation) -> Frame {
    let mut img = RgbaImage::from_pixel(1200, 1000, image::Rgba([48, 46, 43, 255]));
    over(&mut img, board, OX as i64, OY as i64);
    for r in 0..8u32 {
        for c in 0..8u32 {
            let i = match o {
                Orientation::White => (r * 8 + c) as usize,
                Orientation::Black => 63 - (r * 8 + c) as usize,
            };
            let Some(k) = "PNBRQKpnbrqk".find(pos[i]) else { continue };
            let p = &set.imgs[k];
            // Bottom-aligned: a tall (3D) piece overlaps the square above it, as on the site.
            over(&mut img, p, (OX + c * SQ) as i64, (OY + (r + 1) * SQ) as i64 - p.height() as i64);
        }
    }
    let (width, height) = img.dimensions();
    Frame { width, height, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 }
}

fn truth_rect() -> BoardRect {
    let mut r = detect_rect_template();
    r.x = OX as f32;
    r.y = OY as f32;
    r.size = (SQ * 8) as f32;
    r
}

/// A `BoardRect` with whatever other fields the detector fills, taken from a trivially detectable board.
fn detect_rect_template() -> BoardRect {
    let mut img = RgbaImage::from_pixel(1200, 1000, image::Rgba([48, 46, 43, 255]));
    for r in 0..8u32 {
        for c in 0..8u32 {
            let col = if (r + c) % 2 == 0 { [235, 236, 208, 255] } else { [115, 149, 82, 255] };
            for y in 0..SQ {
                for x in 0..SQ {
                    img.put_pixel(OX + c * SQ + x, OY + r * SQ + y, image::Rgba(col));
                }
            }
        }
    }
    let (width, height) = img.dimensions();
    let f = Frame { width, height, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    detect_board(&f, Site::ChessCom).expect("plain board is detected")
}

fn wrong(read: &Placement, truth: &Placement) -> usize {
    (0..64).filter(|&i| read[i] != truth[i]).count()
}

fn dirs(p: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(p).expect("readable dir").flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        eprintln!("usage: chesscom_sets train|eval <assets> <dir> [set..]");
        std::process::exit(2);
    }
    let assets = Path::new(&a[1]);
    let out = Path::new(&a[2]);
    let sets: Vec<Set> = dirs(&assets.join("pieces")).iter().filter_map(|d| load_set(d)).collect();
    let boards: Vec<(String, RgbaImage)> = dirs(&assets.join("boards"))
        .iter()
        .filter_map(|p| {
            let im = image::open(p).map_err(|e| eprintln!("skipping {}: {e}", p.display())).ok()?.to_rgba8();
            let name = p.file_stem()?.to_str()?.to_string();
            Some((name, imageops::resize(&im, SQ * 8, SQ * 8, imageops::FilterType::CatmullRom)))
        })
        .collect();
    let rect = truth_rect();
    let start = placement(START);
    let middle = placement(MIDDLE);

    if a[0] == "sheet" {
        // `sheet <assets> <out.png> <set> <board>..`: the middlegame on each named board, side by side.
        let set = sets.iter().find(|s| s.name == a[3]).expect("set");
        let names: Vec<&String> = a.iter().skip(4).collect();
        let cell = 400u32;
        let mut sheet = RgbaImage::new(cell * names.len() as u32, cell);
        for (i, n) in names.iter().enumerate() {
            let b = &boards.iter().find(|(bn, _)| bn == *n).expect("board").1;
            let f = render(b, set, &middle, Orientation::White);
            let img = RgbaImage::from_raw(f.width, f.height, f.rgba).unwrap();
            let crop = imageops::crop_imm(&img, OX - 16, OY - 16, SQ * 8 + 32, SQ * 8 + 32).to_image();
            let small = imageops::resize(&crop, cell, cell, imageops::FilterType::CatmullRom);
            imageops::replace(&mut sheet, &small, (i as u32 * cell) as i64, 0);
        }
        sheet.save(out).expect("save");
        return;
    }
    if a[0] == "shot" {
        // `shot <assets> <out.png> <set> <board> [middle]`: one rendered frame.
        let set = sets.iter().find(|s| s.name == a[3]).expect("set");
        let b = &boards.iter().find(|(bn, _)| *bn == a[4]).expect("board").1;
        let f = if a.len() > 5 { render(b, set, &middle, Orientation::Black) } else { render(b, set, &start, Orientation::White) };
        RgbaImage::from_raw(f.width, f.height, f.rgba).unwrap().save(out).expect("save");
        return;
    }
    if a[0] == "priors" {
        // `priors <assets> -`: median light / dark colour of every board over the dark page colour,
        // with the 90th-percentile distance of a square's pixels from its median (texture strength).
        for (name, b) in &boards {
            let mut page = RgbaImage::from_pixel(SQ * 8, SQ * 8, image::Rgba([48, 46, 43, 255]));
            over(&mut page, b, 0, 0);
            let stat = |par: u32| -> ([u8; 3], f32) {
                let mut px: Vec<[f32; 3]> = Vec::new();
                for r in 0..8u32 {
                    for c in 0..8u32 {
                        if (r + c) % 2 != par { continue; }
                        for y in (8..SQ - 8).step_by(3) {
                            for x in (8..SQ - 8).step_by(3) {
                                let p = page.get_pixel(c * SQ + x, r * SQ + y);
                                px.push([p[0] as f32, p[1] as f32, p[2] as f32]);
                            }
                        }
                    }
                }
                let mut m = [0u8; 3];
                for k in 0..3 {
                    let mut v: Vec<f32> = px.iter().map(|p| p[k]).collect();
                    v.sort_by(|a, b| a.total_cmp(b));
                    m[k] = v[v.len() / 2] as u8;
                }
                let mut d: Vec<f32> = px.iter().map(|p| ((p[0] - m[0] as f32).powi(2) + (p[1] - m[1] as f32).powi(2) + (p[2] - m[2] as f32).powi(2)).sqrt()).collect();
                d.sort_by(|a, b| a.total_cmp(b));
                (m, d[d.len() * 9 / 10])
            };
            let (l, ls) = stat(0);
            let (d, ds) = stat(1);
            let sep = (0..3).map(|k| (l[k] as f32 - d[k] as f32).powi(2)).sum::<f32>().sqrt();
            println!("{name:12} light {l:?} p90 {ls:5.1}   dark {d:?} p90 {ds:5.1}   sep {sep:5.1}");
        }
        return;
    }
    if a[0] == "train" {
        std::fs::create_dir_all(out).expect("out dir");
        // Every piece five times, alternating between light and dark squares, on flat boards of
        // colours no piece is painted in: nothing of a piece blends into its square, so the masks
        // are complete. (A real board hides pale fills on its light squares, and the start
        // position shows each king and queen on one square colour only.)
        let mut all = ['.'; 64];
        for (i, sq) in all.iter_mut().enumerate().take(60) {
            *sq = ['K', 'Q', 'R', 'B', 'N', 'P', 'k', 'q', 'r', 'b', 'n', 'p'][i % 12];
        }
        let flat = |l: [u8; 3], d: [u8; 3]| {
            let mut b = RgbaImage::new(SQ * 8, SQ * 8);
            for (x, y, p) in b.enumerate_pixels_mut() {
                let c = if (x / SQ + y / SQ) % 2 == 0 { l } else { d };
                *p = image::Rgba([c[0], c[1], c[2], 255]);
            }
            b
        };
        let training = [
            ("magenta", flat([236, 130, 236], [176, 70, 176])),
            ("cyan", flat([110, 220, 230], [40, 160, 175])),
            ("green", flat([150, 215, 110], [85, 160, 60])),
            ("orange", flat([250, 170, 80], [205, 115, 30])),
        ];
        for s in &sets {
            // Keep the board on which most of the pieces is seen.
            let mut best: Option<(f64, &str, Templates)> = None;
            for (bname, b) in &training {
                let f = render(b, s, &all, Orientation::White);
                if let Ok(mut t) = learn_from_placement(&f, &rect, &all, Orientation::White) {
                    let mass: f64 = t.data["pieces"].as_array().into_iter().flatten()
                        .filter_map(|h| h.as_str())
                        .map(|h| h.as_bytes().chunks(2).filter(|c| c[0] >= b'8').count() as f64)
                        .sum();
                    // The training board's colours mean nothing for a real board.
                    if let Some(o) = t.data.as_object_mut() { o.remove("squares"); }
                    if best.as_ref().is_none_or(|x| mass > x.0) {
                        best = Some((mass, bname, t));
                    }
                }
            }
            match best {
                Some((mass, bname, t)) => {
                    let json = serde_json::to_string(&t.data).expect("serialise");
                    std::fs::write(out.join(format!("{}.json", s.name)), &json).expect("write");
                    println!("{:14} ok   trained on {bname:8} mass {mass:.0}  {} bytes", s.name, json.len());
                }
                None => {
                    let _ = std::fs::remove_file(out.join(format!("{}.json", s.name)));
                    println!("{:14} FAIL on every training board", s.name)
                }
            }
        }
        return;
    }

    let only: Vec<&String> = a.iter().skip(3).collect();
    let tpl: Vec<(String, Templates)> = dirs(out)
        .iter()
        .filter_map(|p| {
            let t = Templates { data: serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()? };
            Some((p.file_stem()?.to_str()?.to_string(), t))
        })
        .collect();
    let (mut total, mut bad_detect, mut bad_read, mut bad_rank, mut reads, mut spent) = (0, 0, 0, 0, 0u32, 0.0f64);
    for s in &sets {
        if !only.is_empty() && !only.contains(&&s.name) {
            continue;
        }
        let Some((_, own)) = tpl.iter().find(|(n, _)| *n == s.name) else { continue };
        let mut line = String::new();
        for (bname, board) in &boards {
            for (pos, o) in [(&start, Orientation::White), (&middle, Orientation::Black)] {
                total += 1;
                let f = render(board, s, pos, o);
                let found = detect_board(&f, Site::ChessCom);
                let ok_rect = found.as_ref().is_some_and(|d| {
                    (d.x - rect.x).abs() < 4.0 && (d.y - rect.y).abs() < 4.0 && (d.size - rect.size).abs() < 6.0
                });
                if !ok_rect {
                    bad_detect += 1;
                    line += &format!(" {bname}:nodetect");
                }
                let rc = found.filter(|_| ok_rect).unwrap_or_else(|| rect.clone());
                let r = read_board(&f, &rc, own, o);
                let w = wrong(&r.placement, pos);
                if w > 0 {
                    bad_read += 1;
                    line += &format!(" {bname}:{}wrong", w);
                    for i in 0..64 {
                        if r.placement[i] != pos[i] {
                            line += &format!("[{}>{}@{i}]", pos[i], r.placement[i]);
                        }
                    }
                }
                // Which of all sets would the session pick, and does that pick read the board?
                let t0 = Instant::now();
                let mut best: Option<(&str, f32, usize)> = None;
                for (n, t) in &tpl {
                    let r = read_board(&f, &rc, t, o);
                    let unknown = r.placement.iter().filter(|c| **c == '?').count() as f32;
                    let score = r.confidence - 0.01 * unknown;
                    if best.is_none_or(|b| score > b.1) {
                        best = Some((n, score, wrong(&r.placement, pos)));
                    }
                }
                spent += t0.elapsed().as_secs_f64();
                reads += tpl.len() as u32;
                if let Some((n, _, w)) = best
                    && w > 0
                {
                    bad_rank += 1;
                    line += &format!(" {bname}:picked-{n}({w}wrong)");
                }
            }
        }
        println!("{:14}{}", s.name, if line.is_empty() { " all boards ok".to_string() } else { line });
    }
    println!(
        "\n{total} renders: {bad_detect} boards not found, {bad_read} misread by own set, {bad_rank} misread by the top-ranked set; {:.2} ms per read",
        spent * 1000.0 / reads.max(1) as f64
    );
}
