//! Read a screenshot with each bundled set and print the placement: `read_fen <png> [chesscom|lichess|rochess] [white|black]`
use fishy_vision::{Frame, Orientation, Site, Templates, detect_board, read_board};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let site = match a.get(1).map(String::as_str) { Some("lichess") => Site::Lichess, Some("rochess") => Site::RoChess, Some("duolingo") => Site::Duolingo, Some("levy") => Site::Levy, Some("tophat") => Site::TopHat, Some("generic") => Site::Generic, _ => Site::ChessCom };
    let o = if a.get(2).map(String::as_str) == Some("black") { Orientation::Black } else { Orientation::White };
    let img = image::open(&a[0]).expect("png").to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let rect = detect_board(&f, site).expect("board");
    for (name, t) in Templates::builtin_sets(site).into_iter().take(3) {
        let r = read_board(&f, &rect, &t, o);
        let s: String = r.placement.chunks(8).map(|row| row.iter().collect::<String>()).collect::<Vec<_>>().join("/");
        println!("{name:10} conf {:.2} mover {:?} {s}", r.confidence, r.mover_hint);
    }
}
