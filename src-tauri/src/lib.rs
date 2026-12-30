//! RandomTTV desktop settings. Credentials are stored separately by the Twitch client.
pub mod api;
pub mod loopback;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::Path,
};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Category {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Preferences {
    pub categories: Vec<Category>,
    pub maximum: u32,
    #[serde(default)]
    pub language: String,
    pub volume: u8,
    pub muted: bool,
    pub theme: Theme,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            categories: [
                ("509658", "Just Chatting", true),
                ("26936", "Music", true),
                ("509660", "Art", true),
                ("27471", "Minecraft", true),
                ("509672", "IRL", false),
                ("743", "Chess", false),
            ]
            .into_iter()
            .map(|(id, name, enabled)| Category {
                id: id.into(),
                name: name.into(),
                enabled,
            })
            .collect(),
            maximum: 50,
            language: String::new(),
            volume: 50,
            muted: false,
            theme: Theme::System,
        }
    }
}

impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        let mut unique = HashSet::new();
        if self.volume > 100
            || !valid_language(&self.language)
            || self.maximum > 10_000_000
            || self.categories.len() > 24
            || self.categories.iter().any(|c| {
                !valid_id(&c.id)
                    || !unique.insert(&c.id)
                    || c.name.trim().is_empty()
                    || c.name.len() > 512
            })
        {
            return Err("Check the volume, language, viewer limit and category list.".into());
        }
        Ok(())
    }
}

pub fn valid_language(value: &str) -> bool {
    matches!(value, "" | "other")
        || (value.len() == 2 && value.bytes().all(|b| b.is_ascii_lowercase()))
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_digit())
}

pub fn load(dir: &Path) -> Result<Preferences, String> {
    let data = match fs::read(dir.join("settings.json")) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Preferences::default()),
        Err(_) => return Err("Could not open your preferences. Check file permissions.".into()),
    };
    let p: Preferences = serde_json::from_slice(&data)
        .map_err(|_| "Could not read settings.json. Your existing file has been preserved.")?;
    p.validate()?;
    Ok(p)
}

pub fn save(dir: &Path, p: &Preferences) -> Result<(), String> {
    p.validate()?;
    replace_settings(dir, &|file| {
        serde_json::to_vec_pretty(p)
            .map_err(io::Error::from)
            .and_then(|bytes| file.write_all(&bytes))
    })
    .map_err(|_| "Could not save preferences. Check your disk space and permissions.".into())
}

// Stage changes beside the original so a failed or partial write never replaces it.
fn replace_settings(dir: &Path, write: &dyn Fn(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let mut staged = fs::create_dir_all(dir).and_then(|()| tempfile::NamedTempFile::new_in(dir))?;
    write(staged.as_file_mut()).and_then(|()| staged.as_file().sync_all())?;
    staged.persist(dir.join("settings.json"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_persists_and_old_settings_allow_all_languages() {
        let tmp = tempfile::tempdir().unwrap();
        let mut old = serde_json::to_value(Preferences::default()).unwrap();
        old.as_object_mut().unwrap().remove("language");
        fs::write(tmp.path().join("settings.json"), old.to_string()).unwrap();
        let mut p = load(tmp.path()).unwrap();
        assert_eq!(p.language, "");
        for lang in ["fr", "other", ""] {
            p.language = lang.into();
            save(tmp.path(), &p).unwrap();
            assert_eq!(load(tmp.path()).unwrap(), p);
        }
        for lang in ["EN", "en-US", "4t"] {
            assert!(!valid_language(lang));
        }
    }
    #[test]
    fn round_trip_and_failed_updates() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut p = load(dir).unwrap();
        assert_eq!(p, Preferences::default());
        let irl = p
            .categories
            .iter()
            .find(|item| item.id == "509672")
            .unwrap();
        assert_eq!(irl.name, "IRL");
        assert!(!irl.enabled);
        save(dir, &p).unwrap();
        p.maximum = 0;
        p.categories.remove(1);
        p.volume = 100;
        p.theme = Theme::Dark;
        save(dir, &p).unwrap();
        assert_eq!(load(dir).unwrap(), p);
        p.volume = 101;
        assert!(save(dir, &p).is_err());
        p.volume = 100;
        p.maximum = 10_000_001;
        assert!(p.validate().is_err());
        p.maximum = 1;
        p.categories.push(p.categories[0].clone());
        assert!(p.validate().is_err());
        p.categories[0].id = "bad".into();
        assert!(p.validate().is_err());
        let path = dir.join("settings.json");
        assert!(save(&path, &Preferences::default()).is_err());
        fs::write(&path, serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(load(dir).is_err());
        fs::write(&path, "{").unwrap();
        assert!(load(dir).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
        fs::remove_file(&path).unwrap();
        fs::create_dir(path).unwrap();
        assert!(load(dir).is_err());
        assert!(save(dir, &Preferences::default()).is_err());
    }

    #[test]
    fn partial_writes_preserve_the_previous_file_and_remove_staging_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        save(dir, &Preferences::default()).unwrap();
        let failed = replace_settings(dir, &|file| {
            file.write_all(b"{").unwrap();
            Err(io::Error::other("out of space"))
        });
        assert!(failed.is_err());
        assert_eq!(load(dir).unwrap(), Preferences::default());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
}
