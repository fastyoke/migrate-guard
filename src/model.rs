//! Pure collision + renumber logic. No I/O.

use crate::MigrationFile;
use std::path::PathBuf;

/// Where a version was observed.
#[derive(Debug, Clone)]
pub enum Source {
    WorkingTree,
    Branch(String),
}

#[derive(Debug, Clone)]
pub struct Located {
    pub source: Source,
    pub filename: String,
    pub path: PathBuf,
}

/// One observation for `detect_collisions`.
#[derive(Debug, Clone)]
pub struct Observation {
    pub role: String,
    pub version: u64,
    pub source: Source,
    pub file: MigrationFile,
}

#[derive(Debug)]
pub struct Collision {
    pub role: String,
    pub version: u64,
    pub occurrences: Vec<Located>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Rename {
    pub from: PathBuf,
    pub to: PathBuf,
    pub old_version: u64,
    pub new_version: u64,
}

/// Highest version among files (0 if empty).
pub fn max_version(files: &[MigrationFile]) -> u64 {
    files.iter().map(|f| f.version).max().unwrap_or(0)
}

/// Assign a contiguous block of versions strictly above `floor` to the topic
/// files, preserving their relative order — but ONLY if at least one topic
/// file is at or below the floor (i.e. actually collides). If every topic file
/// is already above the floor, return an empty plan (idempotent no-op).
pub fn plan_renumber(topic_files: &[MigrationFile], floor: u64) -> Vec<Rename> {
    let mut sorted: Vec<&MigrationFile> = topic_files.iter().collect();
    sorted.sort_by_key(|f| f.version);

    let needs = sorted.iter().any(|f| f.version <= floor);
    if !needs {
        return Vec::new();
    }

    let width = topic_files.iter().map(|f| f.width).max().unwrap_or(4);
    let mut plan = Vec::new();
    for (k, f) in sorted.iter().enumerate() {
        let new_version = floor + 1 + k as u64;
        if new_version != f.version {
            let new_name = format!("{new_version:0width$}_{}.sql", f.description);
            let to = f.path.with_file_name(new_name);
            plan.push(Rename {
                from: f.path.clone(),
                to,
                old_version: f.version,
                new_version,
            });
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn mf(version: u64, width: usize, desc: &str) -> MigrationFile {
        MigrationFile {
            version,
            width,
            description: desc.to_string(),
            filename: format!("{version:0width$}_{desc}.sql"),
            path: Path::new("migrations").join(format!("{version:0width$}_{desc}.sql")),
        }
    }

    #[test]
    fn max_of_empty_is_zero() {
        assert_eq!(max_version(&[]), 0);
    }

    #[test]
    fn no_collision_is_noop() {
        let files = [mf(287, 4, "a"), mf(288, 4, "b")];
        assert!(plan_renumber(&files, 286).is_empty());
    }

    #[test]
    fn collision_packs_above_floor_in_order() {
        let files = [mf(286, 4, "a"), mf(287, 4, "b")];
        let plan = plan_renumber(&files, 288);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].new_version, 289);
        assert_eq!(plan[1].new_version, 290);
        assert_eq!(plan[0].to.file_name().unwrap(), "0289_a.sql");
        assert_eq!(plan[1].to.file_name().unwrap(), "0290_b.sql");
    }

    #[test]
    fn renumber_is_idempotent() {
        let files = [mf(286, 4, "a")];
        let plan = plan_renumber(&files, 288);
        assert_eq!(plan[0].new_version, 289);
        let after = [mf(289, 4, "a")];
        assert!(plan_renumber(&after, 288).is_empty());
    }

    #[test]
    fn widens_at_decade_boundary() {
        let files = [mf(1, 4, "a")];
        let plan = plan_renumber(&files, 9999);
        assert_eq!(plan[0].to.file_name().unwrap(), "10000_a.sql");
    }
}
