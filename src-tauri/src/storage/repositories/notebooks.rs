use crate::storage::errors::StorageError;
use crate::storage::models::{CreateNotebookDto, Notebook, UpdateNotebookDto};
use rusqlite::{params, Connection, Row};

pub struct NotebookRepository;

impl NotebookRepository {
    fn map_row(row: &Row) -> rusqlite::Result<Notebook> {
        Ok(Notebook {
            id: row.get(0)?,
            name: row.get(1)?,
            parent_id: row.get(2)?,
            created_at: row.get(3)?,
            modified_at: row.get(4)?,
        })
    }

    fn load_parent_and_children_maps(
        conn: &Connection,
    ) -> Result<
        (
            std::collections::HashMap<String, Notebook>,
            std::collections::HashMap<String, Vec<String>>,
        ),
        StorageError,
    > {
        let all = Self::list(conn)?;
        let mut by_id = std::collections::HashMap::with_capacity(all.len());
        let mut children: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for nb in all {
            if let Some(ref pid) = nb.parent_id {
                children.entry(pid.clone()).or_default().push(nb.id.clone());
            }
            by_id.insert(nb.id.clone(), nb);
        }
        Ok((by_id, children))
    }

    fn depth_in_map(
        by_id: &std::collections::HashMap<String, Notebook>,
        id: &str,
    ) -> usize {
        let mut depth = 1usize;
        let mut curr = by_id.get(id).and_then(|nb| nb.parent_id.as_deref());
        let mut visited = std::collections::HashSet::new();
        visited.insert(id);

        while let Some(ancestor_id) = curr {
            if !visited.insert(ancestor_id) {
                break; // Cycle protection
            }
            depth += 1;
            curr = by_id
                .get(ancestor_id)
                .and_then(|anc| anc.parent_id.as_deref());
        }
        depth
    }

    fn subtree_height_in_map(
        children: &std::collections::HashMap<String, Vec<String>>,
        id: &str,
        visited: &mut std::collections::HashSet<String>,
    ) -> usize {
        if !visited.insert(id.to_string()) {
            return 0; // Cycle protection
        }
        let mut max_child_height = 0usize;
        if let Some(child_ids) = children.get(id) {
            for child_id in child_ids {
                let h = Self::subtree_height_in_map(children, child_id, visited);
                if h > max_child_height {
                    max_child_height = h;
                }
            }
        }
        visited.remove(id);
        1 + max_child_height
    }

    pub fn get_depth(conn: &Connection, id: &str) -> Result<usize, StorageError> {
        let (by_id, _) = Self::load_parent_and_children_maps(conn)?;
        Ok(Self::depth_in_map(&by_id, id))
    }

    pub fn create(conn: &Connection, dto: CreateNotebookDto) -> Result<Notebook, StorageError> {
        let name = dto.name.trim();
        crate::storage::limits::validate_notebook_name(name)?;

        // Validate parent_id exists and check nesting depth in a single query
        if let Some(ref pid) = dto.parent_id {
            let (by_id, _) = Self::load_parent_and_children_maps(conn)?;
            if !by_id.contains_key(pid.as_str()) {
                return Err(StorageError::InvalidHierarchy(format!(
                    "Parent notebook with ID '{pid}' does not exist"
                )));
            }

            let parent_depth = Self::depth_in_map(&by_id, pid);
            if parent_depth >= crate::storage::limits::MAX_NOTEBOOK_NESTING_DEPTH {
                return Err(StorageError::InvalidHierarchy(format!(
                    "Cannot create sub-notebook: maximum nesting depth of {} levels exceeded",
                    crate::storage::limits::MAX_NOTEBOOK_NESTING_DEPTH
                )));
            }
        }

        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();

        conn.execute(
            "INSERT INTO notebooks (id, name, parent_id, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, dto.parent_id, now, now],
        )?;

        Ok(Notebook {
            id,
            name: name.to_string(),
            parent_id: dto.parent_id,
            created_at: now.clone(),
            modified_at: now,
        })
    }

    pub fn list(conn: &Connection) -> Result<Vec<Notebook>, StorageError> {
        let mut stmt = conn.prepare(
            "SELECT id, name, parent_id, created_at, modified_at
             FROM notebooks
             ORDER BY parent_id ASC, name ASC",
        )?;

        let iter = stmt.query_map([], Self::map_row)?;
        let mut notebooks = Vec::new();
        for item in iter {
            notebooks.push(item?);
        }
        Ok(notebooks)
    }

    pub fn get_by_id(conn: &Connection, id: &str) -> Result<Option<Notebook>, StorageError> {
        let mut stmt = conn.prepare(
            "SELECT id, name, parent_id, created_at, modified_at
             FROM notebooks
             WHERE id = ?1",
        )?;

        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(Self::map_row(row)?))
        } else {
            Ok(None)
        }
    }

    pub fn update(
        conn: &Connection,
        id: &str,
        dto: UpdateNotebookDto,
    ) -> Result<Notebook, StorageError> {
        let existing = Self::get_by_id(conn, id)?
            .ok_or_else(|| StorageError::NotFound(format!("Notebook with id '{id}' not found")))?;

        let name = dto.name.trim();
        crate::storage::limits::validate_notebook_name(name)?;

        let now = chrono::Utc::now().to_rfc3339();

        conn.execute(
            "UPDATE notebooks
             SET name = ?1, modified_at = ?2
             WHERE id = ?3",
            params![name, now, id],
        )?;

        Ok(Notebook {
            id: id.to_string(),
            name: name.to_string(),
            parent_id: existing.parent_id,
            created_at: existing.created_at,
            modified_at: now,
        })
    }

    /// Moves a notebook to a new parent or to root (new_parent_id: None).
    /// Enforces cycle prevention, self-parent rejection, non-existent parent rejection,
    /// and total hierarchy depth limit.
    pub fn move_notebook(
        conn: &Connection,
        id: &str,
        new_parent_id: Option<&str>,
    ) -> Result<Notebook, StorageError> {
        let (by_id, children) = Self::load_parent_and_children_maps(conn)?;
        let existing = by_id
            .get(id)
            .cloned()
            .ok_or_else(|| StorageError::NotFound(format!("Notebook with id '{id}' not found")))?;

        if let Some(target_parent_id) = new_parent_id {
            if target_parent_id == id {
                return Err(StorageError::InvalidHierarchy(
                    "A notebook cannot be its own parent".to_string(),
                ));
            }

            if !by_id.contains_key(target_parent_id) {
                return Err(StorageError::InvalidHierarchy(format!(
                    "Target parent notebook with ID '{target_parent_id}' does not exist"
                )));
            }

            // Cycle detection in memory: traverse ancestors of target_parent_id
            let mut curr = Some(target_parent_id);
            let mut visited = std::collections::HashSet::new();
            while let Some(cid) = curr {
                if cid == id {
                    return Err(StorageError::InvalidHierarchy(
                        "Cannot move a notebook into one of its own descendants (hierarchy cycle)"
                            .to_string(),
                    ));
                }
                if !visited.insert(cid) {
                    break;
                }
                curr = by_id.get(cid).and_then(|nb| nb.parent_id.as_deref());
            }

            // Depth validation: parent_depth + subtree_height <= MAX_NOTEBOOK_NESTING_DEPTH
            let parent_depth = Self::depth_in_map(&by_id, target_parent_id);
            let mut height_visited = std::collections::HashSet::new();
            let height = Self::subtree_height_in_map(&children, id, &mut height_visited);
            if parent_depth + height > crate::storage::limits::MAX_NOTEBOOK_NESTING_DEPTH {
                return Err(StorageError::InvalidHierarchy(format!(
                    "Moving this notebook would exceed the maximum nesting depth of {} levels",
                    crate::storage::limits::MAX_NOTEBOOK_NESTING_DEPTH
                )));
            }
        }

        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE notebooks SET parent_id = ?1, modified_at = ?2 WHERE id = ?3",
            params![new_parent_id, now, id],
        )?;

        let mut updated = existing;
        updated.parent_id = new_parent_id.map(str::to_string);
        updated.modified_at = now;
        Ok(updated)
    }

    pub fn delete(conn: &mut Connection, id: &str) -> Result<bool, StorageError> {
        let _existing = Self::get_by_id(conn, id)?
            .ok_or_else(|| StorageError::NotFound(format!("Notebook with id '{id}' not found")))?;

        // Verify no child notebooks exist
        let child_count: i64 = conn.query_row(
            "SELECT COUNT(1) FROM notebooks WHERE parent_id = ?1",
            params![id],
            |row| row.get(0),
        )?;

        if child_count > 0 {
            return Err(StorageError::DeleteBlocked(
                "This notebook contains sub-notebooks. Move or delete the sub-notebooks before deleting this notebook.".to_string(),
            ));
        }

        // Transactional delete: unassign notes, then delete notebook
        let tx = conn.transaction()?;

        tx.execute(
            "UPDATE notes SET notebook_id = NULL WHERE notebook_id = ?1",
            params![id],
        )?;

        let rows_affected = tx.execute("DELETE FROM notebooks WHERE id = ?1", params![id])?;

        tx.commit()?;

        Ok(rows_affected > 0)
    }

    /// Reconstructs the human-readable hierarchy path (e.g. "Work / Projects") for a notebook.
    /// Traverses parent references up to the root, defending against cycles.
    pub fn get_hierarchy_path(conn: &Connection, id: &str) -> Result<String, StorageError> {
        let (by_id, _) = Self::load_parent_and_children_maps(conn)?;
        let mut segments = Vec::new();
        let mut current_id = Some(id);
        let mut visited = std::collections::HashSet::new();

        while let Some(cid) = current_id {
            if !visited.insert(cid) {
                break; // Defensive cycle prevention
            }
            if let Some(nb) = by_id.get(cid) {
                segments.push(nb.name.as_str());
                current_id = nb.parent_id.as_deref();
            } else {
                break;
            }
        }

        segments.reverse();
        if segments.is_empty() {
            Ok("Unfiled".to_string())
        } else {
            Ok(segments.join(" / "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::database::init_connection;
    use crate::storage::migrations::run_migrations;
    use crate::storage::models::CreateNoteDto;
    use crate::storage::repositories::notes::NoteRepository;

    #[test]
    fn test_notebook_hierarchy_and_unicode() {
        let temp_dir = std::env::temp_dir().join(format!("pn_test_nb_{}", uuid::Uuid::new_v4()));
        let db_path = temp_dir.join("database.sqlite");
        let mut conn = init_connection(&db_path).expect("Init connection failed");
        run_migrations(&mut conn).expect("Migrations failed");

        // 1. Rejection of empty notebook name
        let empty_res = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "   ".to_string(),
                parent_id: None,
            },
        );
        assert!(empty_res.is_err(), "Empty notebook name must be rejected");

        // 2. Unicode root notebook
        let root = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "व्यक्तिगत परियोजनाएं 📁".to_string(),
                parent_id: None,
            },
        )
        .expect("Create root notebook failed");
        assert_eq!(root.name, "व्यक्तिगत परियोजनाएं 📁");
        assert_eq!(root.parent_id, None);

        // 3. Child nested notebook
        let child = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Personal Notepad".to_string(),
                parent_id: Some(root.id.clone()),
            },
        )
        .expect("Create child notebook failed");
        assert_eq!(child.parent_id, Some(root.id.clone()));

        // 4. Verification of listing
        let list = NotebookRepository::list(&conn).expect("List failed");
        assert_eq!(list.len(), 2);

        // 5. Verification of get_by_id
        let fetched = NotebookRepository::get_by_id(&conn, &child.id)
            .expect("Get failed")
            .expect("Must exist");
        assert_eq!(fetched.id, child.id);
        assert_eq!(fetched.parent_id, Some(root.id));

        // Clean up
        drop(conn);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_notebook_crud_rename_and_safe_delete_lifecycle() {
        let temp_dir =
            std::env::temp_dir().join(format!("pn_test_nb_crud_{}", uuid::Uuid::new_v4()));
        let db_path = temp_dir.join("database.sqlite");
        let mut conn = init_connection(&db_path).expect("Init connection failed");
        run_migrations(&mut conn).expect("Migrations failed");

        // 1. Invalid parent validation
        let invalid_parent_res = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Orphan Notebook".to_string(),
                parent_id: Some("non-existent-parent-uuid".to_string()),
            },
        );
        assert!(
            invalid_parent_res.is_err(),
            "Non-existent parent must be rejected"
        );

        // 2. Create parent and child
        let parent = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Work".to_string(),
                parent_id: None,
            },
        )
        .expect("Parent creation failed");

        let child = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Projects".to_string(),
                parent_id: Some(parent.id.clone()),
            },
        )
        .expect("Child creation failed");

        // 3. Create note inside parent
        let note = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Parent Note".to_string()),
                content: Some("Important content".to_string()),
                notebook_id: Some(parent.id.clone()),
                ..Default::default()
            },
        )
        .expect("Note create failed");

        // 4. Attempt to delete parent while child exists -> MUST FAIL
        let del_blocked = NotebookRepository::delete(&mut conn, &parent.id);
        assert!(
            del_blocked.is_err(),
            "Deleting parent with children must fail"
        );
        if let Err(StorageError::DeleteBlocked(msg)) = del_blocked {
            assert!(msg.contains("contains sub-notebooks"));
        } else {
            panic!("Expected DeleteBlocked error for sub-notebooks");
        }

        // 5. Rename child
        let renamed_child = NotebookRepository::update(
            &conn,
            &child.id,
            UpdateNotebookDto {
                name: "Active Projects 2026 🚀".to_string(),
            },
        )
        .expect("Rename child failed");
        assert_eq!(renamed_child.name, "Active Projects 2026 🚀");
        assert_eq!(renamed_child.parent_id, Some(parent.id.clone()));
        assert_eq!(renamed_child.id, child.id);

        // 6. Delete child first
        let child_deleted =
            NotebookRepository::delete(&mut conn, &child.id).expect("Delete child failed");
        assert!(child_deleted);
        assert!(NotebookRepository::get_by_id(&conn, &child.id)
            .expect("Query failed")
            .is_none());

        // 7. Now delete parent -> notes must be safely unfiled (notebook_id = NULL)
        let parent_deleted =
            NotebookRepository::delete(&mut conn, &parent.id).expect("Delete parent failed");
        assert!(parent_deleted);
        assert!(NotebookRepository::get_by_id(&conn, &parent.id)
            .expect("Query failed")
            .is_none());

        // Verify note survived intact and is unfiled
        let preserved_note = NoteRepository::get_by_id(&conn, &note.id)
            .expect("Query failed")
            .expect("Note must survive notebook deletion");
        assert_eq!(preserved_note.notebook_id, None);
        assert_eq!(preserved_note.title, "Parent Note");
        assert_eq!(preserved_note.content, "Important content");

        // Clean up
        drop(conn);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
