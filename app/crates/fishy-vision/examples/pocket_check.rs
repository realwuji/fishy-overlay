//! `pocket_check <png> [chesscom|...] [white|black]` - print the Crazyhouse pockets seen.
use fishy_vision::{Frame, Orientation, Recognizer, Site, Templates, detect_board, read_icons, read_pockets};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let site = match a.get(1).map(String::as_str) { Some("lichess") => Site::Lichess, Some("rochess") => Site::RoChess, Some("duolingo") => Site::Duolingo, Some("levy") => Site::Levy, Some("tophat") => Site::TopHat, Some("generic") => Site::Generic, _ => Site::ChessCom };
    let o = if a.get(2).map(String::as_str) == Some("black") { Orientation::Black } else { Orientation::White };
    let img = image::open(&a[0]).expect("png").to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let rect = detect_board(&f, site).expect("board");
    let t = Templates::builtin(site).expect("builtin");
    let rec = Recognizer::new(&t).expect("templates");
    let _ = ();
    println!("board {rect:?}");
    println!("icons {:?}", read_icons(&f, &rect, o, &rec));
    println!("pockets {:?}", read_pockets(&f, &rect, o, &rec));
}
