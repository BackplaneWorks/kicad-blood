//! A review picture without a window: `cargo run --example review -- FILE OUT.png '{"nets":["GND"],"refs":["U1"]}'`
use kicad_blood_gpui::{canvas, engine::Document, review_focus::ReviewFocus};
use std::{path::Path, sync::Arc};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, out, focus] = &args[..] else { return Err("usage: review FILE OUT.png JSON".into()) };
    let focus: ReviewFocus = serde_json::from_str(focus)?;
    let mut doc = Document::open(Path::new(file))?;
    let start = std::time::Instant::now();
    let review = doc.review(&focus)?;
    let nets: Vec<_> = review.nets.iter().map(|n| (&n.name, n.unrouted)).collect();
    println!("{:?} nets {nets:?} parts {:?} missing {:?}", start.elapsed(), review.parts, review.missing);
    let mut scene = doc.scene()?;
    let [x, y, r, b] = review.bounds.filter(|_| focus.zoom).unwrap_or(scene.bounds());
    scene.review = Some(Arc::new(review));
    let scale = (1600. / (r - x)).min(1000. / (b - y));
    let start = std::time::Instant::now();
    std::fs::write(out, canvas::capture_png(&scene, ([(x + r) / 2., (y + b) / 2.], scale), 1600, 1000)?)?;
    println!("picture {:?}", start.elapsed());
    Ok(())
}
