//! Translate the same validated local images into each transport's wire format.
use super::*;
pub(super) struct Content<'a> {
    pub prompt: &'a str,
    pub files: &'a [std::path::PathBuf],
    pub effort: Option<&'a str>,
}
impl Request {
    pub(super) fn content(&self) -> Content<'_> {
        Content {
            prompt: &self.prompt,
            files: &self.settings.attachments,
            effort: self.settings.effort.as_deref(),
        }
    }
}
impl Content<'_> {
    pub(super) fn codex_input(&self) -> Vec<Value> {
        let mut blocks = vec![json!({"type":"text","text":self.prompt})];
        blocks.extend(
            self.files
                .iter()
                .filter(|p| crate::composer::image_mime(p).is_some())
                .map(|p| json!({"type":"localImage","path":p})),
        );
        blocks
    }
    pub(super) fn claude_content(&self, prompt: &str) -> Result<Value, String> {
        let command = !self.files.is_empty() && is_native_command(Kind::Claude, prompt);
        if !command
            && !self
                .files
                .iter()
                .any(|p| crate::composer::image_mime(p).is_some())
        {
            return Ok(json!(prompt));
        }
        // Claude dispatches slash commands from the final text block. Earlier
        // user blocks carry attachments without changing the command arguments.
        let mut blocks = Vec::new();
        if command {
            let context = crate::composer::attachment_context(self.files)?.join(
                "

",
            );
            blocks.push(json!({"type":"text","text":context}));
        } else {
            blocks.push(json!({"type":"text","text":prompt}));
        }
        for path in self.files {
            if let Some(mime) = crate::composer::image_mime(path) {
                blocks.push(json!({"type":"image","source":{"type":"base64","media_type":mime,"data":crate::composer::image_data(path)?}}));
            }
        }
        if command {
            blocks.push(json!({"type":"text","text":prompt}));
        }
        Ok(Value::Array(blocks))
    }
    pub(super) fn omp_images(&self) -> Result<Value, String> {
        let mut blocks = Vec::new();
        self.append_images(&mut blocks)?;
        Ok(Value::Array(blocks))
    }
    fn append_images(&self, blocks: &mut Vec<Value>) -> Result<(), String> {
        for path in self.files {
            if let Some(mime) = crate::composer::image_mime(path) {
                blocks.push(json!({"type":"image","mimeType":mime,"data":crate::composer::image_data(path)?}));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claude_receives_files_before_the_unchanged_slash_command() {
        let temp = tempfile::tempdir().unwrap();
        let text = temp.path().join("notes.txt");
        let image = temp.path().join("page.png");
        std::fs::write(&text, "user notes").unwrap();
        std::fs::write(&image, [137, 80, 78, 71]).unwrap();
        let files = [text, image];
        let command = "/plugin:review @main.rs  --extra";
        for n in 1..=2 {
            let content = Content {
                prompt: command,
                files: &files[..n],
                effort: Some("ultrathink"),
            };
            let wire = content.claude_input("input").unwrap();
            let blocks = wire["message"]["content"].as_array().unwrap();
            assert!(blocks[0]["text"].as_str().unwrap().contains("user notes"));
            if n == 2 {
                assert_eq!(blocks[1]["source"]["data"], "iVBORw==");
            }
            assert_eq!(blocks.len(), n + 1);
            assert_eq!(blocks[n], json!({"type":"text","text":command}));
        }
    }

    #[test]
    fn images_use_native_transport_blocks_and_text_stays_text() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("image.png");
        std::fs::write(&path, [137, 80, 78, 71]).unwrap();
        let mut request = Request {
            kind: Kind::Codex,
            binary: "unused".into(),
            cwd: temp.path().into(),
            prompt: "Look at this".into(),
            provider_id: None,
            model: None,
            settings: Settings::default(),
        };
        assert_eq!(
            request.content().claude_content("hello").unwrap(),
            json!("hello")
        );
        request.settings.attachments.push(path.clone());
        assert_eq!(
            request.content().codex_input()[1],
            json!({"type":"localImage","path":path})
        );
        assert_eq!(
            request.content().claude_content("hello").unwrap()[1]["source"]["data"],
            "iVBORw=="
        );
        assert_eq!(request.content().omp_images().unwrap()[0]["type"], "image");
    }
}
