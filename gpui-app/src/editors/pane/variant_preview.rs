//! Read-only view of one assembly on the active sheet instance. The
//! projection is deliberately never used as a source for edits or saves.
use super::*;

pub(super) struct Preview {
    pub title: String,
    pub scene: canvas::Scene,
    pub view: canvas::Viewport,
    pub changes: Option<canvas::Rect>,
}

impl Preview {
    pub fn fit(&mut self, changes: bool) {
        self.view
            .fit(if changes { self.changes } else { None }.unwrap_or_else(|| self.scene.bounds()));
    }
}

fn project_sheet(
    mut sheet: Sexpr,
    file: &Path,
    root: &Path,
    project: &str,
    here: &str,
    variant: &str,
    inherited: variants::Inherited,
) -> Result<(Sexpr, Option<canvas::Rect>, Vec<String>), String> {
    let mut symbols: Vec<_> = sheet
        .all("symbol")
        .map(|n| variants::read(file, &sheet, n, project, here, variant))
        .collect();
    if !variant.is_empty() {
        variants::resolve(&mut symbols, root, variant)?;
    }
    let mut changes = vec![];
    // A placed copy of the alternate may have local edits in the schematic.
    // Give its fresh library definition a private name in this scene only.
    let mut names: HashSet<_> = sheet
        .get("lib_symbols")
        .into_iter()
        .flat_map(|lib| lib.all("symbol"))
        .map(|n| n.arg(0))
        .collect();
    let mut defs = BTreeMap::new();
    let mut bounds = None;
    for (node, sym) in sheet
        .items_mut()
        .iter_mut()
        .filter(|n| n.key() == "symbol")
        .zip(symbols)
    {
        let mut changed = false;
        if let Some(def) = sym.target.and_then(|t| t.definition) {
            let id = def.arg(0);
            let local = defs.entry(id.clone()).or_insert_with(|| {
                let mut key = id.clone();
                while !names.insert(key.clone()) {
                    key.push('_');
                }
                let mut local = (*def).clone();
                local.items_mut()[1] = quote(&key);
                local
            });
            node.set(list("lib_name", [quote(&local.arg(0))]));
            node.set(list("lib_id", [quote(&id)]));
            changed = true;
        }
        let dnp = inherited.value(DNP).is_some() || sym.values.contains_key(DNP);
        if node.flag("dnp") != dnp {
            node.set(list("dnp", [atom(if dnp { "yes" } else { "no" })]));
            changed = true;
        }
        for prop in node
            .items_mut()
            .iter_mut()
            .filter(|n| n.key() == "property")
        {
            if let Some(text) = sym.values.get(&prop.arg(0)) {
                if prop.arg(1) != *text && prop.items().len() >= 3 {
                    prop.items_mut()[2] = quote(text);
                    changed = true;
                }
            }
        }
        if changed && let Some([x, y]) = node.xy("at") {
            let reference = crate::engine::reference_unit(node, project, Some(here))
                .map(|r| r.0)
                .or_else(|| sym.values.get(REFERENCE).cloned())
                .unwrap_or_default();
            let value = sym
                .values
                .get("Value")
                .map(String::as_str)
                .unwrap_or_default();
            changes.push(format!(
                "{reference}  {value}{}",
                if dnp { " (DNP)" } else { "" }
            ));
            let rect = [x - 18., y - 14., x + 18., y + 14.];
            bounds = Some(bounds.map_or(rect, |b| shared::union(b, rect)));
        }
    }
    if !defs.is_empty() {
        let lib = sheet
            .get_mut("lib_symbols")
            .ok_or("Sheet has no symbol library")?;
        lib.items_mut().extend(defs.into_values());
    }
    Ok((sheet, bounds, changes))
}

impl KicadBloodPane {
    pub(super) fn preview_variant(&mut self, variant: &str) -> Result<Preview, String> {
        let sheets = self.sheets_now()?;
        let tree = self
            .hierarchy
            .tree
            .as_ref()
            .ok_or("Open a schematic first")?;
        let file = &self.hierarchy.active_node().ok_or("No active sheet")?.file;
        let (project, here) = self
            .hierarchy
            .active_instance()
            .ok_or("No active instance")?;
        let copies = |file: &Path| {
            tree.find_by_file(file)
                .into_iter()
                .map(|n| tree.kicad_instance_path(n))
                .collect()
        };
        let flags = variants::sheet_flags(&sheets, &copies, &project, variant);
        let inherited = flags.get(&here).copied().unwrap_or_default();
        let (_, sheet) = sheets
            .into_iter()
            .find(|(f, _)| f == file)
            .ok_or("Active sheet is unavailable")?;
        let root = tree.root_file.parent().unwrap_or(Path::new("."));
        let (sheet, changes, labels) =
            project_sheet(sheet, file, root, &project, &here, variant, inherited)?;
        let place = super::super::sheet_pages::place(tree, &self.hierarchy.active_path)
            .ok_or("Active sheet instance is unavailable")?;
        let mut scene = Document::preview_sheet(
            &sheet.to_file(),
            file,
            root,
            &project,
            &here,
            variant,
            place,
        )?;
        scene.set_page_instance(&self.hierarchy);
        let name = if variant.is_empty() {
            "Base design"
        } else {
            variant
        };
        let summary = match labels.as_slice() {
            [] => String::new(),
            [single] => format!("  ·  {single}"),
            many => format!("  ·  {} changed symbols", many.len()),
        };
        let title = format!(
            "{name}  ·  {}  ·  Read only{summary}",
            file.file_name().unwrap_or_default().to_string_lossy()
        );
        let mut p = Preview {
            title,
            scene,
            changes,
            view: canvas::Viewport::default(),
        };
        p.fit(true);
        Ok(p)
    }
}

#[core::prelude::v1::test]
#[ignore = "KB_TEST_VARIANT points to KiCad issue25869.kicad_sch"]
fn alternate_preview() {
    let file = PathBuf::from(std::env::var_os("KB_TEST_VARIANT").unwrap());
    let sheet = sexpr::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let path = format!("/{}", sheet.get("uuid").unwrap().arg(0));
    let dir = file.parent().unwrap();
    for (variant, expected) in [("Alt", "10K"), ("", "100R")] {
        let (copy, rect, _) = project_sheet(
            sheet.clone(),
            &file,
            dir,
            "issue25869",
            &path,
            variant,
            Default::default(),
        )
        .unwrap();
        assert_eq!(rect.is_some(), !variant.is_empty());
        let scene = Document::preview_sheet(
            &copy.to_file(),
            &file,
            dir,
            "issue25869",
            &path,
            variant,
            Default::default(),
        )
        .unwrap();
        let tokens = copy.to_file().replace(
            &format!("\"{expected}\""),
            "\"Build ${VARIANTNAME}/${VARIANT}!${VARIANT_DESC}\"",
        );
        let rendered = Document::preview_sheet(
            &tokens,
            &file,
            dir,
            "issue25869",
            &path,
            variant,
            Default::default(),
        )
        .unwrap();
        let label = format!("Build {variant}/{variant}!");
        let location = copy.to_file().replace(
            &format!("\"{expected}\""),
            "\"${#}/${##} ${SHEETNAME} ${SHEETPATH}\"",
        );
        for (page, name) in [("2", "A"), ("B3", "B")] {
            let place = crate::engine::Place {
                page: page.into(),
                count: "3".into(),
                name: name.into(),
                path: format!("/{name}/"),
                ..Default::default()
            };
            let located =
                Document::preview_sheet(&location, &file, dir, "issue25869", &path, variant, place)
                    .unwrap();
            let shown = format!("{page}/3 {name} /{name}/");
            assert!(
                located
                    .items()
                    .iter()
                    .any(|item| matches!(&item.shape,canvas::Shape::Strokes(_,_,_,s) if s==&shown))
            );
            if let Some(dir) = std::env::var_os("KB_VARIANT_SHOTS") {
                let png = canvas::capture_png(&located, ([112., 89.], 33.), 960, 500).unwrap();
                std::fs::write(
                    PathBuf::from(dir).join(format!("page-{name}-{variant}.png")),
                    png,
                )
                .unwrap();
            }
        }
        if let Some(dir) = std::env::var_os("KB_VARIANT_SHOTS") {
            let png = canvas::capture_png(&rendered, ([112., 89.], 33.), 960, 500).unwrap();
            std::fs::write(
                PathBuf::from(dir).join(format!("tokens-{variant}.png")),
                png,
            )
            .unwrap();
        }
        assert!(
            rendered
                .items()
                .iter()
                .any(|item| matches!(&item.shape, canvas::Shape::Strokes(_,_,_,s) if s==&label))
        );
        assert!(
            scene
                .items()
                .iter()
                .any(|item| matches!(&item.shape,canvas::Shape::Strokes(_,_,_,s) if s==expected))
        );
    }
}

#[core::prelude::v1::test]
fn variant_values_follow_instance() {
    let sheet = sexpr::parse(r#"(kicad_sch (version 20260401)
      (symbol (at 5 10) (dnp no) (property "Value" "1K")
        (instances (project "p" (path "/1" (variant (name "V") (dnp yes) (field (name "Value") (value "2K"))))
        (path "/2")))))"#).unwrap();
    for (path, dnp, value) in [("/1", true, "2K"), ("/2", false, "1K")] {
        let (preview, _, _) = project_sheet(
            sheet.clone(),
            Path::new("s"),
            Path::new("."),
            "p",
            path,
            "V",
            Default::default(),
        )
        .unwrap();
        let node = preview.get("symbol").unwrap();
        assert_eq!(node.flag("dnp"), dnp);
        assert_eq!(node.get("property").unwrap().arg(1), value);
    }
}
