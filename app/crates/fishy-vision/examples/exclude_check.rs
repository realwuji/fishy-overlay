//! Check that `exclude_window_from_capture` really leaves a window out of a monitor capture:
//! `cargo run -p fishy-vision --example exclude_check`
use fishy_vision::{exclude_window_from_capture, grab, list_targets};

fn main() {
    let targets = list_targets().expect("targets");
    let mon = targets.iter().find(|t| t.kind == "monitor").expect("monitor");
    let win = targets
        .iter()
        .filter(|t| t.kind == "window" && t.width > 300 && t.height > 300 && !["Dock", "Window Server", "Control Centre", "Control Center", "Wallpaper"].contains(&t.app.as_str()))
        .next()
        .expect("an on-screen window");
    let wid: u32 = win.id.trim_start_matches("window:").parse().unwrap();
    exclude_window_from_capture(0);
    let a = grab(&mon.id).expect("normal grab");
    exclude_window_from_capture(wid);
    let b = grab(&mon.id).expect("grab below window");
    exclude_window_from_capture(0);
    assert_eq!((a.width, a.height), (b.width, b.height), "same frame size");
    let s = a.scale;
    let (x0, y0) = (((win.x - mon.x) as f32 * s) as u32, ((win.y - mon.y) as f32 * s) as u32);
    let (x1, y1) = ((x0 + (win.width as f32 * s) as u32).min(a.width), (y0 + (win.height as f32 * s) as u32).min(a.height));
    let (mut diff, mut n) = (0u64, 0u64);
    for y in (y0..y1).step_by(4) {
        for x in (x0..x1).step_by(4) {
            let i = ((y * a.width + x) * 4) as usize;
            let d: i32 = (0..3).map(|k| (a.rgba[i + k] as i32 - b.rgba[i + k] as i32).abs()).sum();
            if d > 30 { diff += 1; }
            n += 1;
        }
    }
    println!("excluded '{}' ({}): frame {}x{}; {:.0}% of its area changed", win.app, win.id, a.width, a.height, 100.0 * diff as f64 / n.max(1) as f64);
}
