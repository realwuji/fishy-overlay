//! Class map and template scores of one screen square:
//! `cargo run -p fishy-vision --example square_debug -- <png> <templates.json> <row> <col>`
use fishy_vision::{Frame, Recognizer, Site, Templates, detect_board};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let img = image::open(&a[0]).expect("png").to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let rect = detect_board(&f, Site::ChessCom).expect("board");
    let t = Templates { data: serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap() };
    let rec = Recognizer::new(&t).expect("templates");
    print!("{}", rec.debug_square(&f, &rect, a[2].parse().unwrap(), a[3].parse().unwrap()));
}
