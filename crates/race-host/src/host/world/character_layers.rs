//! Race-only character directories. A costume can replace each source separately.
use super::{ActorPaint, Client, TextureSampler, TextureUploader};
use crate::assets::{document, table_attr, token};

pub(super) struct CharacterLayers {
    roots: Vec<String>,
}

// Scene previews pass the selected model root directly. Only in-race callers
// open a character definition and opt into the directory list.
impl From<&str> for CharacterLayers {
    fn from(root: &str) -> Self {
        Self {
            roots: vec![root.to_owned()],
        }
    }
}

impl CharacterLayers {
    pub(super) fn root(&self) -> &str {
        &self.roots[0]
    }

    pub(super) fn read(
        client: &mut Client<'_>,
        root: &str,
        shared_model: bool,
    ) -> Result<Self, String> {
        let mut layers = Self::from(root);
        // A hidden rider already uses its resolved model provider. Reading
        // that provider's parameter here would follow a second generation.
        if shared_model || !client.is_p2626() || !root.starts_with("character_/") {
            return Ok(layers);
        }
        for part in root.split('/') {
            token(part).map_err(|_| format!("invalid character root {root:?}"))?;
        }
        let path = format!("{root}/parameter.bml");
        if client.find_exact(&path)?.is_none() {
            return Ok(layers);
        }
        let definition = document(client, &path)?;
        if let Some(folders) = table_attr(&definition, "addModelFolder") {
            if definition["name"] != "Character" {
                return Err(format!("{path}: expected Character"));
            }
            layers.append(folders)?;
        }
        Ok(layers)
    }

    // Only the selected character contributes a list. Never open a parent's
    // parameter file or redirect the already selected model to a texture owner.
    fn append(&mut self, folders: &str) -> Result<(), String> {
        for name in folders.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            token(name).map_err(|_| format!("invalid character model folder {name:?}"))?;
            let root = format!("character_/{name}");
            if !self.roots.iter().any(|r| r.eq_ignore_ascii_case(&root)) {
                self.roots.push(root);
            }
        }
        Ok(())
    }

    pub(super) fn inherits(&self, root: &str) -> bool {
        self.roots.len() > 1 && root == self.roots[0]
    }

    pub(super) fn motion_roots<'a>(&'a self, root: &'a str) -> Vec<&'a str> {
        if self.inherits(root) {
            self.roots.iter().map(String::as_str).collect()
        } else {
            vec![root]
        }
    }

    fn first(
        &self,
        names: &[&str],
        mut exists: impl FnMut(&str) -> Result<bool, String>,
    ) -> Result<Option<String>, String> {
        for name in names {
            for root in &self.roots {
                let path = format!("{root}/{name}");
                if exists(&path)? {
                    return Ok(Some(path));
                }
            }
        }
        Ok(None)
    }

    pub(super) fn body(&self, client: &mut Client<'_>, path: String) -> Result<String, String> {
        let Some((root, name)) = path.rsplit_once('/') else {
            return Ok(path);
        };
        if !self.inherits(root) {
            return Ok(path);
        }
        self.first(&[name], |p| Ok(client.find_exact(p)?.is_some()))?
            .ok_or_else(|| format!("Missing actor texture {path}"))
    }

    fn face(
        &self,
        id: u32,
        mut exists: impl FnMut(&str) -> Result<bool, String>,
    ) -> Result<(Option<String>, String), String> {
        let stem = format!("f{id:02}");
        let mask = self.first(
            &[&format!("{stem}_0.tga"), &format!("{stem}_0.png")],
            &mut exists,
        )?;
        let detail = if mask.is_some() {
            format!("{stem}_1")
        } else {
            stem
        };
        let path = self
            .first(
                &[&format!("{detail}.tga"), &format!("{detail}.png")],
                exists,
            )?
            .ok_or_else(|| format!("Missing authored face texture {}/{detail}", self.roots[0]))?;
        Ok((mask, path))
    }

    pub(super) fn upload_face(
        &self,
        uploader: &mut TextureUploader<'_, '_>,
        id: u32,
        paint: Option<ActorPaint>,
    ) -> Result<(u32, String), String> {
        let (mask, path) = self.face(id, |p| Ok(uploader.client.find_exact(p)?.is_some()))?;
        match mask {
            Some(mask) => uploader.layered_actor(&mask, &[path], None, paint),
            None => uploader.required(&[path], TextureSampler::repeat_linear()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(names: &str) -> Result<CharacterLayers, String> {
        let mut layers = CharacterLayers::from("character_/child");
        layers.append(names)?;
        Ok(layers)
    }

    #[test]
    fn lists_are_flat_ordered_and_scoped_to_the_base() {
        let layers = folders("child, missing,first, FIRST,,last").unwrap();
        let roots = layers.motion_roots("character_/child");
        assert_eq!(
            roots,
            [
                "character_/child",
                "character_/missing",
                "character_/first",
                "character_/last"
            ]
        );
        let costume = "character_/child/costume/set/winter";
        assert_eq!(layers.motion_roots(costume), [costume]);
        assert!(!layers.inherits(costume));
        let files = [
            "character_/child/model.1s",
            "character_/last/model.1s",
            "character_/first/0.png",
            "character_/last/0.png",
            "character_/child/1.png",
            "character_/first/1.png",
        ];
        for (file, expected) in [
            ("model.1s", files[0]),
            ("0.png", files[2]),
            ("1.png", files[4]),
        ] {
            let path = layers.first(&[file], |p| Ok(files.contains(&p))).unwrap();
            assert_eq!(path.as_deref(), Some(expected));
        }
    }

    #[test]
    fn parents_are_single_components() {
        for name in [
            ".",
            "..",
            "../other",
            "one/two",
            "one\\two",
            "C:root",
            "%2e%2e",
            "other\0",
            "/absolute",
        ] {
            assert!(folders(&format!("first,{name}")).is_err(), "{name:?}");
        }
    }

    #[test]
    fn faces_resolve_each_slot_and_each_plane_independently() {
        let layers = folders("first,last").unwrap();
        let files = [
            "character_/first/f00.png",
            "character_/first/f01_0.png",
            "character_/child/f01_1.png",
            "character_/first/f01_1.png",
            "character_/last/f03.tga",
            "character_/child/f04_0.png",
            "character_/first/f04.png",
        ];
        let face = |id| layers.face(id, |p| Ok(files.contains(&p)));
        assert_eq!(face(0).unwrap(), (None, files[0].into()));
        assert_eq!(face(1).unwrap(), (Some(files[1].into()), files[2].into()));
        assert!(face(2).is_err());
        assert_eq!(face(3).unwrap(), (None, files[4].into()));
        assert!(face(4).is_err());
        assert!(folders("absent").unwrap().face(0, |_| Ok(false)).is_err());
    }

    #[test]
    fn an_unreadable_first_hit_is_fatal() {
        let layers = folders("first,last").unwrap();
        let error = layers
            .face(7, |p| match p {
                "character_/child/f07.png" => Err("unreadable image".to_owned()),
                "character_/first/f07.png" => panic!("read through the broken image"),
                _ => Ok(false),
            })
            .unwrap_err();
        assert_eq!(error, "unreadable image");
    }
}
