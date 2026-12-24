//! Review commands share the same implementation for embedded, NDJSON and KiCad clients.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

pub(crate) const SET: &str = "SetReviewFocus";
pub(crate) const GET: &str = "GetReviewFocus";
pub(crate) const CLEAR: &str = "ClearReviewFocus";
pub(crate) const RENDER: &str = "RenderReviewView";

pub(crate) fn command(name: &str) -> Option<&'static str> {
    match name.strip_prefix("kiapi.backplane.v2.").unwrap_or(name) {
        SET | "review.set" => Some(SET),
        GET | "review.get" => Some(GET),
        CLEAR | "review.clear" => Some(CLEAR),
        RENDER | "review.render" => Some(RENDER),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Snapshot {
    #[serde(default = "width")]
    pub width: u32,
    #[serde(default = "height")]
    pub height: u32,
    pub out_path: Option<PathBuf>,
}
fn width() -> u32 {
    1600
}
fn height() -> u32 {
    1000
}

impl Snapshot {
    pub fn parse(params: &Value) -> Result<Self, String> {
        let opts: Self = serde_json::from_value(params.clone()).map_err(|e| e.to_string())?;
        if !(1..=8192).contains(&opts.width)
            || !(1..=8192).contains(&opts.height)
            || u64::from(opts.width) * u64::from(opts.height) > 32 * 1024 * 1024
        {
            return Err("Expected 1–8192 px per side and at most 32 megapixels".into());
        }
        if let Some(path) = &opts.out_path
            && !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            return Err("Review output needs a .png filename".into());
        }
        Ok(opts)
    }

    pub fn deliver(&self, png: &[u8], mut info: Value) -> Result<Value, String> {
        info["width"] = self.width.into();
        info["height"] = self.height.into();
        info["format"] = "png".into();
        if let Some(path) = &self.out_path {
            // Publish the complete image atomically. Never follow a pre-existing symlink.
            let save = || -> std::io::Result<()> {
                let mut file =
                    tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
                file.write_all(png)?;
                file.persist(path)?;
                Ok(())
            };
            save().map_err(|e| format!("{}: {e}", path.display()))?;
            info["path"] = json!(path);
        } else {
            info["png_base64"] = STANDARD.encode(png).into();
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_aliases_preserve_filters() {
        for name in ["review.set", SET, "kiapi.backplane.v2.SetReviewFocus"] {
            let params = json!({"nets":["/USB+","/USB-"],"refs":["J1"]});
            assert_eq!(
                IpcCommand::from_wire(name, params.clone()).unwrap(),
                IpcCommand::Raw {
                    cmd: SET.into(),
                    params
                }
            );
        }
        assert_eq!(command("other.SetReviewFocus"), None);
    }
    #[test]
    fn snapshot_limits_and_delivery() {
        for params in [
            json!({"width":4294967297u64}),
            json!({"height":0}),
            json!({"width":8192,"height":8192}),
            json!({"out_path":"a.kicad_pcb"}),
        ] {
            assert!(Snapshot::parse(&params).is_err());
        }
        let bytes = b"\x89PNG\r\n\x1a\n";
        let result = Snapshot::parse(&json!({}))
            .unwrap()
            .deliver(bytes, json!({}))
            .unwrap();
        assert_eq!(result["png_base64"], "iVBORw0KGgo=");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.png");
        let opts = Snapshot::parse(&json!({"out_path":path})).unwrap();
        let result = opts.deliver(bytes, json!({})).unwrap();
        assert_eq!(result["path"], json!(path));
        assert!(result.get("png_base64").is_none());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
