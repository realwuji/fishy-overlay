use fishy_vision::{Frame, Site};
fn main() {
    let png = std::env::args().nth(1).unwrap();
    let img = image::open(&png).unwrap().to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    print!("{}", fishy_vision::detect::detect_debug(&f, Site::ChessCom));
}
