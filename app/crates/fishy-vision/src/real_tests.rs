//! Tests on the user's own chess.com screenshot (third-party artwork, kept in the git-ignored
//! `tests/fixtures/local/`). Every test skips (prints a notice and passes) when it is absent.

use crate::tracker::*;
use crate::*;
use image::{RgbaImage, imageops};
use std::path::PathBuf;

pub(crate) const PLACEMENT: &str = "rnbqkbnr/ppp2ppp/4p3/3p4/3P4/4P3/PPP2PPP/RNBQKBNR";
pub(crate) const RECT: BoardRect = BoardRect {
    x: 68.0,
    y: 22.0,
    size: 1056.0,
};

pub(crate) fn fixture() -> Option<RgbaImage> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/local/chesscom-midgame.png");
    if !path.exists() {
        eprintln!(
            "SKIP: {} is absent (third-party screenshot, not committed)",
            path.display()
        );
        return None;
    }
    Some(image::open(path).expect("readable png").to_rgba8())
}

pub(crate) fn frame_of(img: &RgbaImage) -> Frame {
    Frame {
        width: img.width(),
        height: img.height(),
        rgba: img.clone().into_raw(),
        origin_x: 0,
        origin_y: 0,
        scale: 1.0,
    }
}

pub(crate) fn truth() -> Placement {
    crate::test_support::placement_from_fen(PLACEMENT)
}

pub(crate) fn text(p: &Placement) -> String {
    p.iter().collect()
}

pub(crate) fn scaled(img: &RgbaImage, k: f32) -> (RgbaImage, BoardRect) {
    let (w, h) = (
        (img.width() as f32 * k).round() as u32,
        (img.height() as f32 * k).round() as u32,
    );
    (
        imageops::resize(img, w, h, imageops::FilterType::Lanczos3),
        BoardRect {
            x: RECT.x * k,
            y: RECT.y * k,
            size: RECT.size * k,
        },
    )
}

pub(crate) fn brightness(img: &RgbaImage, k: f32) -> RgbaImage {
    let mut out = img.clone();
    for p in out.pixels_mut() {
        for c in 0..3 {
            p[c] = (p[c] as f32 * k).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

pub(crate) type Rgb = [f32; 3];

pub(crate) fn hl(c: Rgb) -> Rgb {
    // chess.com-style highlight: the square under a 50% yellow overlay.
    [0.5 * c[0] + 127.5, 0.5 * c[1] + 127.5, 0.5 * c[2]]
}

/// Copy of the board with the two square colours (and their highlight tints) replaced.
/// Anti-aliased piece edges are re-blended against the new square colour, dots are re-shaded.
pub(crate) fn recolour(img: &RgbaImage, light: Rgb, dark: Rgb) -> RgbaImage {
    let s = RECT.size / 8.0;
    let mut out = img.clone();
    let mut old_bg = [[0.0f32; 3]; 64];
    for (sq, bg) in old_bg.iter_mut().enumerate() {
        let (r, c) = (sq / 8, sq % 8);
        let px = img.get_pixel(
            (RECT.x + c as f32 * s + 4.0) as u32,
            (RECT.y + r as f32 * s + s * 0.5) as u32,
        );
        *bg = [px[0] as f32, px[1] as f32, px[2] as f32];
    }
    let (ol, od) = (old_bg[0], old_bg[1]);
    let dist = |a: Rgb, b: Rgb| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    for (sq, &bo) in old_bg.iter().enumerate() {
        let (r, c) = (sq / 8, sq % 8);
        let is_light = (r + c) % 2 == 0;
        let (ref_old, ref_new) = if is_light { (ol, light) } else { (od, dark) };
        let tinted = dist(bo, ref_old) > 20.0;
        let bn = if tinted { hl(ref_new) } else { ref_new };
        let (x0, y0) = (
            (RECT.x + c as f32 * s) as u32,
            (RECT.y + r as f32 * s) as u32,
        );
        for y in y0..y0 + s as u32 {
            for x in x0..x0 + s as u32 {
                let p = img.get_pixel(x, y);
                let pv = [p[0] as f32, p[1] as f32, p[2] as f32];
                let new: Rgb = if dist(pv, bo) <= 6.0 {
                    bn
                } else {
                    let bb: f32 = bo.iter().map(|v| v * v).sum();
                    let lam = (0..3).map(|k| pv[k] * bo[k]).sum::<f32>() / bb;
                    let res = dist(pv, [bo[0] * lam, bo[1] * lam, bo[2] * lam]);
                    if (0.6..=1.03).contains(&lam) && res <= 10.0 {
                        [bn[0] * lam, bn[1] * lam, bn[2] * lam]
                    } else {
                        // Blend of a piece colour (white or near black) and the old square colour.
                        let mut best: Option<(f32, f32)> = None;
                        for cc in [255.0f32, 40.0] {
                            let cv = [cc; 3];
                            let d: Rgb = [bo[0] - cv[0], bo[1] - cv[1], bo[2] - cv[2]];
                            let dd: f32 = d.iter().map(|v| v * v).sum();
                            let beta = (0..3).map(|k| (pv[k] - cv[k]) * d[k]).sum::<f32>() / dd;
                            let fit = [
                                cv[0] + beta * d[0],
                                cv[1] + beta * d[1],
                                cv[2] + beta * d[2],
                            ];
                            let res = dist(pv, fit);
                            if (0.0..=1.0).contains(&beta)
                                && res <= 14.0
                                && best.is_none_or(|b| res < b.0)
                            {
                                best = Some((res, beta));
                            }
                        }
                        match best {
                            Some((_, beta)) => [
                                pv[0] + beta * (bn[0] - bo[0]),
                                pv[1] + beta * (bn[1] - bo[1]),
                                pv[2] + beta * (bn[2] - bo[2]),
                            ],
                            None => pv,
                        }
                    }
                };
                let o = out.get_pixel_mut(x, y);
                for k in 0..3 {
                    o[k] = new[k].round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    out
}

fn variants(img: &RgbaImage) -> Vec<(String, RgbaImage, BoardRect)> {
    let mut v = vec![("original".to_string(), img.clone(), RECT)];
    for k in [0.40f32, 0.55, 0.75, 1.30] {
        let (i, r) = scaled(img, k);
        v.push((format!("scale {k}"), i, r));
    }
    for k in [0.88f32, 1.12] {
        v.push((format!("brightness {k}"), brightness(img, k), RECT));
    }
    v.push((
        "brown theme".into(),
        recolour(img, [240.0, 217.0, 181.0], [181.0, 136.0, 99.0]),
        RECT,
    ));
    v.push((
        "blue theme".into(),
        recolour(img, [222.0, 227.0, 230.0], [140.0, 162.0, 173.0]),
        RECT,
    ));
    let (i, r) = scaled(
        &recolour(img, [240.0, 217.0, 181.0], [181.0, 136.0, 99.0]),
        0.55,
    );
    v.push(("brown theme at 55%".into(), i, r));
    let (i, r) = scaled(
        &recolour(img, [222.0, 227.0, 230.0], [140.0, 162.0, 173.0]),
        0.75,
    );
    v.push(("blue theme at 75%".into(), i, r));
    v
}

fn correct(r: &Reading) -> usize {
    let t = truth();
    (0..64).filter(|&i| r.placement[i] == t[i]).count()
}

#[test]
fn detect_learn_from_placement_read_round_trip() {
    let Some(img) = fixture() else { return };
    let frame = frame_of(&img);
    let rect = detect_board(&frame, Site::ChessCom).expect("board detected");
    assert!(
        (rect.x - RECT.x).abs() < 3.0
            && (rect.y - RECT.y).abs() < 3.0
            && (rect.size - RECT.size).abs() < 4.0,
        "{rect:?}"
    );
    let t = learn_from_placement(&frame, &rect, &truth(), Orientation::White).expect("learn");
    let r = read_board(&frame, &rect, &t, Orientation::White);
    assert_eq!(text(&r.placement), text(&truth()));
    assert!(r.confidence > 0.8, "confidence {}", r.confidence);
    // e7-e6 was the last move; the selected queen on d1 must not confuse the hint.
    assert_eq!(r.mover_hint, Some('b'));
    assert_eq!(r.last_move_squares, Some((12, 20)));
    // Kinds that do not occur get no template, others still read.
    let mut only_white = truth();
    for c in only_white.iter_mut() {
        if c.is_ascii_lowercase() {
            *c = '.';
        }
    }
    // (the screenshot still shows black pieces, so the self check must refuse this lie)
    assert!(learn_from_placement(&frame, &rect, &only_white, Orientation::White).is_err());
}

#[test]
fn learning_rejects_a_wrong_placement() {
    let Some(img) = fixture() else { return };
    let frame = frame_of(&img);
    let start = crate::test_support::start_placement();
    assert!(learn_from_placement(&frame, &RECT, &start, Orientation::White).is_err());
}

#[test]
fn builtin_templates_are_small_and_only_for_chesscom_and_lichess() {
    let t = Templates::builtin(Site::ChessCom).expect("chess.com builtin");
    let len = serde_json::to_string(&t.data).unwrap().len();
    assert!(len < 100_000, "{len} bytes");
    assert!(Recognizer::new(&t).is_some());
    let li = Templates::builtin(Site::Lichess).expect("lichess builtin");
    assert!(serde_json::to_string(&li.data).unwrap().len() < 100_000);
    assert!(Recognizer::new(&li).is_some());
    assert!(Recognizer::new(&Templates::builtin(Site::Duolingo).expect("duolingo builtin")).is_some());
    assert!(Templates::builtin(Site::Generic).is_none());
}

#[test]
fn every_bundled_set_parses_and_the_default_comes_first() {
    for site in [Site::ChessCom, Site::Lichess, Site::RoChess, Site::Duolingo, Site::Levy, Site::TopHat] {
        let sets = Templates::builtin_sets(site);
        assert_eq!(sets.first().map(|s| s.0), Some("default"), "{site:?}");
        let mut names: Vec<&str> = sets.iter().map(|s| s.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), sets.len(), "set names are unique for {site:?}");
        for (name, t) in &sets {
            assert!(Recognizer::new(t).is_some(), "{site:?}/{name}");
            assert!(serde_json::to_string(&t.data).unwrap().len() < 100_000, "{site:?}/{name}");
        }
    }
    assert!(Templates::builtin_sets(Site::ChessCom).len() >= 2);
    assert!(Templates::builtin_sets(Site::Generic).is_empty());
}

#[test]
fn builtin_templates_read_the_real_board_in_every_variant() {
    let Some(img) = fixture() else { return };
    let rec = Recognizer::new(&Templates::builtin(Site::ChessCom).unwrap()).unwrap();
    let mut failures = Vec::new();
    for (name, im, rect) in variants(&img) {
        let r = rec.read(&frame_of(&im), &rect, Orientation::White);
        let ok = correct(&r);
        println!(
            "{name:28} {ok}/64 confidence {:.2} mover {:?} last {:?}",
            r.confidence, r.mover_hint, r.last_move_squares
        );
        if ok != 64 || r.mover_hint != Some('b') {
            failures.push(format!(
                "{name}: {ok}/64 got {} mover {:?}",
                text(&r.placement),
                r.mover_hint
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn builtin_templates_after_detection_at_other_sizes() {
    let Some(img) = fixture() else { return };
    let rec = Recognizer::new(&Templates::builtin(Site::ChessCom).unwrap()).unwrap();
    for k in [0.55f32, 1.3] {
        let (im, _) = scaled(&img, k);
        let frame = frame_of(&im);
        let rect = detect_board(&frame, Site::ChessCom).expect("board detected");
        let r = rec.read(&frame, &rect, Orientation::White);
        assert_eq!(correct(&r), 64, "scale {k}: {}", text(&r.placement));
    }
}

#[test]
fn tracker_joins_the_real_game_in_progress() {
    let Some(img) = fixture() else { return };
    let rec = Recognizer::new(&Templates::builtin(Site::ChessCom).unwrap()).unwrap();
    for (name, im, rect) in variants(&img) {
        let frame = frame_of(&im);
        let mut tr = PositionTracker::new();
        let mut states = Vec::new();
        for _ in 0..3 {
            let r = rec.read(&frame, &rect, Orientation::White);
            states.push(tr.update(&r));
        }
        assert_eq!(states[0].state, TrackState::NeedsCalibration, "{name}");
        let last = &states[2];
        assert_eq!(last.state, TrackState::Tracking, "{name}");
        let fen = last.fen.clone().expect("fen");
        let mut parts = fen.split(' ');
        assert_eq!(parts.next(), Some(PLACEMENT), "{name}");
        assert_eq!(parts.next(), Some("w"), "{name}: {fen}");
        assert_eq!(
            states[1].state,
            TrackState::Tracking,
            "{name}: tracking after two readings"
        );
    }
}

// ---------------------------------------------------------------------------
// mid-game calibration on private Lichess screenshots (local validation only)
// ---------------------------------------------------------------------------

const LICHESS_DIR: &str = "/private/tmp/claude-501/-Users-ahmed-fishy-engine/8ec90d43-9535-4602-8da4-c1b3ececeb14/images";
/// Brown board, black at the bottom, arrows over a few pieces.
const LICHESS_1: &str = "r1bqkbnr/ppp1pppp/2n5/3p4/3P4/2N2N2/PPP1PPPP/R1BQKB1R";
/// Same set, clean, an endgame (no rooks, one knight).
const LICHESS_2: &str = "3N4/5pb1/3Q3p/4pk2/1P6/8/b1P2PPP/2K5";

fn lichess(n: u8) -> Option<(Frame, BoardRect)> {
    let path = PathBuf::from(LICHESS_DIR).join(format!("{n}.png"));
    if !path.exists() {
        eprintln!("SKIP: lichess screenshot {n} is absent (private, not committed)");
        return None;
    }
    let img = image::open(path).ok()?.to_rgba8();
    let f = frame_of(&img);
    let rect = detect_board(&f, Site::Lichess)?;
    Some((f, rect))
}

fn wrong(t: &Templates, f: &Frame, r: &BoardRect, o: Orientation, want: &Placement) -> usize {
    let got = read_board(f, r, t, o);
    (0..64).filter(|&i| got.placement[i] != want[i]).count()
}

#[test]
fn midgame_calibration_on_real_lichess_screenshots() {
    let (Some((f1, r1)), Some((f2, r2))) = (lichess(1), lichess(2)) else { return };
    let p1 = placement_of_fen(LICHESS_1).unwrap();
    let p2 = placement_of_fen(LICHESS_2).unwrap();
    let b = Orientation::Black;

    // 1: arrows over a few pieces, a middlegame with every kind present but one knight pair.
    let a1 = learn_from_placement_auto(&f1, &r1, &p1, None).expect("learn from 1");
    assert_eq!(a1.orientation, b);
    let w11 = wrong(&a1.templates, &f1, &r1, b, &p1);
    eprintln!("real: 1->1 wrong {w11}, missing {:?}", missing_kind_names(&a1.kinds_seen));
    assert!(w11 <= 4);

    // 2: an endgame; either learns with the right orientation or refuses, never guesses wrong.
    match learn_from_placement_auto(&f2, &r2, &p2, None) {
        Ok(a2) => {
            assert_eq!(a2.orientation, b);
            let w22 = wrong(&a2.templates, &f2, &r2, b, &p2);
            eprintln!("real: 2->2 wrong {w22}, missing {:?}", missing_kind_names(&a2.kinds_seen));
            let cross = wrong(&a2.templates, &f1, &r1, b, &p1);
            let cross_back = wrong(&a1.templates, &f2, &r2, b, &p2);
            eprintln!("real: 2->1 wrong {cross}, 1->2 wrong {cross_back}");
            let m = merge_templates(&a1.templates, &a2.templates, &f2, &r2, &p2, b);
            assert!(m.merged, "same set from the same site merges");
            assert!(wrong(&m.templates, &f2, &r2, b, &p2) <= 4);
            assert!(wrong(&m.templates, &f1, &r1, b, &p1) <= 4);
            eprintln!(
                "real: merged={} reads 1: {}, reads 2: {}",
                m.merged,
                wrong(&m.templates, &f1, &r1, b, &p1),
                wrong(&m.templates, &f2, &r2, b, &p2)
            );
        }
        Err(e) => {
            let m = e.to_string();
            eprintln!("real: 2 refused: {m}");
            assert!(m.contains("which side") || m.contains("not recognised"), "{m}");
        }
    }
}

/// Trap Door's marble board: dark squares nearly as dark as the page, white pieces on white marble.
#[test]
fn trap_door_marble_board_is_found_and_read() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/local/chesscom-trapdoor.png");
    let Ok(img) = image::open(&path) else {
        eprintln!("SKIP: {} is absent", path.display());
        return;
    };
    let frame = frame_of(&img.to_rgba8());
    let rect = detect_board(&frame, Site::ChessCom).expect("board detected");
    let ranked = rank_builtin_sets(Site::ChessCom, &frame, &rect);
    assert_eq!(ranked[0].0, "trap door", "{:?}", &ranked[..2]);
    let t = Templates::builtin_set(Site::ChessCom, "trap door").unwrap();
    let r = read_board(&frame, &rect, &t, Orientation::White);
    let want = crate::test_support::placement_from_fen("r3k1nr/1pp2ppp/p1p5/2b1P3/4P1b1/5N2/PPP1KPPP/RNB4R");
    assert_eq!(text(&r.placement), text(&want));
    assert_eq!(r.mover_hint, Some('w'), "the blue highlight shows White moved");
}

// A real Trap Door game (watched), at every state of the countdown and after the drop.
fn trap_door_shot(name: &str) -> Option<Frame> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/local/trapdoor-{name}.png"));
    let Ok(img) = image::open(&path) else {
        eprintln!("SKIP: {} is absent", path.display());
        return None;
    };
    Some(frame_of(&img.to_rgba8()))
}

fn shrunk(f: &Frame, k: f32) -> Frame {
    let img = RgbaImage::from_raw(f.width, f.height, f.rgba.clone()).unwrap();
    let (w, h) = ((f.width as f32 * k) as u32, (f.height as f32 * k) as u32);
    frame_of(&imageops::resize(&img, w, h, imageops::FilterType::Triangle))
}

#[test]
fn trap_door_countdown_is_read() {
    let shots = [
        ("12", 12), ("11", 11), ("11big", 11), ("10", 10), ("9", 9), ("8", 8), ("7", 7), ("6", 6), ("5", 5), ("5b", 5),
        ("4", 4), ("3", 3), ("2", 2), ("1", 1), ("0", 0),
    ];
    let mut wrong = Vec::new();
    for (name, left) in shots {
        let Some(full) = trap_door_shot(name) else { return };
        for k in [1.0, 0.8, 1.4] {
            let f = shrunk(&full, k);
            let rect = detect_board(&f, Site::ChessCom).unwrap_or_else(|| panic!("{name} x{k}: no board"));
            let got = read_trap_signs(&f, &rect);
            if got != (TrapSigns { moves_left: Some(left), ring: Some(true) }) {
                wrong.push(format!("{name} x{k} {rect:?}: {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn trap_door_game_joined_late_is_followed_through_the_drop() {
    let Some(first) = trap_door_shot("3") else { return };
    let rect = detect_board(&first, Site::ChessCom).unwrap();
    let t = Templates::builtin_set(Site::ChessCom, "trap door").unwrap();
    let rec = Recognizer::new(&t).unwrap();
    let mut pipe = BoardPipeline::with_variant(OrientationMode::Auto, GameVariant::TrapDoor);
    let steps = [
        ("3", "r2q3r/ppp1kppp/2n2n2/2p1p3/2b1P3/2NP1N2/PPPKQPPP/R6R w - - 0 10"),
        ("2", "r2q3r/ppp1kppp/2n2n2/2pbp3/4P3/3P1N2/PPPKQPPP/R6R w - - 0 11"),
        ("1", "r6r/ppp1kppp/2n2n2/2pqp3/8/3P1N2/PPPKQPPP/R6R w - - 0 12"),
        ("0", "r6r/ppp1kppp/2n2n2/2pqp3/2P5/3P1N2/PP1KQPPP/R6R b - - 0 12"),
        ("drop", "8/1pp1kpp1/2nq1n2/2p1p3/2P5/3P1N2/1P1KQPP1/8 w - - 1 13"),
        ("late2", "8/1ppnkpp1/2nq4/2p1p3/2P5/2KP1N2/1P2QPP1/8 w - - 3 14"),
    ];
    for (i, (name, want)) in steps.into_iter().enumerate() {
        let f = trap_door_shot(name).unwrap();
        assert!(verify_board(&f, &rect, Site::ChessCom) || verify_inner_board(&f, &rect), "{name}: board kept");
        let mut last = None;
        for k in 0..8 {
            last = pipe.process(&rec, &f, &rect, Site::ChessCom, i == 0 && k == 0).tracked.fen;
        }
        let pick = |s: &str| s.split(' ').enumerate().filter(|(i, _)| [0, 1, 5].contains(i)).map(|(_, x)| x.to_string()).collect::<Vec<_>>();
        assert_eq!(last.as_deref().map(pick), Some(pick(want)), "{name}");
    }
}

#[test]
fn trap_door_board_is_found_after_the_drop() {
    let Some(before) = trap_door_shot("0") else { return };
    let want = detect_board(&before, Site::ChessCom).unwrap();
    for name in ["drop", "late", "late2"] {
        let f = trap_door_shot(name).unwrap();
        assert_eq!(read_trap_signs(&f, &want), TrapSigns { moves_left: None, ring: Some(false) }, "{name}");
        for k in [1.0, 0.75, 1.5, 2.3] {
            let small = shrunk(&f, k);
            let t0 = std::time::Instant::now();
            assert_eq!(detect_board(&small, Site::ChessCom), None, "{name}");
            let r = detect_dropped_board(&small).unwrap_or_else(|| panic!("{name} x{k}: not found"));
            eprintln!("{name} x{k}: {:?}", t0.elapsed());
            let off = (r.x / k - want.x).abs().max((r.y / k - want.y).abs()).max((r.size / k - want.size).abs());
            assert!(off < 3.0, "{name} x{k}: {r:?} instead of {want:?}");
        }
    }
    // Before the drop there is nothing for it to find.
    assert_eq!(detect_dropped_board(&before), None);
    // Joined only now: read, oriented and followed.
    let rec = Recognizer::new(&Templates::builtin_set(Site::ChessCom, "trap door").unwrap()).unwrap();
    let mut pipe = BoardPipeline::with_variant(OrientationMode::Auto, GameVariant::TrapDoor);
    for (name, want) in [
        ("drop", "8/1pp1kpp1/2nq1n2/2p1p3/2P5/3P1N2/1P1KQPP1/8 w"),
        ("late2", "8/1ppnkpp1/2nq4/2p1p3/2P5/2KP1N2/1P2QPP1/8 w"),
    ] {
        let f = trap_door_shot(name).unwrap();
        let r = detect_dropped_board(&f).unwrap();
        let mut fen = None;
        for k in 0..12 {
            fen = pipe.process(&rec, &f, &r, Site::ChessCom, k == 0).tracked.fen;
        }
        assert!(fen.as_deref().is_some_and(|x| x.starts_with(want)), "{name}: {fen:?}");
        assert!(GameVariant::TrapDoor.dropped(&GameVariant::TrapDoor.parse(&fen.unwrap()).unwrap()));
    }
}

/// Move a pixel from a square of colour `a` to one of colour `b`: the square itself changes, edge
/// pixels (a mix of the square and a near-black outline) are mixed anew, the piece stays.
fn onto(p: [f32; 3], a: [f32; 3], b: [f32; 3], white: bool) -> [f32; 3] {
    const INK: f32 = 30.0;
    let v: [f32; 3] = std::array::from_fn(|c| p[c] - a[c]);
    let d = a.map(|x| INK - x);
    let dot = |p: [f32; 3], q: [f32; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let t = dot(v, d) / dot(d, d);
    let off = (0..3).map(|c| (v[c] - t * d[c]).abs()).fold(0.0, f32::max);
    let flat = v.iter().all(|c| c.abs() < 5.0);
    if flat || (off < 9.0 && (0.02..0.9).contains(&t) && (!white || p[0] < 240.0)) {
        std::array::from_fn(|c| b[c] + t.max(0.0) * (INK - b[c]))
    } else {
        p
    }
}

/// A board of its own piece set, learned from a start position. It must also read at other sizes,
/// win the ranking under chess.com, and read every man on both square colours, highlighted, and
/// from Black's side.
fn check_special_board(site: Site, file: &str, set: Option<&str>, sizes: &[f32]) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/local").join(file);
    let Ok(img) = image::open(&path) else {
        eprintln!("SKIP: {} is absent", path.display());
        return;
    };
    let full = frame_of(&img.to_rgba8());
    let start = crate::test_support::placement_from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR");
    let t = Templates::builtin(site).unwrap();
    let rec = Recognizer::new(&t).unwrap();
    for &k in sizes {
        let f = shrunk(&full, k);
        let rect = detect_board(&f, site).unwrap_or_else(|| panic!("x{k}: no board"));
        let mut pipe = BoardPipeline::new(OrientationMode::Auto);
        let mut last = None;
        for i in 0..6 {
            last = pipe.process(&rec, &f, &rect, site, i == 0).tracked.fen;
        }
        assert!(last.as_deref().is_some_and(|x| x.starts_with("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w")), "x{k}: {last:?}");
        let Some(set) = set else { continue };
        let ranked = rank_builtin_sets(Site::ChessCom, &f, &rect);
        assert_eq!(ranked[0].0, set);
        // More than the margin a session asks for before it switches sets.
        assert!(ranked[0].1 > ranked[1].1 + 0.06, "x{k}: {:?}", &ranked[..2]);
    }

    let rect = detect_board(&full, site).unwrap();
    let s = rect.size / 8.0;
    let (w, n) = (full.width as usize, s as usize - 4);
    let corner = |i: usize| ((rect.x + (i % 8) as f32 * s) as usize + 2, (rect.y + (i / 8) as f32 * s) as usize + 2);
    let bg = |i: usize| {
        let (x, y) = corner(if (i / 8 + i % 8) % 2 == 0 { 18 } else { 19 });
        let j = ((y + n / 2) * w + x + n / 2) * 4;
        [full.rgba[j], full.rgba[j + 1], full.rgba[j + 2]].map(f32::from)
    };
    let put = |g: &mut Frame, from: usize, to: usize, a, b, white| {
        let ((fx, fy), (tx, ty)) = (corner(from), corner(to));
        let src = g.rgba.clone();
        for y in 0..n {
            for x in 0..n {
                let (i, j) = (((fy + y) * w + fx + x) * 4, ((ty + y) * w + tx + x) * 4);
                let q = onto([src[i], src[i + 1], src[i + 2]].map(f32::from), a, b, white);
                g.rgba[j..j + 3].copy_from_slice(&q.map(|v| v as u8));
            }
        }
    };
    let (mut f, mut want) = (full.clone(), start);
    for (k, from) in [1, 2, 3, 4, 5, 7, 12, 62, 61, 59, 60, 57, 56, 52].into_iter().enumerate() {
        for to in [16 + k, 33 + k] {
            put(&mut f, from, to, bg(from), bg(to), start[from].is_ascii_uppercase());
            want[to] = start[from];
        }
    }
    for k in [1.0, 0.6] {
        let g = shrunk(&f, k);
        let r = read_board(&g, &detect_board(&g, site).unwrap(), &t, Orientation::White);
        assert_eq!(text(&r.placement), text(&want), "x{k}");
    }
    // Yellow last-move highlights under men of both colours.
    let mut g = f.clone();
    for sq in [25, 26, 33, 36, 42, 43, 52, 53] {
        let new = if (sq / 8 + sq % 8) % 2 == 0 { [245.0, 246.0, 130.0] } else { [185.0, 202.0, 67.0] };
        put(&mut g, sq, sq, bg(sq), new, want[sq].is_ascii_uppercase());
    }
    let r = read_board(&g, &rect, &t, Orientation::White);
    assert_eq!(text(&r.placement), text(&want), "highlighted");
    // The same pieces seen from Black's side.
    let r = read_board(&f, &rect, &t, Orientation::Black);
    let turned: Placement = std::array::from_fn(|i| want[63 - i]);
    assert_eq!(text(&r.placement), text(&turned));
}

/// Coach Levy's pieces: the white ones are almost the colour of the light squares.
#[test]
fn levy_board_is_read() {
    check_special_board(Site::Levy, "levy-start.png", Some("levy"), &[1.0, 0.9, 0.75, 0.66, 0.58, 0.5, 0.46, 1.3, 1.6]);
}

/// A gradient on every square, and a black king in a top hat.
#[test]
fn top_hat_board_is_read() {
    check_special_board(Site::TopHat, "tophat-start.png", None, &[1.0, 0.75, 0.58, 0.46, 0.4, 1.3]);
}
