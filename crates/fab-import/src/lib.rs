//! Reads manufacturing packages (zips, folders, loose files) into drawable layers.

pub mod commands;
pub mod detect;
pub mod excellon;
pub mod gerber;
mod macros;
mod package;
pub mod tables;

pub use detect::{Role, Side};
pub use tables::{Part, Table, TableKind};
pub use package::{Format, Layer, OtherFile, Package, Progress, load};

use fab_geom::{BBox, Contour, Shapes};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth knowing, nothing is missing.
    Info,
    /// Something may be drawn wrongly or is missing.
    Warning,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub severity: Severity,
    pub text: String,
}

impl Note {
    pub fn info(text: impl Into<String>) -> Self {
        Note { severity: Severity::Info, text: text.into() }
    }
    pub fn warn(text: impl Into<String>) -> Self {
        Note { severity: Severity::Warning, text: text.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Flash,
    Line,
    Arc,
    Region,
    Hole,
    Slot,
}

/// One drawn thing, kept so the user can point at it.
#[derive(Clone, Debug)]
pub struct Object {
    pub kind: ObjectKind,
    /// False when it erases what was drawn before it.
    pub dark: bool,
    pub contours: Vec<Contour>,
    pub bbox: BBox,
    /// Index into [`Artwork::tools`]; none for regions.
    pub tool: Option<u32>,
    /// Index into [`Artwork::nets`].
    pub net: Option<u32>,
    /// Index into [`Artwork::pins`].
    pub pin: Option<u32>,
    /// The command that draws it, such as `D03` or `G85`.
    pub written: &'static str,
    /// Line in the file, counted from 1. Only drill files know it.
    pub line: Option<u32>,
}

/// An aperture or drill tool and how often it was used.
#[derive(Clone, Debug)]
pub struct Tool {
    pub code: i32,
    pub name: String,
    /// Diameter in millimetres when it is round.
    pub diameter: Option<f64>,
    pub flashes: usize,
    pub strokes: usize,
}

/// Everything drawn by one file.
#[derive(Clone, Debug, Default)]
pub struct Artwork {
    pub objects: Vec<Object>,
    pub tools: Vec<Tool>,
    pub nets: Vec<String>,
    pub pins: Vec<String>,
    /// Final area after applying all dark and clear objects.
    pub shapes: Shapes,
    /// Extents of the drawn area.
    pub bbox: Option<BBox>,
    /// Extents of line centres, which is the true size for an outline layer.
    pub centre_bbox: Option<BBox>,
    pub generator: Option<String>,
    /// What the file is written with.
    pub commands: Vec<commands::Used>,
    /// Slots of a drill file that are drilled hit by hit.
    pub rows: Vec<commands::Row>,
    pub notes: Vec<Note>,
}

impl Artwork {
    /// Merge the objects into the final area.
    pub(crate) fn finish(&mut self) {
        let mut shapes = Shapes::new();
        let mut i = 0;
        while i < self.objects.len() {
            let dark = self.objects[i].dark;
            let mut batch: Vec<Contour> = Vec::new();
            while i < self.objects.len() && self.objects[i].dark == dark {
                batch.extend(self.objects[i].contours.iter().cloned());
                i += 1;
            }
            shapes = match (dark, shapes.is_empty()) {
                (true, true) => fab_geom::union(&batch),
                (false, true) => shapes,
                _ => fab_geom::combine(&shapes, &batch, !dark),
            };
        }
        let mut b = BBox::EMPTY;
        for q in shapes.iter().flatten().flatten() {
            b.add(*q);
        }
        self.bbox = (!b.is_empty()).then_some(b);
        self.shapes = shapes;
    }

    /// Topmost object at a point, honouring clear areas.
    pub fn object_at(&self, q: fab_geom::Pt) -> Option<&Object> {
        let hit = self
            .objects
            .iter()
            .rev()
            .find(|o| o.bbox.contains(q) && fab_geom::contains(&o.contours, q))?;
        if !hit.dark {
            return None;
        }
        // A pad usually sits under or over a track or pour: prefer the one that names a pin.
        self.objects
            .iter()
            .rev()
            .take_while(|o| o.dark)
            .find(|o| o.pin.is_some() && o.bbox.contains(q) && fab_geom::contains(&o.contours, q))
            .or(Some(hit))
    }
}
