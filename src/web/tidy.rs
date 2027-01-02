//! The library tasks: what they would change, and doing it.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rusqlite::{OptionalExtension, params_from_iter};
use serde::{Deserialize, Serialize};

use super::downloads::PageQuery;
use super::library::{Page, page};
use super::{App, Failure};
use crate::library::tidy::{self, Run, TagChange, Task};

#[derive(Serialize)]
pub struct Plan {
    id: i64,
    task: String,
    state: String,
    note: Option<String>,
    created_at: i64,
    applied_at: Option<i64>,
    changes: i64,
    chosen: i64,
    /// Changes that cannot be ticked.
    blocked: i64,
    done: i64,
    skipped: i64,
}

/// The latest plans, of all tasks.
pub async fn plans(State(app): State<App>) -> Result<Json<Vec<Plan>>, Failure> {
    let plans = app.db.read(|c| {
        c.prepare_cached(
            "SELECT plan.id, task, plan.state, plan.note, created_at, applied_at,
                    count(plan_change.id), coalesce(sum(is_chosen), 0),
                    coalesce(sum(plan_change.state = 'done'), 0),
                    coalesce(sum(plan_change.state = 'skipped'), 0),
                    coalesce(sum(is_blocked), 0)
             FROM plan LEFT JOIN plan_change ON plan_id = plan.id
             GROUP BY plan.id ORDER BY plan.id DESC LIMIT 50",
        )?
        .query_map([], |row| {
            Ok(Plan {
                id: row.get(0)?,
                task: row.get(1)?,
                state: row.get(2)?,
                note: row.get(3)?,
                created_at: row.get(4)?,
                applied_at: row.get(5)?,
                changes: row.get(6)?,
                chosen: row.get(7)?,
                done: row.get(8)?,
                skipped: row.get(9)?,
                blocked: row.get(10)?,
            })
        })?
        .collect()
    });
    Ok(Json(plans.await?))
}

/// The runs that can be undone, in the order that they would be.
pub async fn history(State(app): State<App>) -> Result<Json<Vec<Run>>, Failure> {
    Ok(Json(app.db.read(tidy::runs).await?))
}

/// How many songs are at each point of the search for lyrics.
#[derive(Serialize)]
pub struct LyricsCount {
    waiting: i64,
    found: i64,
    instrumental: i64,
    /// No service had them.
    none: i64,
    /// Some were tried, but no service answered or nothing could be saved.
    stuck: bool,
}

pub async fn lyrics(State(app): State<App>) -> Result<Json<LyricsCount>, Failure> {
    let count = app.db.read(|c| {
        c.query_row(
            "SELECT count(*) FILTER (WHERE state = 'wanted'),
                    count(*) FILTER (WHERE state = 'found'),
                    count(*) FILTER (WHERE state = 'instrumental'),
                    count(*) FILTER (WHERE state = 'none'),
                    count(*) FILTER (WHERE state = 'wanted' AND checked_at IS NOT NULL) > 0
             FROM lyrics",
            [],
            |row| {
                Ok(LyricsCount {
                    waiting: row.get(0)?,
                    found: row.get(1)?,
                    instrumental: row.get(2)?,
                    none: row.get(3)?,
                    stuck: row.get(4)?,
                })
            },
        )
    });
    Ok(Json(count.await?))
}

/// Written by the upgrade that turned automatic tasks off.
const AUTOMATIC_OFF: &str = "notice.automatic_off";

#[derive(Serialize)]
pub struct Notice {
    automatic_off: bool,
}

pub async fn notice(State(app): State<App>) -> Result<Json<Notice>, Failure> {
    let automatic_off = app.db.read(|c| {
        let sql = "SELECT EXISTS (SELECT 1 FROM setting WHERE key = ?1)";
        c.query_row(sql, [AUTOMATIC_OFF], |row| row.get(0))
    });
    Ok(Json(Notice {
        automatic_off: automatic_off.await?,
    }))
}

/// The user has read it, and it is not said again.
pub async fn close_notice(State(app): State<App>) -> Result<StatusCode, Failure> {
    let close = app
        .db
        .write(|tx| tx.execute("DELETE FROM setting WHERE key = ?1", [AUTOMATIC_OFF]));
    close.await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Made {
    id: i64,
}

pub async fn make(State(app): State<App>, Path(task): Path<Task>) -> Result<Json<Made>, Failure> {
    let id = app.tidy.make(task).await?;
    Ok(Json(Made { id }))
}

#[derive(Serialize)]
pub struct Change {
    id: i64,
    path: String,
    to: Option<String>,
    tags: Vec<TagChange>,
    /// The copy that stays.
    keeps: Option<String>,
    note: Option<String>,
    chosen: bool,
    /// It cannot be made, and so cannot be ticked.
    blocked: bool,
    state: String,
    error: Option<String>,
}

pub async fn changes(
    State(app): State<App>,
    Path(plan): Path<i64>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<Change>>, Failure> {
    let rows = app.db.read(move |c| {
        page(
            c,
            "SELECT count(*) FROM plan_change WHERE plan_id = ?1",
            // The ones that need a look come first.
            "SELECT id, path, to_path, tags, keeps, note, is_chosen, state, error, is_blocked
             FROM plan_change
             WHERE plan_id = ?1 ORDER BY state = 'skipped' DESC, id",
            &[&plan],
            query.offset(),
            |row| {
                let tags: Option<String> = row.get(3)?;
                let tags = tags.and_then(|text| serde_json::from_str(&text).ok());
                Ok(Change {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    to: row.get(2)?,
                    tags: tags.unwrap_or_default(),
                    keeps: row.get(4)?,
                    note: row.get(5)?,
                    chosen: row.get(6)?,
                    state: row.get(7)?,
                    error: row.get(8)?,
                    blocked: row.get(9)?,
                })
            },
        )
    });
    Ok(Json(rows.await?))
}

#[derive(Deserialize)]
pub struct Choice {
    chosen: bool,
    /// All of them if this is left out.
    #[serde(default)]
    changes: Vec<i64>,
}

pub async fn choose(
    State(app): State<App>,
    Path(plan): Path<i64>,
    Json(choice): Json<Choice>,
) -> Result<StatusCode, Failure> {
    let is_ready = app.db.write(move |tx| {
        let sql = "SELECT state = 'ready' FROM plan WHERE id = ?1";
        let is_ready: Option<bool> = tx.query_row(sql, [plan], |row| row.get(0)).optional()?;
        if is_ready == Some(true) {
            let marks = vec!["?"; choice.changes.len()].join(", ");
            // The changes of one folder go together, and one that cannot be
            // made is never ticked.
            let which = if choice.changes.is_empty() {
                String::new()
            } else {
                format!(
                    "AND (id IN ({marks}) OR folder_id IN
                         (SELECT folder_id FROM plan_change
                          WHERE plan_id = ? AND id IN ({marks}) AND folder_id IS NOT NULL))"
                )
            };
            let sql = format!(
                "UPDATE plan_change SET is_chosen = ? AND NOT is_blocked WHERE plan_id = ? {which}"
            );
            let mut values = vec![i64::from(choice.chosen), plan];
            if !choice.changes.is_empty() {
                values.extend(&choice.changes);
                values.push(plan);
                values.extend(&choice.changes);
            }
            tx.execute(&sql, params_from_iter(values))?;
        }
        Ok(is_ready)
    });
    answer(is_ready.await?)
}

fn answer(is_ready: Option<bool>) -> Result<StatusCode, Failure> {
    match is_ready {
        Some(true) => Ok(StatusCode::NO_CONTENT),
        Some(false) => Err(Failure::Refused("The list is not ready".into())),
        None => Err(Failure::NotFound),
    }
}

pub async fn apply(State(app): State<App>, Path(plan): Path<i64>) -> Result<StatusCode, Failure> {
    answer(Some(app.tidy.apply(plan).await?))
}

pub async fn undo(State(app): State<App>, Path(plan): Path<i64>) -> Result<StatusCode, Failure> {
    match app.tidy.undo(plan).await? {
        Some(0) => Ok(StatusCode::NO_CONTENT),
        Some(failed) => Err(Failure::Refused(format!(
            "{failed} of the files could not go back, since something changed there. The others did, and these stay in History"
        ))),
        None => Err(Failure::Refused("This cannot be undone".into())),
    }
}
