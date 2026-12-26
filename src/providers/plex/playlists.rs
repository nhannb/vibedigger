//! Match exact file paths. Only edit a playlist identified by a previous create response.
use super::Plex;
use crate::contracts::{Playlist, ProviderError, Published};
use reqwest::Method;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

fn bad(text: &str) -> ProviderError {
    ProviderError::BadResponse(text.into())
}

fn number(value: &Value) -> Result<u64, ProviderError> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .ok_or_else(|| bad("missing playlist or track id"))
}

fn metadata(value: &Value) -> Result<&Value, ProviderError> {
    value
        .pointer("/MediaContainer/Metadata/0")
        .ok_or_else(|| bad("missing playlist metadata"))
}

fn identity(machine: &str, item: &Value) -> Result<String, ProviderError> {
    let key = number(&item["ratingKey"])?;
    let guid = item["guid"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| bad("missing playlist GUID"))?;
    Ok(format!("{key}:{machine}:{guid}"))
}

impl Plex {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, ProviderError> {
        self.service
            .send(method, path, query, None)
            .await?
            .ok_or_else(|| bad("server playlist or library unavailable"))
    }

    // Keep only matching ids, even for a large library.
    async fn pages(
        &self,
        path: &str,
        tracks: bool,
        mut visit: impl FnMut(&Value) -> Result<(), ProviderError>,
    ) -> Result<(), ProviderError> {
        let mut start = 0;
        loop {
            let offset = start.to_string();
            let mut query = vec![
                ("X-Plex-Container-Start", offset.as_str()),
                ("X-Plex-Container-Size", "200"),
            ];
            if tracks {
                query.push(("type", "10"));
            }
            let page = self.request(Method::GET, path, &query).await?;
            let container = &page["MediaContainer"];
            let count = number(&container["size"])?;
            if count == 0 {
                return Ok(());
            }
            let items = container["Metadata"]
                .as_array()
                .ok_or_else(|| bad("missing track list"))?;
            if count != items.len() as u64
                || container["offset"].as_u64().is_some_and(|n| n != start)
            {
                return Err(bad("incomplete track list"));
            }
            for item in items {
                visit(item)?;
            }
            start += count;
            if start >= container["totalSize"].as_u64().unwrap_or(count) {
                return Ok(());
            }
        }
    }

    async fn resolve(&self, list: &Playlist) -> Result<Vec<u64>, ProviderError> {
        if list.paths.is_empty() {
            return Ok(vec![]);
        }
        let paths: Vec<_> = list
            .paths
            .iter()
            .map(|p| self.music.theirs.join(p.as_str()))
            .collect();
        let mut found: HashMap<_, Option<u64>> =
            paths.iter().map(|p| (p.as_path(), None)).collect();
        for section in self.sections().await? {
            self.pages(&format!("/library/sections/{section}/all"), true, |item| {
                for media in item["Media"].as_array().into_iter().flatten() {
                    for part in media["Part"].as_array().into_iter().flatten() {
                        if let Some(file) = part["file"].as_str()
                            && let Some(slot) = found.get_mut(std::path::Path::new(file))
                        {
                            let id = number(&item["ratingKey"])?;
                            if slot.is_some_and(|old| old != id) {
                                return Err(bad("multiple server tracks have the same path"));
                            }
                            *slot = Some(id);
                        }
                    }
                }
                Ok(())
            })
            .await?;
        }
        let ids: Vec<_> = paths.iter().filter_map(|p| found[p.as_path()]).collect();
        if ids.len() != paths.len() {
            return Err(bad(&format!(
                "Waiting for {} track(s) to be indexed. Check the server music path if this persists.",
                paths.len() - ids.len()
            )));
        }
        if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err(bad("multiple local tracks match one server recording"));
        }
        Ok(ids)
    }

    async fn entries(&self, path: &str) -> Result<Vec<(u64, u64)>, ProviderError> {
        let mut entries = vec![];
        self.pages(path, false, |item| {
            entries.push((
                number(&item["ratingKey"])?,
                number(&item["playlistItemID"])?,
            ));
            Ok(())
        })
        .await?;
        Ok(entries)
    }

    pub(super) async fn publish_list(&self, list: &Playlist) -> Result<Published, ProviderError> {
        let root = self.request(Method::GET, "/", &[]).await?;
        let machine = root["MediaContainer"]["machineIdentifier"]
            .as_str()
            .filter(|m| !m.is_empty())
            .ok_or_else(|| bad("missing server id"))?;
        let desired = self.resolve(list).await?;
        let uri = |ids: &[u64]| {
            let keys = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            format!("server://{machine}/com.plexapp.plugins.library/library/metadata/{keys}")
        };
        let Some(saved) = &list.remote else {
            let first = desired
                .chunks(100)
                .next()
                .ok_or_else(|| bad("empty playlist"))?;
            let created = self
                .request(
                    Method::POST,
                    "/playlists",
                    &[
                        ("type", "audio"),
                        ("smart", "0"),
                        ("title", &list.name),
                        ("uri", &uri(first)),
                    ],
                )
                .await?;
            return Ok(Published::Created(identity(machine, metadata(&created)?)?));
        };
        let key = saved
            .split(':')
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| bad("invalid saved playlist id"))?;
        let path = format!("/playlists/{key}");
        let response = self.request(Method::GET, &path, &[]).await?;
        let item = metadata(&response)?;
        if &identity(machine, item)? != saved
            || item["playlistType"] != "audio"
            || item["smart"] == true
            || item["smart"] == 1
        {
            return Err(bad("playlist identity changed. No changes made"));
        }
        if item["title"] != list.name {
            self.request(Method::PUT, &path, &[("title", &list.name)])
                .await?;
        }
        let items = format!("{path}/items");
        let mut entries = self.entries(&items).await?;
        let present: HashSet<_> = entries.iter().map(|e| e.0).collect();
        let missing: Vec<_> = desired
            .iter()
            .copied()
            .filter(|id| !present.contains(id))
            .collect();
        for chunk in missing.chunks(100) {
            self.request(Method::PUT, &items, &[("uri", &uri(chunk))])
                .await?;
        }
        if !missing.is_empty() {
            entries = self.entries(&items).await?;
        }
        // Move the desired prefix into place before removing any obsolete items.
        for (index, id) in desired.iter().enumerate() {
            let Some(offset) = entries[index..].iter().position(|e| e.0 == *id) else {
                return Err(bad("server did not add all tracks"));
            };
            if offset == 0 {
                continue;
            }
            let entry = entries.remove(index + offset);
            let after = index.checked_sub(1).map(|i| entries[i].1.to_string());
            let query = after.as_deref().map(|v| ("after", v));
            self.request(
                Method::PUT,
                &format!("{items}/{}/move", entry.1),
                query.as_slice(),
            )
            .await?;
            entries.insert(index, entry);
        }
        for (_, id) in &entries[desired.len()..] {
            self.request(Method::DELETE, &format!("{items}/{id}"), &[])
                .await?;
        }
        Ok(Published::Synced)
    }
}
