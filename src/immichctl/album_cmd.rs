use super::ImmichCtl;
use super::assets::Assets;
use super::types::{AlbumResponseDto, BulkIdsDto};
use anyhow::{Context, Result, bail};
use uuid::Uuid;

impl ImmichCtl {
    pub async fn album_assign(&mut self, name: &str) -> Result<()> {
        let sel = Assets::load(&self.assets_file);
        if sel.is_empty() {
            eprintln!("Selection is empty, nothing to assign to album.");
            return Ok(());
        }

        let album_id = self.find_album_by_name(name).await?;
        let dto = BulkIdsDto {
            ids: sel.asset_uuids(),
        };
        let resp = self
            .immich()?
            .add_assets_to_album(&album_id, &dto)
            .await
            .context("Could not assign assets to album")?;
        let cnt = resp.iter().filter(|r| r.success).count();
        eprintln!("Assigned {} assets to album '{}'.", cnt, name);
        Ok(())
    }

    pub async fn album_unassign(&mut self, name: &str) -> Result<()> {
        let sel = Assets::load(&self.assets_file);
        if sel.is_empty() {
            eprintln!("Selection is empty, nothing to unassign.");
            return Ok(());
        }

        let album_id = self.find_album_by_name(name).await?;
        let dto = BulkIdsDto {
            ids: sel.asset_uuids(),
        };
        let resp = self
            .immich()?
            .remove_asset_from_album(&album_id, &dto)
            .await
            .context("Could not unassign assets from album")?;
        let cnt = resp.iter().filter(|r| r.success).count();
        eprintln!("Unassigned {} assets from album '{}'.", cnt, name);
        Ok(())
    }

    pub async fn find_album_by_name(&self, name: &str) -> Result<Uuid> {
        let albums_resp = self
            .immich()?
            .get_all_albums(None, None, None, None, None)
            .await
            .context("Could not retrieve albums")?;

        let mut it = albums_resp.iter().filter(|a| a.album_name == name);
        match (it.next(), it.next()) {
            (None, _) => bail!("Album not found: '{}'", name),
            (Some(a), None) => Ok(a.id),
            _ => bail!("Album name is not unique: '{}'", name),
        }
    }

    pub async fn album_list(&self) -> Result<()> {
        let albums_resp = self
            .immich()?
            .get_all_albums(None, None, None, None, None)
            .await
            .context("Could not retrieve albums")?;
        let mut albums: Vec<&AlbumResponseDto> = albums_resp.iter().collect();
        albums.sort_by(|a, b| a.album_name.cmp(&b.album_name));
        for album in albums {
            println!("{}", album.album_name);
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use crate::immichctl::tests::create_immichctl_with_server;
    use crate::immichctl::types::AlbumResponseDto;
    use anyhow::Result;
    use chrono::DateTime;
    use uuid::Uuid;

    pub fn create_album(id: &str, name: &str) -> AlbumResponseDto {
        let timestamp = DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        AlbumResponseDto {
            id: Uuid::parse_str(id).unwrap(),
            album_name: name.to_string(),
            created_at: timestamp,
            updated_at: timestamp,
            asset_count: 1,
            album_thumbnail_asset_id: None,
            shared: false,
            start_date: None,
            end_date: None,
            has_shared_link: false,
            album_users: vec![],
            contributor_counts: vec![],
            description: None,
            is_activity_enabled: false,
            is_pinned: false,
            last_modified_asset_timestamp: None,
            order: None,
        }
    }

    #[tokio::test]
    async fn test_find_album_by_name() -> Result<()> {
        let (ctl, mut server) = create_immichctl_with_server().await;

        let albums = vec![
            create_album("a1a7f1a9-7394-49f7-a5a3-e876a7e16ab1", "Album 1"),
            create_album("a1a7f1a9-7394-49f7-a5a3-e876a7e16ab2", "Album 2"),
            create_album("a1a7f1a9-7394-49f7-a5a3-e876a7e16ab3", "Another Album"),
            create_album("a1a7f1a9-7394-49f7-a5a3-e876a7e16ab4", "Album 2"), // Duplicate name
        ];

        let mock = server
            .mock("GET", "/api/albums")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(serde_json::to_string(&albums)?)
            .expect(3)
            .create_async()
            .await;

        // Find an existing album with a unique name
        let result = ctl.find_album_by_name("Album 1").await;
        assert!(result.is_ok());
        assert_eq!(
            result.unwrap(),
            Uuid::parse_str("a1a7f1a9-7394-49f7-a5a3-e876a7e16ab1").unwrap()
        );

        // Album not found
        let result = ctl.find_album_by_name("Nonexistent Album").await;
        assert!(result.is_err());
        assert_eq!(
            result.err().unwrap().to_string(),
            "Album not found: 'Nonexistent Album'"
        );

        // Album name is not unique
        let result = ctl.find_album_by_name("Album 2").await;
        assert!(result.is_err());
        assert_eq!(
            result.err().unwrap().to_string(),
            "Album name is not unique: 'Album 2'"
        );

        mock.assert_async().await;
        Ok(())
    }
}
