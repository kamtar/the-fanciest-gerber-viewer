//! `fabview info <package>...` lists what a package holds.
//! `fabview commands <package>` lists the commands its files are written with, old ones first.
//! `fabview diff <old> <new> [report.html]` compares two packages.
//! `fabview png <package> <out dir> <dpi>` draws every layer, for checking against other tools.

use fab_import::{Layer, Package, Progress, Severity};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["info", ref files @ ..] if !files.is_empty() => {
            files.iter().for_each(|f| info(f));
            Ok(())
        }
        ["commands", package] => {
            commands(package);
            Ok(())
        }
        ["diff", old, new] => diff(old, new, None),
        ["diff", old, new, report] => diff(old, new, Some(report)),
        ["png", package, out, dpi] => png(package, out, dpi),
        _ => Err("usage: fabview info <package>... | fabview commands <package> | fabview diff <old> <new> [report.html] | fabview png <package> <out dir> <dpi>".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

fn open(path: &str) -> Package {
    fab_import::load(&[PathBuf::from(path)], &Progress::default())
}

fn info(path: &str) {
    let t = Instant::now();
    let k = open(path);
    println!("{} — {} layers, {:.2} s", k.title, k.layers.len(), t.elapsed().as_secs_f64());
    for set in k.sets() {
        let s = k.board_box(&set).map_or([0.0; 2], |b| b.size_mm());
        println!("\n[{set}]  {:.3} x {:.3} mm", s[0], s[1]);
        for l in k.layers.iter().filter(|l| l.set == set) {
            let a = &l.art;
            println!(
                "  {:<26} {:<44} {:>7} objects {:>11.3} mm2",
                l.role.label(),
                l.name,
                a.objects.len(),
                fab_geom::area_mm2(&a.shapes)
            );
            a.notes.iter().for_each(|n| note(&n.text, n.severity));
        }
    }
    for (set, n) in &k.notes {
        note(&format!("{set}: {}", n.text), n.severity);
    }
    for t in &k.tables {
        println!("  {:?}: {} ({} parts)", t.kind, t.path, t.parts.len());
        for p in t.parts.iter().take(3) {
            let at = p.at.map_or(String::new(), |q| format!("{:.3}, {:.3}", q.x as f64 / 1e6, q.y as f64 / 1e6));
            println!("      {} | {} | {} | {:?} | {:?} | {at} | {:?} | fitted {}", p.name, p.value, p.footprint, p.numbers, p.side, p.rotation, p.fitted);
        }
        t.notes.iter().for_each(|n| note(&n.text, n.severity));
    }
    for o in &k.others {
        println!("  other: {} ({}, {} bytes)", o.path, o.kind, o.size);
    }
    println!();
}

fn commands(path: &str) {
    let k = open(path);
    for l in &k.layers {
        println!("{} ({})", l.path, l.role.label());
        for r in &l.art.rows {
            let (s, q) = (r.bbox.size_mm(), r.bbox.min_mm());
            println!("  ! slot {:.2} x {:.2} mm of {} single hits @ {:.2}, {:.2}", s[0], s[1], r.hits, q.x, q.y);
        }
        for u in &l.art.commands {
            let lines: Vec<String> = u.lines.iter().map(usize::to_string).collect();
            println!("  {:<8}{:<9}{:>7}x  {}  (line {})  {}", format!("{:?}", u.age), u.code, u.count, u.means, lines.join(", "), u.advice);
        }
    }
}

fn note(text: &str, s: Severity) {
    let mark = if s == Severity::Warning { "!" } else { "i" };
    println!("      {mark} {text}");
}

/// White on black, with the drawn area's lower left corner at the image's lower left corner.
fn png(package: &str, out: &str, dpi: &str) -> Result<(), String> {
    let dpi: f64 = dpi.parse().map_err(|_| "dpi must be a number")?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    for l in &open(package).layers {
        if let Some(img) = draw(l, dpi / 25.4 / fab_geom::NM_PER_MM) {
            let b = l.art.bbox.unwrap_or(fab_geom::BBox::EMPTY).min_mm();
            println!("{}\t{}\t{}\t{}\t{}", l.name, b.x, b.y, img.width(), img.height());
            img.save_png(format!("{out}/{}.png", l.name)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn draw(l: &Layer, px_per_nm: f64) -> Option<tiny_skia::Pixmap> {
    let b = l.art.bbox?;
    let size = [0, 1].map(|i| (b.max[i] as f64 - b.min[i] as f64) * px_per_nm);
    let mut img = tiny_skia::Pixmap::new(size[0].ceil() as u32, size[1].ceil() as u32)?;
    img.fill(tiny_skia::Color::BLACK);
    let mut path = tiny_skia::PathBuilder::new();
    let h = img.height() as f64;
    for c in l.art.shapes.iter().flatten() {
        for (i, q) in c.iter().enumerate() {
            let x = ((q.x as f64 - b.min[0] as f64) * px_per_nm) as f32;
            let y = (h - (q.y as f64 - b.min[1] as f64) * px_per_nm) as f32;
            if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
        }
        path.close();
    }
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::WHITE);
    let t = tiny_skia::Transform::identity();
    img.fill_path(&path.finish()?, &paint, tiny_skia::FillRule::Winding, t, None);
    Some(img)
}

fn diff(old: &str, new: &str, report: Option<&str>) -> Result<(), String> {
    let (a, b) = (open(old), open(new));
    let first = |k: &Package, path: &str| {
        let set = k.main_set().ok_or(format!("{path} has no layers"))?;
        let n = k.sets().len();
        if n > 1 {
            println!("{path} holds {n} sets, using {set}");
        }
        Ok::<String, String>(set)
    };
    let (sa, sb) = (first(&a, old)?, first(&b, new)?);
    let t = Instant::now();
    let o = fab_diff::Options::default();
    let c = fab_diff::compare(&a, &sa, &b, &sb, &o);
    println!("Compared in {:.2} s", t.elapsed().as_secs_f64());
    c.notes.iter().for_each(|n| println!("  - {n}"));
    if let Some(path) = report {
        let page = fab_diff::report::html(&c, (&a, &sa), (&b, &sb), &|_| Default::default());
        std::fs::write(path, page).map_err(|e| format!("{path}: {e}"))?;
        println!("Report written to {path}");
    }
    for n in c.changes {
        let l = n.layer.map_or(String::new(), |l| format!("[{}] ", c.layers[l].role.label()));
        let at = n.at.first().map_or(String::new(), |b| {
            let q = b.min_mm();
            format!("  @ {:.2}, {:.2}", q.x, q.y)
        });
        println!("{:<9}{:<8} {l}{}: {}{at}", format!("{:?}", n.level), format!("{:?}", n.topic), n.title, n.detail);
    }
    Ok(())
}
