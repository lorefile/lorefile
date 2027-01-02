//! The server without the `team-tools` feature: there is no Tools page, no key and no call to another server, and every
//! place that asks gets nothing (`serve_team_tools.rs` has what each is).

use super::*;

pub(super) fn suggests_only(_who: &Caller, _ctx: &Ctx) -> bool {
    false
}

pub(super) fn log_timer(_ctx: &Arc<Ctx>, _reg: &Arc<Mutex<Registry>>) {}

pub(super) fn calls_out(_req: &Asked, _ctx: &Ctx) -> bool {
    false
}

pub(super) fn called(_req: &Asked, _reg: &Mutex<Registry>, _ctx: &Ctx, _who: &Caller, _msg: &Json) -> Option<Resp> {
    None
}

pub(super) fn add_to(_reg: &Mutex<Registry>, _ctx: &Ctx, _who: &Caller, _reply: &mut Json) {}

pub(super) fn api(_req: &Asked, _reg: &Mutex<Registry>, _ctx: &Ctx, _method: &Method, _path: &str, _body: &Json) -> Option<Resp> {
    None
}

pub(super) fn shown(_ctx: &Ctx) -> bool {
    false
}

pub(super) fn tell_page(_req: &Asked, _ctx: &Ctx, _j: &mut Json) {}

pub(super) fn not_by_a_space_owner(_reg: &Mutex<Registry>, _ctx: &Ctx, _name: &str, _space: &str, _new: Option<Role>) -> Option<String> {
    None
}

pub(super) fn told_of_a_merge(_reg: &Mutex<Registry>, _ctx: &Ctx, _card: &mut Json) {}

pub(super) fn merge_waits(_ctx: &Ctx) -> Option<String> {
    None
}

pub(super) fn listing(_ctx: &Ctx, _id: &str) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

pub(super) fn space_gone(_reg: &Mutex<Registry>, _ctx: &Ctx, _by: &str, _id: &str) -> Result<usize, String> {
    Ok(0)
}

pub(super) fn person_gone(_reg: &Mutex<Registry>, _ctx: &Ctx, _by: &str, _p: &Person) {}

pub(super) fn key_gone(_reg: &Mutex<Registry>, _ctx: &Ctx, _by: &str, _name: &str, _id: &str) {}

pub(super) fn ends_key(_req: &Asked, _ctx: &Ctx, _name: &str) -> bool {
    false
}

pub(super) fn key_id(_ctx: &Ctx, _name: &str) -> String {
    String::new()
}

pub(super) fn start_lines(_ctx: &Ctx) -> Vec<String> {
    Vec::new()
}
