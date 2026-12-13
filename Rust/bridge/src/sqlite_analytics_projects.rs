//! Project totals and per-project distinct sessions from the existing analytics event scan.
use super::{Groups, Summary};
use crate::RawUsage;
use crate::apple_sqlite::*;
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    slice,
};

#[repr(C)]
pub struct ProjectRow {
    id: *const u8,
    id_len: usize,
    name: *const u8,
    name_len: usize,
    sessions: usize,
    model: Summary,
}
pub type VisitProject = extern "C" fn(*mut c_void, ProjectRow);

#[derive(Default)]
pub(super) struct Projects {
    rows: HashMap<Box<[u8]>, Project>,
    pairs: usize,
    groups: usize,
}
struct Project {
    name: Option<Option<Box<[u8]>>>,
    sessions: HashSet<Box<[u8]>>,
    models: HashMap<usize, Box<Groups>>,
}

// SAFETY: the caller has stepped the statement to a row. The borrowed bytes
// are consumed synchronously, before the statement steps or resets.
pub(super) struct Row(pub(super) *mut c_void);
impl Row {
    pub(super) fn text(&self, column: i32, limit: i32) -> Option<Option<&[u8]>> {
        let stmt = self.0;
        match unsafe { sqlite3_column_type(stmt, column) } {
            SQLITE_NULL => Some(None),
            SQLITE_TEXT => {
                let ptr = unsafe { sqlite3_column_text(stmt, column) };
                let len = unsafe { sqlite3_column_bytes(stmt, column) };
                if ptr.is_null() || !(0..=limit).contains(&len) {
                    return None;
                }
                Some(Some(unsafe { slice::from_raw_parts(ptr, len as usize) }))
            }
            _ => None,
        }
    }
}

// Both projections read the same event, but may fall back independently.
// Borrow the two text columns until the next event step. A metadata lookup,
// including a missing record, is valid only for this event in this transaction.
pub(super) struct Dimensions<'a> {
    event: &'a Row,
    lookup: Row,
    pub(super) project: Option<Option<&'a [u8]>>,
    pub(super) session: Option<Option<&'a [u8]>>,
    found: Option<bool>,
}

impl<'a> Dimensions<'a> {
    pub(super) fn new(event: &'a Row, lookup: Row) -> Self {
        Self {
            event,
            lookup,
            project: event.text(7, 512),
            session: event.text(8, 256),
            found: None,
        }
    }

    pub(super) fn metadata(&mut self) -> Result<Option<&Row>, DimensionError> {
        if self.session.ok_or(Fallback)?.is_none() {
            return Ok(None);
        }
        let found = match self.found {
            Some(found) => found,
            None => {
                // SAFETY: the host lends distinct statements for the full scan.
                let found = unsafe { step_metadata(self.event.0, self.lookup.0) }?;
                self.found = Some(found);
                found
            }
        };
        Ok(found.then_some(&self.lookup))
    }
}

// Bind the original SQLite value with its exact storage class. Both statements
// are exclusively borrowed from the same read transaction.
unsafe fn step_metadata(stmt: *mut c_void, metadata: *mut c_void) -> Result<bool, DimensionError> {
    let value = unsafe { sqlite3_column_value(stmt, 8) };
    if value.is_null()
        || unsafe { sqlite3_reset(metadata) } != 0
        || unsafe { sqlite3_bind_value(metadata, 1, value) } != 0
    {
        return Err(DimensionError::Database);
    }
    match unsafe { sqlite3_step(metadata) } {
        SQLITE_ROW => Ok(true),
        SQLITE_DONE => Ok(false),
        _ => Err(DimensionError::Database),
    }
}

pub(super) enum DimensionError {
    Fallback,
    Database,
}
use DimensionError::Fallback;

impl Project {
    fn observe_name(&mut self, name: Option<&[u8]>) -> Result<(), DimensionError> {
        if let Some(known) = &self.name {
            // SQLite chooses the MAX name in its first model/pricing group. Leave
            // historical renames and ambiguous old metadata to that same query.
            return if known.as_deref() == name {
                Ok(())
            } else {
                Err(Fallback)
            };
        }
        if name.is_some_and(|s| s.contains(&0) || std::str::from_utf8(s).is_err()) {
            return Err(Fallback);
        }
        self.name = Some(name.map(Box::from));
        Ok(())
    }
}

impl Projects {
    pub(super) fn add(
        &mut self,
        row: &mut Dimensions<'_>,
        model: usize,
        class: usize,
        usage: RawUsage,
    ) -> Result<(), DimensionError> {
        let stored_id = row.project.ok_or(Fallback)?;
        // Session summaries accept 512 bytes. Project IDs stop at 256.
        if stored_id.is_some_and(|id| id.len() > 256) {
            return Err(Fallback);
        }
        let id = stored_id.unwrap_or(b"unknown-project");
        if stored_id == Some(b"unknown-project".as_slice()) {
            return Err(Fallback);
        }
        let session = row.session.ok_or(Fallback)?;
        let project = if let Some(existing) = self.rows.get_mut(id) {
            existing
        } else {
            if self.rows.len() >= 8192 || !id.iter().all(|b| (0x20..=0x7e).contains(b)) {
                return Err(Fallback);
            }
            self.rows.entry(Box::from(id)).or_insert_with(|| Project {
                name: None,
                sessions: HashSet::new(),
                models: HashMap::new(),
            })
        };
        if let Some(session) = session {
            if !project.sessions.contains(session) {
                if self.pairs >= 65_536 {
                    return Err(Fallback);
                }
                // Both SELECTs share the host's read transaction. Once a project/session
                // pair is known, its joined name cannot change during this snapshot.
                if let Some(meta) = row.metadata()? {
                    project.observe_name(meta.text(0, 512).ok_or(Fallback)?)?
                } else {
                    project.observe_name(None)?
                }
                project.sessions.insert(Box::from(session));
                self.pairs += 1;
            }
        } else {
            project.observe_name(None)?;
        }
        super::add_model(
            &mut project.models,
            &mut self.groups,
            16_384,
            model,
            class,
            usage,
        )
    }

    pub(super) fn emit(
        self,
        names: &[Option<&[u8]>],
        threshold: i64,
        context: *mut c_void,
        visit: VisitProject,
    ) {
        for (id, project) in self.rows {
            let name = project.name.as_ref().and_then(Option::as_deref);
            for (model, groups) in project.models {
                if let Some(summary) = groups.summary(-1, names[model], threshold) {
                    visit(
                        context,
                        ProjectRow {
                            id: id.as_ptr(),
                            id_len: id.len(),
                            name: name.map_or(std::ptr::null(), |n| n.as_ptr()),
                            name_len: name.map_or(0, |n| n.len()),
                            sessions: project.sessions.len(),
                            model: summary,
                        },
                    );
                }
            }
        }
    }
}
