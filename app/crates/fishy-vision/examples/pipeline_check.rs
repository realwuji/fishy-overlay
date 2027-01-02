//! Run the orientation + tracking pipeline on one screenshot repeatedly:
//! `pipeline_check <png> [chesscom|lichess|rochess] [set]`
use fishy_vision::{BoardPipeline, Frame, OrientationMode, Recognizer, Site, Templates, detect_board};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let site = match a.get(1).map(String::as_str) { Some("lichess") => Site::Lichess, Some("rochess") => Site::RoChess, Some("duolingo") => Site::Duolingo, Some("levy") => Site::Levy, Some("tophat") => Site::TopHat, Some("generic") => Site::Generic, _ => Site::ChessCom };
    let img = image::open(&a[0]).expect("png").to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let rect = detect_board(&f, site).expect("board");
    let t = match a.get(2) { Some(n) => Templates::builtin_set(site, n).expect("set"), None => Templates::builtin(site).expect("builtin") };
    let rec = Recognizer::new(&t).expect("templates");
    let mut p = BoardPipeline::new(OrientationMode::Auto);
    for i in 0..12 {
        let o = p.process(&rec, &f, &rect, site, i == 0);
        println!("frame {i}: state {:?} orient {:?} fen {:?} status {:?} conf {:.2}", o.tracked.state, o.orientation, o.tracked.fen, o.status, o.tracked.confidence);
    }
}
