//! chess.com's four-player start position (blue at the bottom, red has just played its first move).
use fishy_vision::Frame;
use fishy_vision::fourp::{COLOUR_NAMES, N, detect, read, verify};

const ROOK: u8 = 4;
const KNIGHT: u8 = 2;
const BISHOP: u8 = 3;
const QUEEN: u8 = 5;
const KING: u8 = 6;
const PAWN: u8 = 1;

fn frame() -> Frame {
    let img = image::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/assets/fourp_start.png"))
        .expect("asset")
        .to_rgba8();
    let (w, h) = img.dimensions();
    Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 }
}

fn piece(seat: u8, role: u8) -> u8 {
    16 * (seat + 1) + role
}

#[test]
fn finds_the_board_and_reads_all_four_armies() {
    let f = frame();
    let b = detect(&f).expect("a 14x14 board");
    assert!(verify(&f, &b));
    assert!((b.size - 1680.0).abs() < 6.0, "{b:?}");
    let r = read(&f, &b);
    assert_eq!(r.pieces, 64);
    assert_eq!(r.unknown, 0);
    assert_eq!(COLOUR_NAMES[r.bottom_colour], "blue");
    assert_eq!(r.red_seat, 3, "red is on the right");
    assert_eq!(r.last_mover, Some(3), "red's first move is highlighted");
    let at = |x: usize, y: usize| r.cells[y * N + x];
    // Bottom (blue): rooks, knights, bishops, queen left of the king.
    let back = [ROOK, KNIGHT, BISHOP, QUEEN, KING, BISHOP, KNIGHT, ROOK];
    for (k, role) in back.iter().enumerate() {
        assert_eq!(at(3 + k, 0), piece(0, *role), "bottom {k}");
        assert_eq!(at(3 + k, 1), piece(0, PAWN));
    }
    // Left (yellow) and top (green) have the king left of the queen as seen from the player.
    let other = [ROOK, KNIGHT, BISHOP, KING, QUEEN, BISHOP, KNIGHT, ROOK];
    for (k, role) in other.iter().enumerate() {
        assert_eq!(at(0, 3 + k), piece(1, *role), "left {k}");
        assert_eq!(at(3 + k, 13), piece(2, *role), "top {k}");
    }
    // Right (red): queen below the king, and the pawn in front of the king has moved two squares.
    for (k, role) in back.iter().enumerate() {
        assert_eq!(at(13, 3 + k), piece(3, *role), "right {k}");
    }
    assert_eq!(at(12, 7), 0);
    assert_eq!(at(10, 7), piece(3, PAWN));
    assert_eq!(r.highlighted.len(), 2);
    // Blue (bottom) has the lit clock: it is blue's turn.
    assert_eq!(r.to_move, Some(0));
}

#[test]
fn an_ordinary_board_is_not_a_four_player_board() {
    // Hand-made 8x8 board with the same greys: no cut corners, so it must not match.
    let (w, h) = (640u32, 640u32);
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let v = if (x / 80 + y / 80) % 2 == 0 { 218 } else { 173 };
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let f = Frame { width: w, height: h, rgba, origin_x: 0, origin_y: 0, scale: 1.0 };
    assert!(detect(&f).is_none());
}

#[test]
fn reads_a_board_inside_a_browser_page_with_green_at_the_bottom() {
    // A whole browser window: title bar above, names and clocks in the cut corners.
    let img = image::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/assets/fourp_green_bottom.png")).unwrap().to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let b = detect(&f).expect("board in a page");
    assert!((b.x - 132.0).abs() < 4.0 && (b.y - 70.0).abs() < 4.0 && (b.size - 1680.0).abs() < 6.0, "{b:?}");
    let r = read(&f, &b);
    assert_eq!(COLOUR_NAMES[r.bottom_colour], "green");
    assert_eq!(r.red_seat, 1, "red is on the left");
    assert_eq!(r.last_mover, Some(1), "red has just moved");
    // Blue is at the top-left here and has the lit clock: seat 2 (top) is to move.
    assert_eq!(r.to_move, Some(2));
    // Four cells at the top are hidden behind the "Looking for the board" toast in this capture.
    assert!(r.unknown <= 4, "{}", r.unknown);
}

#[test]
fn finds_a_sparse_midgame_board_with_highlights_in_the_middle() {
    let img = image::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/assets/fourp_midgame.png")).unwrap().to_rgba8();
    let (w, h) = img.dimensions();
    let f = Frame { width: w, height: h, rgba: img.into_raw(), origin_x: 0, origin_y: 0, scale: 1.0 };
    let b = detect(&f).expect("midgame board");
    assert!((b.x - 101.0).abs() < 4.0 && (b.y - 30.0).abs() < 4.0 && (b.size - 1680.0).abs() < 6.0, "{b:?}");
    let r = read(&f, &b);
    assert_eq!(COLOUR_NAMES[r.bottom_colour], "red");
    // Yellow, blue, red and green armies are all on the board; grey pieces are out of the game.
    assert!(r.cells.iter().any(|&c| c == 2), "grey pieces are read as dead");
    assert!(r.pieces > 30);
}
