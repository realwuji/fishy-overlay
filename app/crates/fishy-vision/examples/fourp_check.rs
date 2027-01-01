//! `fourp_check <png>`: print what the four-player reader sees.
use fishy_vision::fourp::{detect, read, N, COLOUR_NAMES};
use fishy_vision::Frame;
fn main() {
    let path = std::env::args().nth(1).expect("png");
    let img = image::open(&path).expect("png").to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let Some(b) = detect(&f) else { println!("no board: {}", fishy_vision::fourp::detect_debug(&f)); return };
    println!("board {b:?}");
    let r = read(&f, &b);
    println!("bottom {} red seat {} last mover {:?} pieces {} unknown {} highlighted {:?}", COLOUR_NAMES[r.bottom_colour], r.red_seat, r.last_mover, r.pieces, r.unknown, r.highlighted);
    let sets: [&[u8; 6]; 4] = [b"PNBRQK", b"pnbrqk", b"123456", b"stuvwx"];
    for y in (0..N).rev() {
        let row: String = (0..N).map(|x| match r.cells[y * N + x] { 0 => '.', 1 => '#', 2 => '%', c => sets[(c / 16 - 1) as usize][(c % 16 - 1) as usize] as char }).collect();
        println!("{row}");
    }
}
