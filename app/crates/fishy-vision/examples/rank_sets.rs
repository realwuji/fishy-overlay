//! Which bundled piece set reads a screenshot best: `cargo run -p fishy-vision --example rank_sets -- <png> [chesscom|lichess|rochess]`
use fishy_vision::{Frame, Site, detect_board, rank_builtin_sets};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let site = match a.get(1).map(String::as_str) { Some("lichess") => Site::Lichess, Some("rochess") => Site::RoChess, Some("duolingo") => Site::Duolingo, Some("levy") => Site::Levy, Some("tophat") => Site::TopHat, _ => Site::ChessCom };
    let img = image::open(&a[0]).expect("png").to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let rect = detect_board(&f, site).expect("board");
    for (name, score) in rank_builtin_sets(site, &f, &rect) { println!("{name:12} {score:.3}"); }
}
