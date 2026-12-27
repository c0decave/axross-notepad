//! Screenshots without a GPU (the README's pictures, docs/screenshots/):
//! egui's tessellated triangles drawn by a small software rasterizer
//! (premultiplied alpha, bilinear texture sampling), written as PNG. Only in
//! the tests: `AXN_SCREENSHOTS=DIR cargo test -p axross-notepad
//! screenshots -- --ignored` renders the demo mode's tabs into DIR;
//! `AXN_SCREENSHOTS_CHECK=DIR` compares them with DIR's (CI). A relative DIR
//! is the workspace's.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageData, Primitive, TextureId, Vertex};
use egui::{Color32, Rect};

/// A texture as egui handed it over.
struct Tex {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[f32; 4]>,
    textures: HashMap<TextureId, Tex>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0, 0.0, 0.0, 1.0]; w * h], textures: HashMap::new() }
    }

    pub fn apply_textures(&mut self, d: &egui::TexturesDelta) {
        for (id, deltas) in &d.set {
            for delta in deltas.iter() {
                let ImageData::Color(img) = &delta.image;
                let [iw, ih] = img.size;
                match delta.pos {
                    None => {
                        self.textures.insert(*id, Tex { w: iw, h: ih, px: img.pixels.clone() });
                    }
                    Some([x0, y0]) => {
                        if let Some(t) = self.textures.get_mut(id) {
                            for y in 0..ih {
                                for x in 0..iw {
                                    if x0 + x < t.w && y0 + y < t.h {
                                        t.px[(y0 + y) * t.w + x0 + x] = img.pixels[y * iw + x];
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for id in &d.free {
            self.textures.remove(id);
        }
    }

    fn sample(&self, id: TextureId, u: f32, v: f32) -> [f32; 4] {
        let Some(t) = self.textures.get(&id) else { return [1.0; 4] };
        let x = (u * t.w as f32 - 0.5).clamp(0.0, (t.w - 1) as f32);
        let y = (v * t.h as f32 - 0.5).clamp(0.0, (t.h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(t.w - 1), (y0 + 1).min(t.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let c = |xx: usize, yy: usize| {
            let p = t.px[yy * t.w + xx];
            [p.r() as f32 / 255.0, p.g() as f32 / 255.0, p.b() as f32 / 255.0, p.a() as f32 / 255.0]
        };
        let (a, b, cc, d) = (c(x0, y0), c(x1, y0), c(x0, y1), c(x1, y1));
        let mut out = [0.0; 4];
        for i in 0..4 {
            let top = a[i] * (1.0 - fx) + b[i] * fx;
            let bot = cc[i] * (1.0 - fx) + d[i] * fx;
            out[i] = top * (1.0 - fy) + bot * fy;
        }
        out
    }

    fn triangle(&mut self, v: [&Vertex; 3], tex: TextureId, clip: Rect, ppp: f32) {
        let p: Vec<(f32, f32)> = v.iter().map(|x| (x.pos.x * ppp, x.pos.y * ppp)).collect();
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if area.abs() < 1e-6 {
            return;
        }
        let minx = p.iter().map(|q| q.0).fold(f32::MAX, f32::min).max(clip.min.x * ppp).max(0.0).floor() as i64;
        let maxx =
            p.iter().map(|q| q.0).fold(f32::MIN, f32::max).min(clip.max.x * ppp).min(self.w as f32).ceil() as i64;
        let miny = p.iter().map(|q| q.1).fold(f32::MAX, f32::min).max(clip.min.y * ppp).max(0.0).floor() as i64;
        let maxy =
            p.iter().map(|q| q.1).fold(f32::MIN, f32::max).min(clip.max.y * ppp).min(self.h as f32).ceil() as i64;
        let col: Vec<[f32; 4]> = v
            .iter()
            .map(|x| {
                [
                    x.color.r() as f32 / 255.0,
                    x.color.g() as f32 / 255.0,
                    x.color.b() as f32 / 255.0,
                    x.color.a() as f32 / 255.0,
                ]
            })
            .collect();
        for y in miny..maxy {
            for x in minx..maxx {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((p[1].0 - px) * (p[2].1 - py) - (p[2].0 - px) * (p[1].1 - py)) / area;
                let w1 = ((p[2].0 - px) * (p[0].1 - py) - (p[0].0 - px) * (p[2].1 - py)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                    continue;
                }
                let u = w0 * v[0].uv.x + w1 * v[1].uv.x + w2 * v[2].uv.x;
                let vv = w0 * v[0].uv.y + w1 * v[1].uv.y + w2 * v[2].uv.y;
                let t = self.sample(tex, u, vv);
                let mut src = [0.0f32; 4];
                for i in 0..4 {
                    src[i] = (w0 * col[0][i] + w1 * col[1][i] + w2 * col[2][i]) * t[i];
                }
                let d = &mut self.px[y as usize * self.w + x as usize];
                // premultiplied "over"
                for i in 0..4 {
                    d[i] = src[i] + d[i] * (1.0 - src[3]);
                }
            }
        }
    }

    pub fn draw(&mut self, prims: &[ClippedPrimitive], ppp: f32) {
        for cp in prims {
            if let Primitive::Mesh(m) = &cp.primitive {
                for t in m.indices.as_chunks::<3>().0 {
                    let v = [&m.vertices[t[0] as usize], &m.vertices[t[1] as usize], &m.vertices[t[2] as usize]];
                    self.triangle(v, m.texture_id, cp.clip_rect, ppp);
                }
            }
        }
    }

    /// The pixels as 8-bit RGB.
    pub fn rgb(&self) -> Vec<u8> {
        self.px.iter().flat_map(|p| [p[0], p[1], p[2]].map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect()
    }

    pub fn png(&self, path: &std::path::Path) -> Result<(), String> {
        let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), self.w as u32, self.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&self.rgb()).map_err(|e| e.to_string())
    }

    /// How far a committed PNG is from this picture: the share of pixels
    /// that differ by more than a little in any channel (1.0 when the sizes
    /// differ or the file is not an 8-bit RGB PNG).
    pub fn differs_from(&self, path: &std::path::Path) -> Result<f64, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut r = png::Decoder::new(std::io::BufReader::new(f)).read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0; r.output_buffer_size().ok_or("too large")?];
        let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
        if info.width as usize != self.w
            || info.height as usize != self.h
            || info.color_type != png::ColorType::Rgb
            || info.bit_depth != png::BitDepth::Eight
        {
            return Ok(1.0);
        }
        let ours = self.rgb();
        let off = ours
            .as_chunks::<3>()
            .0
            .iter()
            .zip(buf[..info.buffer_size()].as_chunks::<3>().0)
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
            .count();
        Ok(off as f64 / (self.w * self.h) as f64)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use axross_notepad_core::session::{Store, Theme};

    use super::*;
    use crate::app::App;

    pub const RUST: &str = include_str!("../samples/buffer.rs");
    pub const PY: &str = include_str!("../samples/report.py");
    pub const TOML: &str = include_str!("../samples/Cargo.toml.txt");
    pub const MD: &str = include_str!("../samples/notes.md");
    pub const INVENTORY: &str = include_str!("../samples/inventory.rs");

    pub struct Shot {
        pub ctx: egui::Context,
        pub app: App,
        pub canvas: Canvas,
        pub screen: Rect,
        pub ppp: f32,
        pub dir: std::path::PathBuf,
    }

    impl Shot {
        pub fn new(name: &str, w: f32, h: f32, dark: bool) -> Shot {
            crate::gui_tests::english();
            Shot::build(name, w, h, dark)
        }

        /// A shot in whatever language is in use (the caller holds the language: `OtherLang`).
        pub fn build(name: &str, w: f32, h: f32, dark: bool) -> Shot {
            let ctx = egui::Context::default();
            let ppp = 1.25;
            ctx.set_pixels_per_point(ppp);
            let dir = std::env::temp_dir().join(format!("axn-shot-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut app = App::new(&ctx, Store::at(&dir.join("store")), false);
            app.set_theme(if dark { Theme::Dark } else { Theme::Light });
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
            Shot { ctx, app, canvas: Canvas::new((w * ppp) as usize, (h * ppp) as usize), screen, ppp, dir }
        }

        pub fn frame(&mut self, keep: bool, events: Vec<egui::Event>) {
            let input = egui::RawInput { screen_rect: Some(self.screen), events, ..Default::default() };
            let app = &mut self.app;
            let out = self.ctx.run_ui(input, |ui| app.draw(ui));
            let egui::FullOutput { mut textures_delta, shapes, .. } = out;
            self.canvas.apply_textures(&textures_delta);
            textures_delta.clear();
            if keep {
                let prims = self.ctx.tessellate(shapes, self.ppp);
                self.canvas.px.iter_mut().for_each(|p| *p = [0.0, 0.0, 0.0, 1.0]);
                self.canvas.draw(&prims, self.ppp);
            }
        }

        /// Frames until `done` holds (or the time is up).
        pub fn until(&mut self, what: &str, secs: u64, done: impl Fn(&App) -> bool) {
            let t = Instant::now();
            while !done(&self.app) {
                assert!(t.elapsed() < Duration::from_secs(secs), "timed out: {what}");
                self.frame(false, vec![]);
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        pub fn write(&self, dir: &std::path::Path, name: &str) {
            std::fs::create_dir_all(dir).unwrap();
            self.canvas.png(&dir.join(name)).unwrap();
        }
    }

    impl Drop for Shot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    pub fn settle(s: &mut Shot) {
        for _ in 0..6 {
            s.frame(false, vec![]);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn open_samples(s: &mut Shot) {
        for (n, t) in [("buffer.rs", RUST), ("report.py", PY), ("Cargo.toml", TOML), ("notes.md", MD)] {
            let p = s.dir.join(n);
            std::fs::write(&p, t).unwrap();
            s.app.open_path(&p);
        }
        s.until("files loaded", 20, |a| a.tabs.iter().all(|t| matches!(t.body, crate::tab::Body::Text(_))));
        s.app.active = 0;
        settle(s);
        s.until("highlight", 20, |a| matches!(&a.tabs[0].body, crate::tab::Body::Text(t) if t.hl.has_tree()));
    }

    #[test]
    fn rasterizer_fills_a_triangle() {
        let mut c = Canvas::new(10, 10);
        let mut m = egui::Mesh::default();
        m.colored_vertex(egui::pos2(0.0, 0.0), Color32::RED);
        m.colored_vertex(egui::pos2(10.0, 0.0), Color32::RED);
        m.colored_vertex(egui::pos2(0.0, 10.0), Color32::RED);
        m.add_triangle(0, 1, 2);
        let cp = ClippedPrimitive {
            clip_rect: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(10.0, 10.0)),
            primitive: Primitive::Mesh(m),
        };
        c.draw(&[cp], 1.0);
        assert_eq!(c.px[0], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(c.px[99], [0.0, 0.0, 0.0, 1.0], "the other half stays");
    }

    /// The README's pictures. `AXN_SCREENSHOTS=DIR cargo test -p axross-notepad screenshots -- --ignored`
    /// writes them; `AXN_SCREENSHOTS_CHECK=DIR` compares with the committed ones.
    #[test]
    #[ignore = "writes PNGs"]
    fn screenshots() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let path = |v: std::ffi::OsString| {
            let p = std::path::PathBuf::from(v);
            if p.is_absolute() { p } else { root.join(p) }
        };
        let write = std::env::var_os("AXN_SCREENSHOTS").map(path);
        let check = std::env::var_os("AXN_SCREENSHOTS_CHECK").map(path);
        if write.is_none() && check.is_none() {
            return;
        }
        let mut stale = vec![];
        for (dark, name) in [(true, "dark"), (false, "light"), (true, "large")] {
            let mut s = Shot::new(name, 1280.0, 800.0, dark);
            if name == "large" {
                // a 3 MB log opened as a huge file (the threshold is 1 MB here)
                s.app.settings.large_file_bytes = 1 << 20;
                let mut log = String::new();
                for i in 0..40_000u32 {
                    let lvl = ["INFO", "INFO", "DEBUG", "WARN", "INFO"][(i % 5) as usize];
                    log.push_str(&format!(
                        "2026-12-26T09:{:02}:{:02}.{:03}Z {lvl:<5} worker-{} handled request id={} in {} ms\n",
                        (i / 3600) % 60,
                        (i / 60) % 60,
                        i % 1000,
                        i % 8,
                        100_000 + i * 7,
                        3 + (i * 31) % 90
                    ));
                }
                let p = s.dir.join("service.log");
                std::fs::write(&p, log).unwrap();
                s.app.open_path(&p);
                s.until(
                    "indexed",
                    20,
                    |a| matches!(&a.tabs[0].body, crate::tab::Body::Large(l) if l.file.index_done()),
                );
                if let crate::tab::Body::Large(l) = &mut s.app.tabs[0].body {
                    l.top = 18_400.0;
                }
                s.app.open_find(false);
                s.app.find.opts.pattern = "WARN".into();
                s.app.find_step(true);
                s.until("found", 20, |a| a.large_find.is_none());
                for _ in 0..8 {
                    s.frame(false, vec![]);
                    std::thread::sleep(Duration::from_millis(30));
                }
            } else {
                open_samples(&mut s);
                if dark {
                    // a selection and the find bar make it look used
                    if let crate::tab::Body::Text(t) = &mut s.app.tabs[0].body {
                        let at = t.doc.pos(24, 8);
                        t.doc.sels = vec![axross_notepad_core::doc::Sel { anchor: at, head: at + 12 }];
                        t.view.top = 14.0;
                        t.view.reveal = false;
                    }
                    s.app.open_find(false);
                    s.app.find.opts.pattern = "line".into();
                    // (the count and the jump to the first match run in the background: wait for them, or
                    // the picture shows one state or the other, depending on the machine's speed)
                    s.frame(false, vec![]);
                    s.until("find settled", 20, |a| {
                        a.find.step.is_none() && a.find.count.is_none() && a.find.total.is_some()
                    });
                } else {
                    // Python, three cursors, the second tab
                    s.app.active = 1;
                    if let crate::tab::Body::Text(t) = &mut s.app.tabs[1].body {
                        let sels = [(19usize, 8usize), (20, 8), (21, 12)].map(|(l, c)| {
                            let p = t.doc.pos(l, c);
                            axross_notepad_core::doc::Sel::caret(p)
                        });
                        t.doc.sels = sels.to_vec();
                        t.view.top = 0.0;
                        t.view.reveal = false;
                    }
                    s.until(
                        "highlight",
                        20,
                        |a| matches!(&a.tabs[1].body, crate::tab::Body::Text(t) if t.hl.has_tree()),
                    );
                }
                for _ in 0..6 {
                    s.frame(false, vec![]);
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
            s.frame(true, vec![]);
            if let Some(out) = &write {
                s.write(out, &format!("{name}.png"));
            }
            if let Some(dir) = &check {
                let off = s.canvas.differs_from(&dir.join(format!("{name}.png"))).unwrap();
                if off > 0.002 {
                    stale.push(format!("{name}.png ({:.2} % of the pixels)", off * 100.0));
                }
            }
        }
        assert!(
            stale.is_empty(),
            "screenshots not current, render them again (AXN_SCREENSHOTS=docs/screenshots): {stale:?}"
        );
    }

    use crate::tab::Body;

    fn wait_text_loaded(s: &mut Shot) {
        s.until("files loaded", 20, |a| a.tabs.iter().all(|t| matches!(t.body, Body::Text(_))));
        settle(s);
        let n = s.app.tabs.len();
        for i in 0..n {
            s.until("highlight", 20, |a| matches!(&a.tabs[i].body, Body::Text(t) if t.hl.has_tree()));
        }
    }

    /// A little project folder for the find-in-files picture.
    fn project(s: &Shot) -> std::path::PathBuf {
        let root = s.dir.join("warehouse");
        for (rel, text) in [
            ("src/inventory.rs", INVENTORY.to_string()),
            ("src/buffer.rs", RUST.to_string()),
            ("scripts/report.py", format!("{PY}\n# TODO: write the totals as CSV, too\n")),
            ("docs/notes.md", format!("{MD}\n- TODO: describe the stock movements\n- TODO: a diagram\n")),
            ("docs/roadmap.md", "# Roadmap\n\n1. Reservations (TODO: design first)\n2. Barcode scanner input\n3. TODO: export to the accounting tool\n".to_string()),
            ("Cargo.toml", format!("{TOML}\n# TODO: enable the lto profile\n")),
        ] {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
        }
        root
    }

    fn open_inventory(s: &mut Shot) -> std::path::PathBuf {
        let root = project(s);
        s.app.open_path(&root.join("src/inventory.rs"));
        root
    }

    fn text_mut(s: &mut Shot, i: usize) -> &mut crate::tab::TextTab {
        match &mut s.app.tabs[i].body {
            Body::Text(t) => t,
            _ => panic!("not a text tab"),
        }
    }

    fn scene_find_in_files(s: &mut Shot) {
        let root = open_inventory(s);
        wait_text_loaded(s);
        s.app.results.open = true;
        {
            let f = &mut s.app.results.fif;
            f.opts.pattern = "TODO".into();
            f.folder = root.display().to_string();
            f.replace = "DONE".into();
            f.exclude = "target".into();
        }
        s.app.start_fif();
        s.until("search done", 20, |a| a.results.fif.elapsed.is_some());
        // one hit unchecked, to show the checkboxes
        if let Some(g) = s.app.results.fif.groups.iter_mut().find(|g| g.path.ends_with("roadmap.md")) {
            g.checked[0] = false;
        }
        let t = text_mut(s, 0);
        let at = t.doc.pos(88, 7);
        t.doc.sels = vec![axross_notepad_core::doc::Sel::caret(at)];
        t.view.top = 70.0;
        t.view.reveal = false;
    }

    fn scene_diff(s: &mut Shot) {
        let root = open_inventory(s);
        wait_text_loaded(s);
        let v2 = INVENTORY
            .replace("pub fn ship(", "pub fn dispatch(")
            .replace("    // TODO: reservations (stock that is promised but not yet shipped)\n", "")
            .replace("/// Goods went out; never more than there is.", "/// Goods went out (never more than there is); the movement is logged.")
            .replace("wanted: u32, have: u32 }", "wanted: u32, have: u32, short_by: u32 }")
            .replace("    pub fn movements(&self) -> &[Movement] {\n        &self.log\n    }\n", "    pub fn movements(&self) -> &[Movement] {\n        &self.log\n    }\n\n    pub fn clear_log(&mut self) {\n        self.log.clear();\n    }\n");
        let p2 = root.join("src/inventory_v2.rs");
        std::fs::write(&p2, v2).unwrap();
        s.app.open_path(&p2);
        wait_text_loaded(s);
        s.app.active = 0;
        s.app.compare_with_tab(1);
        s.until("diff", 20, |a| matches!(&a.tabs[a.active].body, Body::Diff(d) if d.diff.is_some()));
        if let Body::Diff(d) = &mut s.app.tabs[s.app.active].body {
            d.top = 52.0;
            d.step(true);
            d.top = 62.0;
        }
    }

    fn scene_split(s: &mut Shot) {
        let root = open_inventory(s);
        s.app.open_path(&root.join("src/buffer.rs"));
        wait_text_loaded(s);
        s.app.active = 0;
        let other = s.app.tabs[1].id;
        s.app.split_with(other, true);
        let t = text_mut(s, 0);
        t.view.top = 24.0;
        t.view.reveal = false;
        let at = t.doc.pos(30, 12);
        t.doc.sels = vec![axross_notepad_core::doc::Sel::caret(at)];
        let t = text_mut(s, 1);
        t.view.top = 4.0;
        t.view.reveal = false;
    }

    fn scene_minimap(s: &mut Shot) {
        open_inventory(s);
        wait_text_loaded(s);
        s.until("folds", 20, |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.folds.is_empty()));
        // marks on "sku", two bookmarks, two folds
        {
            let t = text_mut(s, 0);
            let at = t.doc.pos(8, 8);
            t.doc.sels = vec![axross_notepad_core::doc::Sel { anchor: at, head: at + 3 }];
        }
        s.app.mark_all();
        s.until("marks", 20, |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.doc.anchors.marks.is_empty()));
        let t = text_mut(s, 0);
        for l in [43, 66] {
            t.doc.toggle_bookmark(l);
        }
        for l in [55, 72, 102] {
            t.toggle_fold(l);
        }
        let at = t.doc.pos(88, 8);
        t.doc.sels = vec![axross_notepad_core::doc::Sel::caret(at)];
        t.view.top = 40.0;
        t.view.reveal = false;
    }

    fn scene_multicursor(s: &mut Shot, block: bool) {
        open_inventory(s);
        wait_text_loaded(s);
        let t = text_mut(s, 0);
        if block {
            // a block over the field names of Item and the variants of Error
            let sels = axross_notepad_core::cols::column_sels(&t.doc, (8, 8), (11, 11), 4);
            t.doc.sels = sels;
        } else {
            let text = t.doc.text();
            let re = axross_notepad_core::search::Options {
                pattern: "sku".into(),
                regex: false,
                case_sensitive: true,
                whole_word: true,
            }
            .compile()
            .unwrap();
            let (all, _) = axross_notepad_core::search::find_all(
                &t.doc.rope,
                &re,
                0..t.doc.len_chars(),
                100,
                &std::sync::atomic::AtomicBool::new(false),
            );
            let _ = text;
            t.doc.sels =
                all.into_iter().map(|r| axross_notepad_core::doc::Sel { anchor: r.start, head: r.end }).collect();
        }
        t.view.top = 3.0;
        t.view.reveal = false;
    }

    /// The pictures of phase 2 and 3: `AXN_SCREENSHOTS=DIR cargo test -p axross-notepad screenshots_pro -- --ignored`.
    #[test]
    #[ignore = "writes PNGs"]
    fn screenshots_pro() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let path = |v: std::ffi::OsString| {
            let p = std::path::PathBuf::from(v);
            if p.is_absolute() { p } else { root.join(p) }
        };
        let write = std::env::var_os("AXN_SCREENSHOTS").map(path);
        let check = std::env::var_os("AXN_SCREENSHOTS_CHECK").map(path);
        if write.is_none() && check.is_none() {
            return;
        }
        let only = std::env::var("AXN_SHOT_ONLY").ok();
        let mut stale = vec![];
        for (scene, dark_first) in
            [("find-in-files", true), ("diff", true), ("split", false), ("minimap", true), ("multicursor", true)]
        {
            for dark in [dark_first, !dark_first] {
                let name = format!("{scene}-{}", if dark { "dark" } else { "light" });
                if only.as_deref().is_some_and(|o| !name.contains(o)) {
                    continue;
                }
                let mut s = Shot::new(&name, 1280.0, 800.0, dark);
                match scene {
                    "find-in-files" => scene_find_in_files(&mut s),
                    "diff" => scene_diff(&mut s),
                    "split" => scene_split(&mut s),
                    "minimap" => scene_minimap(&mut s),
                    _ => scene_multicursor(&mut s, !dark),
                }
                for _ in 0..8 {
                    s.frame(false, vec![]);
                    std::thread::sleep(Duration::from_millis(30));
                }
                s.frame(true, vec![]);
                if let Some(out) = &write {
                    s.write(out, &format!("{name}.png"));
                }
                if let Some(dir) = &check {
                    let off = s.canvas.differs_from(&dir.join(format!("{name}.png"))).unwrap();
                    if off > 0.002 {
                        stale.push(format!("{name}.png ({:.2} % of the pixels)", off * 100.0));
                    }
                }
            }
        }
        assert!(stale.is_empty(), "screenshots not current: {stale:?}");
    }

    /// The window in German, Polish and Spanish at the default window size (docs/screenshots/*-de.png and so
    /// on). Besides the pictures it checks that nothing is drawn outside the window.
    /// `AXN_SCREENSHOTS=DIR cargo test -p axross-notepad screenshots_i18n -- --ignored`.
    #[test]
    #[ignore = "writes PNGs"]
    fn screenshots_i18n() {
        use crate::i18n::Lang;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let path = |v: std::ffi::OsString| {
            let p = std::path::PathBuf::from(v);
            if p.is_absolute() { p } else { root.join(p) }
        };
        let write = std::env::var_os("AXN_SCREENSHOTS").map(path);
        let check = std::env::var_os("AXN_SCREENSHOTS_CHECK").map(path);
        let mut stale = vec![];
        let mut outside = vec![];
        for lang in [Lang::De, Lang::Pl, Lang::Es] {
            let _lang = crate::gui_tests::OtherLang::new(lang);
            for scene in ["dark", "settings", "find-in-files", "shortcuts"] {
                let name = format!("{scene}-{}", lang.code());
                let mut s = Shot::build(&name, 1180.0, 760.0, true);
                match scene {
                    "dark" => {
                        open_samples(&mut s);
                        if let crate::tab::Body::Text(t) = &mut s.app.tabs[0].body {
                            let at = t.doc.pos(24, 8);
                            t.doc.sels = vec![axross_notepad_core::doc::Sel { anchor: at, head: at + 12 }];
                            t.view.top = 14.0;
                            t.view.reveal = false;
                        }
                        s.app.open_find(false);
                        s.app.find.opts.pattern = "line".into();
                        s.app.find.replace_mode = true;
                        s.frame(false, vec![]);
                        s.until("find settled", 20, |a| {
                            a.find.step.is_none() && a.find.count.is_none() && a.find.total.is_some()
                        });
                    }
                    "settings" => {
                        open_samples(&mut s);
                        s.app.modal = Some(crate::app::Modal::Prefs);
                    }
                    "shortcuts" => {
                        open_samples(&mut s);
                        s.app.modal = Some(crate::app::Modal::Shortcuts);
                    }
                    _ => scene_find_in_files(&mut s),
                }
                for _ in 0..8 {
                    s.frame(false, vec![]);
                    std::thread::sleep(Duration::from_millis(30));
                }
                s.frame(true, vec![]);
                let used = s.ctx.globally_used_rect();
                if used.right() > s.screen.right() + 0.5 || used.bottom() > s.screen.bottom() + 0.5 {
                    outside.push(format!("{name}: draws up to {:?} in a window of {:?}", used.max, s.screen.max));
                }
                if let Some(out) = &write {
                    s.write(out, &format!("{name}.png"));
                }
                if let Some(dir) = &check {
                    let off = s.canvas.differs_from(&dir.join(format!("{name}.png"))).unwrap_or(1.0);
                    if off > 0.002 {
                        stale.push(format!("{name}.png ({:.2} % of the pixels)", off * 100.0));
                    }
                }
            }
        }
        assert!(outside.is_empty(), "drawn outside the window: {outside:?}");
        assert!(stale.is_empty(), "screenshots not current: {stale:?}");
    }
}
