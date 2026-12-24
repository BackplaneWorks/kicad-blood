//! Pads and pins: parts of a footprint or symbol that can be pointed at but not edited alone.
use super::*;

/// One pad or pin of a placed part.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    /// What it was asked for by, which finds it again after an edit.
    pub address: String,
    pub uuid: Option<String>,
    /// The footprint or symbol it belongs to.
    pub parent: u64,
    /// Its pad or pin number.
    pub number: String,
    pub bounds: crate::canvas::Rect,
}

impl Doc {
    /// By its own UUID, or as `U3.5`: the part's reference or UUID, a dot and the number.
    pub(super) fn find_child(&mut self, address: &str) -> R<Child> {
        let address = address.trim();
        let missing = || format!("Unknown pad or pin {address}");
        let words = uuid_words(address);
        let part = match words {
            Some(_) => None,
            None => {
                let (part, number) = address.split_once('.').ok_or_else(missing)?;
                let id = Session::find(self, part)?;
                Some((*self.index.get(&id).ok_or_else(missing)? as u32, number))
            }
        };
        for t in self.items.iter().filter(|t| matches!(t.kind, KB_ITEM_PAD | KB_ITEM_PIN)) {
            let number = self.text_at(t.name_off, t.name_len)?;
            let found = match part {
                Some((parent, wanted)) => t.parent == parent && number == wanted,
                None => Some((t.uuid_hi, t.uuid_lo)) == words,
            };
            if !found {
                continue;
            }
            let mm = |v: i64| v as f64 / 1e6;
            return Ok(Child {
                address: address.into(),
                uuid: (t.uuid_hi | t.uuid_lo != 0).then(|| uuid_text(t.uuid_hi, t.uuid_lo)),
                parent: *self.ids.get(t.parent as usize).ok_or_else(missing)?,
                number: number.into(),
                bounds: [mm(t.x0), mm(t.y0), mm(t.x1), mm(t.y1)],
            });
        }
        Err(missing())
    }
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD, its schematic and the real Blood library"]
fn pads_and_pins_are_found_by_uuid_and_number() {
    let board = std::path::PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    for (ext, part, child) in [("kicad_pcb", "footprint", "pad"), ("kicad_sch", "symbol", "pin")] {
        let path = board.with_extension(ext);
        let root = sexpr::parse(&fs::read_to_string(&path).unwrap()).unwrap();
        let mut doc = Document::open(&path).unwrap();
        let mut seen = 0;
        for p in root.all(part) {
            let id = p.get("uuid").unwrap().arg(0);
            let parent = doc.find(&id).unwrap();
            for c in p.all(child).filter(|c| c.get("uuid").is_some()) {
                let (number, uuid) = (c.arg(0), c.get("uuid").unwrap().arg(0));
                let found = doc.child(&uuid).unwrap();
                assert_eq!((found.uuid, &found.number, found.parent), (Some(uuid.clone()), &number, parent));
                assert!(doc.find(&uuid).is_err(), "it must not stand for its part");
                if !number.is_empty() {
                    let again = doc.child(&format!("{id}.{number}")).unwrap();
                    assert_eq!((again.parent, &again.number), (parent, &number));
                }
                seen += 1;
            }
        }
        assert!(seen > 0 && doc.child("NOPE1.1").is_err() && doc.child("NOPE1").is_err());
        eprintln!("{ext}: {seen} found");
    }
}
