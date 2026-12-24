use super::super::tests::{blank, set};
use super::{ACROSS, ANGLE, BORE, BORED, COPPER, CORNERS, DROPS, Edit, FIGURES, Form, HOLE, Kind, LIKE, LOCAL, Look, NET, NUMBER, PAD, Pads, Push, RADIUS, SHAPE, SIZE, TYPE, WHO, WHOM};
use crate::engine::pads;

fn look(number: &str, net: &str) -> Look {
    Look {
        number: number.into(), net: net.into(), kind: pads::SMD, shape: pads::ROUNDED, at: [1., 2.], angle: 0., size: [1., 2.], offset: [0.; 2],
        delta: [0.; 2], radius: 0.25, chamfer: 0.2, corners: [false; 4], slot: false, hole: [0.; 2], die: 0., delay: 0., property: 0, simulated: 0,
        copper: "F.Cu".into(), others: pads::OTHERS.map(|l| l == "F.Mask" || l == "F.Paste"), clearance: None, mask: None, paste: None,
        paste_share: None, join: None, gap: None, spoke: None, spoke_angle: 90., hull: false, drops: Default::default(),
    }
}
fn form() -> Form {
    let mut f = blank(Kind::Pad);
    f.pads = Pads {
        id: 5, part: "U1".into(), back: false, looks: vec![look("1", "A"), look("2", "B")], nets: vec!["A".into(), "B".into()],
        copper: vec!["F.Cu".into(), "B.Cu".into()], shown: [1, 0, 0, 0],
    };
    f.lay_out(&[]);
    f.settle();
    f
}
fn turn(f: &mut Form, name: &str, to: &str) {
    set(f, name, to);
    f.settle();
}
fn made(f: &Form) -> (usize, Look, Option<Push>) {
    match f.edit().unwrap().0 {
        Edit::Pad { id: 5, pad, to, push } => (pad, *to, push),
        _ => panic!(),
    }
}

#[test]
fn a_pad_is_changed_only_when_something_is() {
    let mut f = form();
    assert_eq!(f.edit().unwrap_err(), "Nothing is changed yet");
    assert_eq!(f.typed(NUMBER).unwrap(), "2");
    set(&mut f, SIZE[0], "40 mil");
    set(&mut f, LOCAL[3], "-10 %");
    set(&mut f, NET, "no net");
    set(&mut f, DROPS, "yes");
    let (pad, to, push) = made(&f);
    let mut want = Look { size: [1.016, 2.], paste_share: Some(-0.1), net: String::new(), ..look("2", "") };
    want.drops.on = true;
    assert_eq!((pad, to, push), (1, want, None));
    assert_eq!(f.edit().unwrap().1, "Changes pad 2 of U1");
    set(&mut f, FIGURES[0], "140");
    assert!(f.edit().is_err());
}

#[test]
fn the_rows_follow_the_type_and_shape() {
    let mut f = form();
    set(&mut f, LOCAL[0], "0.3");
    turn(&mut f, SHAPE, "circle");
    assert!(f.typed(ACROSS).is_ok() && f.typed(SIZE[0]).is_err() && f.typed(RADIUS).is_err());
    set(&mut f, ACROSS, "1.5");
    turn(&mut f, TYPE, pads::KINDS[pads::THROUGH].1);
    // What was typed before is still there.
    assert_eq!((f.typed(ACROSS).unwrap(), f.typed(LOCAL[0]).unwrap(), f.typed(BORED).unwrap()), ("1.5", "0.3", "0.8"));
    turn(&mut f, BORE, "slot");
    set(&mut f, HOLE[1], "1.2");
    set(&mut f, COPPER, pads::USED);
    let (_, to, _) = made(&f);
    assert_eq!((to.size[0], to.hole, to.slot, to.copper.as_str(), to.clearance, to.spoke_angle), (1.5, [0.8, 1.2], true, pads::USED, Some(0.3), 45.));
    turn(&mut f, SHAPE, "chamfered rectangle");
    assert!(CORNERS.iter().all(|c| f.is(c)));
    turn(&mut f, TYPE, pads::KINDS[pads::HOLE].1);
    assert!(f.typed(NUMBER).is_err() && f.index_of(NET).is_none());
    let (_, to, _) = made(&f);
    assert_eq!((to.number.as_str(), to.net.as_str(), to.size[0]), ("", "", 1.5));
}

#[test]
fn a_row_that_cannot_be_read_keeps_the_rows() {
    let mut f = form();
    set(&mut f, SIZE[0], "wide");
    turn(&mut f, SHAPE, "circle");
    assert!(!f.error.is_empty() && f.typed(SIZE[0]).unwrap() == "wide" && f.index_of(SHAPE) == Some(pads::ROUNDED));
}

#[test]
fn another_pad_shows_its_own_and_others_can_follow() {
    let mut f = form();
    set(&mut f, ANGLE, "45");
    set(&mut f, WHO, WHOM[2]);
    set(&mut f, LIKE[1], "no");
    turn(&mut f, PAD, "1 · A");
    // The angle was for the other one; whom it is for stays.
    assert_eq!((f.typed(NUMBER).unwrap(), f.typed(ANGLE).unwrap()), ("1", "0"));
    let (pad, _, push) = made(&f);
    assert_eq!((pad, push), (0, Some(Push { everywhere: true, shape: true, size: false, angle: true, layers: true, kind: true })));
}
