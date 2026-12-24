//! Backplane (PATCH.md): path vertices that stay on the GPU between frames, as `blade/kept_vertices.rs` does on Linux.
//!
//! Metal retains the buffers a command buffer draws from until it has run, and a place in a page is written once, so
//! neither a wait nor a copy pass is needed here.

use crate::{Path, PathVertex, Pixels, ScaledPixels};
use collections::FxHashMap;
use metal::MTLResourceOptions;
use std::sync::{Arc, Weak};

type Vertices = Vec<PathVertex<Pixels>>;

const VERTEX: u64 = 16;
/// Vertices in a page. A path with more has a page to itself.
const PAGE: u64 = 1 << 20;
/// A frame with fewer keeps none.
const FEW: usize = 20_000;
/// Vertices held at most: 512 MB. What does not fit is sent every frame.
const HELD: u64 = 1 << 25;

struct Kept {
    /// Never upgraded to be read, but while it lives nothing else can have the address that names it.
    owner: Weak<Vertices>,
    count: u64,
    at: Option<(usize, u64)>,
    seen: bool,
}

struct Page {
    buffer: metal::Buffer,
    size: u64,
    used: u64,
    live: u64,
}

#[derive(Default)]
pub(super) struct KeptVertices {
    kept: FxHashMap<usize, Kept>,
    pages: Vec<Option<Page>>,
    /// Where the vertices of each path of the frame are.
    places: Vec<Option<(usize, u64)>>,
}

impl KeptVertices {
    /// The page and first vertex of the frame's path, when it is kept.
    pub(super) fn place(&self, path: usize) -> Option<(usize, u64)> {
        self.places.get(path).copied().flatten()
    }

    pub(super) fn page(&self, page: usize) -> Option<&metal::BufferRef> {
        Some(&self.pages.get(page)?.as_ref()?.buffer)
    }

    /// The vertices of those of `paths` that are not kept, one after the other. `first` is their place in the scene.
    pub(super) fn fresh(&self, device: &metal::Device, paths: &[Path<ScaledPixels>], first: usize) -> Option<metal::Buffer> {
        let fresh = || paths.iter().enumerate().filter(|(i, _)| self.place(first + i).is_none()).map(|(_, path)| &path.vertices);
        let count: u64 = fresh().map(|v| v.len() as u64).sum();
        if count == 0 {
            return None;
        }
        let buffer = device.new_buffer(count * VERTEX, MTLResourceOptions::StorageModeShared);
        let mut at = 0;
        for vertices in fresh() {
            write(&buffer, at, vertices);
            at += vertices.len() as u64;
        }
        Some(buffer)
    }

    /// Once a frame, before its passes.
    pub(super) fn prepare(&mut self, device: &metal::Device, paths: &[Path<ScaledPixels>]) {
        const { assert!(size_of::<PathVertex<Pixels>>() as u64 == VERTEX) };
        self.forget();
        self.places.clear();
        if paths.iter().map(|path| path.vertices.len()).sum::<usize>() < FEW {
            return;
        }
        for path in paths {
            let count = path.vertices.len() as u64;
            let mut at = None;
            if count > 0 {
                let kept = self.kept.entry(Arc::as_ptr(&path.vertices) as usize).or_insert_with(|| Kept {
                    owner: Arc::downgrade(&path.vertices),
                    count,
                    at: None,
                    seen: false,
                });
                // Nobody but the frame's scene holds the vertices of a path made anew each frame.
                let lasting = kept.seen || Arc::strong_count(&path.vertices) > 1;
                kept.seen = true;
                if lasting && kept.at.is_none() {
                    kept.at = room(&mut self.pages, device, count);
                    if let Some((page, start)) = kept.at
                        && let Some(page) = &self.pages[page]
                    {
                        write(&page.buffer, start, &path.vertices);
                    }
                }
                at = kept.at;
            }
            self.places.push(at);
        }
    }

    /// Lets go of the vertices whose owners are gone, and of the pages with none left.
    fn forget(&mut self) {
        let pages = &mut self.pages;
        self.kept.retain(|_, kept| {
            if kept.owner.strong_count() > 0 {
                return true;
            }
            if let Some(page) = kept.at.and_then(|(page, _)| pages[page].as_mut()) {
                page.live -= kept.count;
            }
            false
        });
        // Mostly holes: start again, this frame writes what is still drawn.
        let used: u64 = pages.iter().flatten().map(|page| page.used).sum();
        let live: u64 = pages.iter().flatten().map(|page| page.live).sum();
        let again = used > 2 * live && used > 4 * PAGE;
        if again {
            self.kept.values_mut().for_each(|kept| kept.at = None);
        }
        for slot in pages.iter_mut() {
            if slot.as_ref().is_some_and(|page| again || page.live == 0) {
                *slot = None;
            }
        }
        while pages.last().is_some_and(Option::is_none) {
            pages.pop();
        }
    }
}

/// Writes `vertices` into a shared buffer from its vertex `at` on.
fn write(buffer: &metal::BufferRef, at: u64, vertices: &Vertices) {
    assert!((at + vertices.len() as u64) * VERTEX <= buffer.length());
    // SAFETY: the place is within the buffer, no frame draws from it yet, and a vertex is four `f32` in a `repr(C)` struct.
    unsafe {
        std::ptr::copy_nonoverlapping(
            vertices.as_ptr() as *const u8,
            (buffer.contents() as *mut u8).add((at * VERTEX) as usize),
            vertices.len() * VERTEX as usize,
        );
    }
}

fn room(pages: &mut Vec<Option<Page>>, device: &metal::Device, count: u64) -> Option<(usize, u64)> {
    // The last page made has the room if any has.
    if let Some((i, page)) = pages.iter_mut().enumerate().rev().find_map(|(i, page)| Some((i, page.as_mut()?)))
        && page.size - page.used >= count
    {
        page.used += count;
        page.live += count;
        return Some((i, page.used - count));
    }
    let size = count.max(PAGE);
    let held: u64 = pages.iter().flatten().map(|page| page.size).sum();
    if held + size > HELD {
        return None;
    }
    let buffer = device.new_buffer(size * VERTEX, MTLResourceOptions::StorageModeShared);
    pages.push(Some(Page { buffer, size, used: count, live: count }));
    Some((pages.len() - 1, 0))
}
