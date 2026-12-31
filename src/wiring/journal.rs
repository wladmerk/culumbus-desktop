//! Journal, conflicts, and saved copies callback wiring and worker helpers.
use crate::api::Api;
use crate::model::apply::Request;
use crate::model::log::{parse_events, Page};
use crate::pages::journal::{JournalState, LogMode};
use crate::{ConflictRow, CopyRow, EventRow, MainWindow};
use serde_json::{json, Value};
use slint::{ComponentHandle, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// Result of a journal load: (account, generation, mode, page or error text).
pub(crate) type LogLoaded = (i64, u64, LogMode, Result<Page, String>);

/// Messages from conflict workers to the UI thread.
pub(crate) enum ConfMsg { Conflicts(Result<Value, String>), Note(String) }

pub(crate) fn refresh_journal(ui: &MainWindow, st: &JournalState, model: &VecModel<EventRow>, cm: &VecModel<ConflictRow>, pm: &VecModel<CopyRow>) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    model.set_vec(st.rows(now).into_iter().map(|r| EventRow { text: r.text.into(), detail: r.detail.into(), who: r.who.into(), ago: r.ago.into(), level: r.level, guard: r.guard, link: r.link.into(), account: r.account }).collect::<Vec<_>>());
    cm.set_vec(st.conflict_rows().into_iter().map(|c| ConflictRow { path: c.path.into(), info: c.info.into() }).collect::<Vec<_>>());
    pm.set_vec(st.copy_rows(now).into_iter().map(|c| CopyRow { key: c.key.into(), when: c.when.into(), path: c.path.into(), side: c.side.into(), size: c.size.into(), restorable: c.restorable }).collect::<Vec<_>>());
    ui.set_journal_conflict_note(st.conflict_note.clone().into());
    ui.set_journal_notice(st.notice.clone().into());
    ui.set_journal_problems(st.problems_only);
    ui.set_journal_has_more(st.has_more());
    ui.set_journal_more_busy(st.loading_more);
    ui.set_journal_has_new(st.has_new);
}

/// Loads one journal page in a worker thread; `mode` says how the reply is applied.
pub(crate) fn spawn_log(api: &Arc<Api>, tx: &Sender<LogLoaded>, account: i64, gen: u64, query: String, mode: LogMode) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let res = api.get(&query).map(|v| parse_events(&v));
        let _ = tx.send((account, gen, mode, res));
    });
}

/// Loads conflicts and saved copies in a worker thread.
pub(crate) fn spawn_conflicts(api: &Arc<Api>, tx: &Sender<ConfMsg>) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let _ = tx.send(ConfMsg::Conflicts(api.get(JournalState::conflicts_query())));
    });
}

/// Posts a conflict action, then reloads conflicts and the journal; `ok_note` is shown on success.
fn spawn_conflict_post(api: &Arc<Api>, ctx: &Sender<ConfMsg>, jtx: &Sender<LogLoaded>, account: i64, gen: u64, req: Request, ok_note: Option<&'static str>, log_q: String) {
    let (api, ctx, jtx) = (api.clone(), ctx.clone(), jtx.clone());
    std::thread::spawn(move || {
        if let Err(e) = api.post_json(&req.path, &req.body) {
            let _ = ctx.send(ConfMsg::Note(e));
            return;
        }
        let _ = ctx.send(ConfMsg::Conflicts(api.get(JournalState::conflicts_query())));
        if let Some(n) = ok_note { let _ = ctx.send(ConfMsg::Note(n.into())); }
        let res = api.get(&log_q).map(|v| parse_events(&v));
        let _ = jtx.send((account, gen, LogMode::Replace, res));
    });
}

/// Connects journal, conflict resolution, and saved copy restoration callbacks on the main window.
pub(crate) fn connect(
    ui: &MainWindow,
    api: &Arc<Api>,
    journal: &Rc<RefCell<JournalState>>,
    journal_model: &Rc<VecModel<EventRow>>,
    conflicts_model: &Rc<VecModel<ConflictRow>>,
    copies_model: &Rc<VecModel<CopyRow>>,
    jtx: &Sender<LogLoaded>,
    ctx: &Sender<ConfMsg>,
) {
    {
        let (api, ui_w, journal, jm, jtx) = (api.clone(), ui.as_weak(), journal.clone(), journal_model.clone(), jtx.clone());
        let (cm, pm) = (conflicts_model.clone(), copies_model.clone());
        ui.on_journal_toggle_problems(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let q = journal.borrow_mut().toggle_problems();
            refresh_journal(&ui, &journal.borrow(), &jm, &cm, &pm);
            spawn_log(&api, &jtx, journal.borrow().account, journal.borrow().gen, q, LogMode::Replace);
        });
    }
    {
        let (api, ui_w, journal, jtx) = (api.clone(), ui.as_weak(), journal.clone(), jtx.clone());
        ui.on_journal_more(move || {
            let (q, acc, gen) = { let mut st = journal.borrow_mut(); (st.begin_more(), st.account, st.gen) };
            let Some(q) = q else { return };
            if let Some(ui) = ui_w.upgrade() { ui.set_journal_more_busy(true); }
            spawn_log(&api, &jtx, acc, gen, q, LogMode::Append);
        });
    }
    {
        let (api, journal, jtx) = (api.clone(), journal.clone(), jtx.clone());
        ui.on_journal_refresh(move || {
            let (acc, gen, q) = { let st = journal.borrow(); (st.account, st.gen, st.log_query(None)) };
            spawn_log(&api, &jtx, acc, gen, q, LogMode::Replace);
        });
    }
    {
        let (api, journal, jtx) = (api.clone(), journal.clone(), jtx.clone());
        ui.on_journal_clear(move || {
            let (account, gen, q) = { let mut st = journal.borrow_mut(); st.invalidate(); (st.account, st.gen, st.log_query(None)) };
            let (api, jtx) = (api.clone(), jtx.clone());
            std::thread::spawn(move || {
                // clear everything, then reload the first page in the same thread
                let res = api.post_json("/api/log/clear", &json!({})).and_then(|_| api.get(&q)).map(|v| parse_events(&v));
                let _ = jtx.send((account, gen, LogMode::Replace, res));
            });
        });
    }
    {
        let (api, ui_w, journal, jm, jtx, ctx) = (api.clone(), ui.as_weak(), journal.clone(), journal_model.clone(), jtx.clone(), ctx.clone());
        let (cm, pm) = (conflicts_model.clone(), copies_model.clone());
        ui.on_journal_resolve(move |path, choice| {
            let Some(ui) = ui_w.upgrade() else { return };
            let req = journal.borrow().resolve_request(&path, &choice);
            match req {
                Err(e) => { journal.borrow_mut().set_note(&e); refresh_journal(&ui, &journal.borrow(), &jm, &cm, &pm); }
                Ok(req) => { let (acc, gen, q) = { let st = journal.borrow(); (st.account, st.gen, st.log_query(None)) }; spawn_conflict_post(&api, &ctx, &jtx, acc, gen, req, None, q); }
            }
        });
    }
    {
        let (api, journal, jtx, ctx) = (api.clone(), journal.clone(), jtx.clone(), ctx.clone());
        ui.on_journal_clear_copies(move || {
            let req = JournalState::clear_copies_request();
            let (acc, gen, q) = { let st = journal.borrow(); (st.account, st.gen, st.log_query(None)) };
            spawn_conflict_post(&api, &ctx, &jtx, acc, gen, req, Some("Копии убраны в корзину"), q);
        });
    }
    {
        let (api, ui_w, journal, jm, jtx, ctx) = (api.clone(), ui.as_weak(), journal.clone(), journal_model.clone(), jtx.clone(), ctx.clone());
        let (cm, pm) = (conflicts_model.clone(), copies_model.clone());
        ui.on_journal_restore(move |key| {
            let Some(ui) = ui_w.upgrade() else { return };
            let req = journal.borrow().restore_request(&key);
            match req {
                Err(e) => { journal.borrow_mut().set_note(&e); refresh_journal(&ui, &journal.borrow(), &jm, &cm, &pm); }
                Ok(req) => { let (acc, gen, q) = { let st = journal.borrow(); (st.account, st.gen, st.log_query(None)) }; spawn_conflict_post(&api, &ctx, &jtx, acc, gen, req, Some("Копия восстановлена"), q); }
            }
        });
    }
}
