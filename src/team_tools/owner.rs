//! What the server's owner does with a team's other tools: add an entry, put another key in it, switch a tool on after
//! reading it, say what it is for (production or not), and give people, groups and app keys their tools.
//!
//! Each of these is a line in the log before it is done: a log that can't be written changes nothing.

use super::access::{and, Gives, May, To};
use super::address::taken;
use super::client::{find_sign_in, typed_sign_in, Listed, Says, SignIn, KEY_MIN};
use super::keeper::{given_name, Secret, GIVEN, NOT_IN_AN_APP};
use super::outside::{host_of, Line, Wrong, CALL_SECONDS, NO_ANSWER, NO_NAME};
use super::{busy, hold_to, mark, now_secs, short, store, trouble_of, valid_name, visible, wait_a_little, Entry, Gate, How, Kept, NotLooked, Tool, Tools, Why, KEPT_MAX, MOST, REMOVED, TRIES};
use serde_json::{json, Value};

/// The status of an answer that asks the owner something first: whether the key is another than the one of the entry with the
/// other mark.
pub const ASKS: u16 = 428;

/// What went wrong with a look, in words for the owner. `how` it was signed.
fn for_owner(name: &str, how: How, w: &Wrong) -> Why {
    let words = match w {
        Wrong::KeyRefused(_) if how == How::Nothing => format!("{} wants a key, and has none.", name),
        Wrong::KeyRefused(s) => format!("{} refused the {} ({}).", name, if how == How::Client { "client ID or secret" } else { "key" }, s),
        Wrong::NoKey(why) => format!("{}: {}.", name, why.trim_end_matches('.')),
        Wrong::Slow => format!("{} didn't answer in {} seconds.", name, CALL_SECONDS),
        Wrong::Long => format!("{}'s list of tools is over 2 MB, or in too many parts, for Lorefile to read.", name),
        Wrong::Busy => format!("{} has too many calls just now. Try again in a minute.", name),
        Wrong::NeedsPerson => format!("{} wants a person to answer something, which isn't supported.", name),
        Wrong::SignInMoved(to) => format!("{} signs in at {} now. Nothing was sent.", name, to),
        Wrong::Broken(why) if why == NO_NAME || why == NO_ANSWER => format!("{} can't be used: {}. Check the address.", name, why),
        Wrong::Address(why) | Wrong::Broken(why) => format!("{} can't be used: {}.", name, why.trim_end_matches('.')),
        Wrong::Said(words) => format!("{} says: {}", name, words),
    };
    (400, words)
}

/// A key or secret as it was typed or pasted, if it can be one. `named`: it goes in a header the owner named, where a
/// word may stand before it ("Token …"). One part of it is `KEY_MIN` long at least: what is shorter couldn't be told from
/// ordinary words, to take it out of an answer.
fn typed_key(typed: &str, named: bool) -> Result<Secret, Why> {
    let t = typed.trim();
    let fine = t.len() <= 4096 && t.split(' ').any(|w| w.len() >= KEY_MIN) && t.bytes().all(|b| b.is_ascii_graphic() || (b == b' ' && named));
    if !fine {
        return Err((400, "That doesn't look like a key: at least 8 letters, digits or signs, and no spaces.".into()));
    }
    Ok(Secret::new(t.to_string()))
}

/// The key an owner typed for a door, and the header it goes in. `Bearer` before it, and `Authorization` named as its
/// header, are what Lorefile sends by itself: many services' pages write them, so both are taken as said.
fn typed_for(g: &mut Gate, typed: &str) -> Result<Secret, Why> {
    if g.how == How::Client {
        return typed_key(typed, false);
    }
    let usual = g.header.is_empty() || g.header.eq_ignore_ascii_case("authorization");
    let t = typed.trim();
    let bare = t.get(..7).filter(|w| usual && w.eq_ignore_ascii_case("bearer ")).map_or(t, |_| t[7..].trim());
    if usual && !bare.contains(' ') {
        g.header = String::new();
    }
    typed_key(bare, !g.header.is_empty())
}

/// The header a key goes in, as the owner named it. One that runs the connection itself is refused.
fn typed_header(typed: &str) -> Result<String, Why> {
    let h = typed.trim();
    let lower = h.to_ascii_lowercase();
    let runs = ["host", "cookie", "set-cookie", "connection", "upgrade", "te", "trailer", "transfer-encoding", "keep-alive", "expect", "origin", "referer", "user-agent", "via", "date", "range", "forwarded", super::outside::FROM];
    let starts = ["content-", "accept", "mcp-", "proxy-", "sec-", "x-forwarded-", "if-"];
    if h.len() > 60 || !h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err((400, "A header's name is letters, digits and dashes, like X-API-Key.".into()));
    }
    if runs.contains(&lower.as_str()) || starts.iter().any(|s| lower.starts_with(s)) {
        return Err((400, format!("The header {} runs the connection itself. A key goes in another, like X-API-Key.", h)));
    }
    Ok(h.to_string())
}

fn typed_id(typed: &str) -> Result<String, Why> {
    let id = typed.trim();
    if !(1..=400).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err((400, "Type the client ID.".into()));
    }
    Ok(id.to_string())
}

/// What the owner's form gives.
#[derive(Default, Clone)]
pub struct New {
    pub name: String,
    pub address: String,
    /// `Some`: what they picked. Nobody picks for them.
    pub production: Option<bool>,
    pub how: String,
    pub header: String,
    pub key: String,
    /// The server already has the key: the end of its name, after `LOREFILE_MCP_`.
    pub given: String,
    pub client_id: String,
    /// The sign-in the owner typed, for a server that doesn't say where.
    pub sign_in: String,
    /// The address they said yes to: where the ID and secret then go.
    pub sign_in_at: String,
    /// They ticked that this login can only read.
    pub login_reads: bool,
    /// They said that this key is another than the one of the entry with the other mark at this address.
    pub different_key: bool,
}

fn too_long(tool: &str) -> Why {
    (400, format!("{}'s description is too long to keep, so it can't be switched on.", tool))
}

impl Tools<'_> {
    /// A key the server's environment gives, named by the owner.
    fn named_key(&self, typed: &str) -> Result<Kept, Why> {
        if self.doors.typed_only {
            return Err((400, format!("{}.", NOT_IN_AN_APP)));
        }
        given_name(typed).map(Kept::Given).map_err(|w| (400, w))
    }

    /// Where the MCP at a typed address signs in with a client ID and secret, to show the owner before anything is sent:
    /// the address, when the server says it. One that doesn't: what the owner typed (`sign_in`) leads to, which may be a page
    /// that names another address again. And whether it is the server itself that says it.
    pub fn says_sign_in(&self, typed: &str, sign_in: &str) -> Result<Option<(String, bool)>, Why> {
        let at = self.doors.entry(typed).map_err(|e| (400, e))?;
        let line = Line::open(&self.doors, &at);
        Ok(match find_sign_in(&line, &at).map_err(|w| for_owner(host_of(&at), How::Client, &w))? {
            None if !sign_in.trim().is_empty() => Some((typed_here(&line, host_of(&at), &at, sign_in)?.at, false)),
            stated => stated.map(|s| (s.at, true)),
        })
    }

    /// The same for an entry that is there already, which may have moved: where it signs in now, and where it did.
    pub fn signs_in_now(&self, name: &str) -> Result<(Option<String>, String), Why> {
        let e = self.there(name)?;
        Ok((self.says_sign_in(&e.read.address, "")?.map(|(at, _)| at), e.read.sign_in.at))
    }

    /// Add an entry: its key is locked, its tools are asked for, and it is saved with every one of them off and nobody
    /// allowed anything. Nothing is saved if it can't be reached.
    pub fn add(&self, actor: &str, new: &New) -> Result<Entry, Why> {
        let name = new.name.trim().to_string();
        if !valid_name(&name) {
            return Err((400, "A name is lowercase letters, digits and dashes, 40 at most.".into()));
        }
        let at = self.doors.entry(&new.address).map_err(|e| (400, e))?;
        let production = new.production.ok_or((400, "Choose whether this is production, or not.".to_string()))?;
        let how = How::parse(&new.how).ok_or((400, "Choose how it signs in.".to_string()))?;
        if !new.login_reads {
            return Err((400, "Tick that this login can only read. Make it so at the service itself: then it refuses a change, whatever a tool says it does.".into()));
        }
        let there = self.all().map_err(store)?;
        if there.iter().any(|e| e.name == name) {
            return Err((409, format!("{} is here already. Give this one another name.", name)));
        }
        if there.len() >= MOST {
            return Err((403, format!("{} MCPs is the most. Remove one first.", MOST)));
        }
        let now = now_secs();
        let mut e = Entry { name, production, read: Gate { address: at, how, ..Default::default() }, login_reads: Some((actor.to_string(), now)), ..Default::default() };
        let line = self.line(&e.read);
        let mut typed = None;
        if how != How::Nothing {
            if how == How::Key {
                e.read.header = typed_header(&new.header)?;
            } else {
                e.read.client_id = typed_id(&new.client_id)?;
            }
            if new.given.trim().is_empty() {
                typed = Some(typed_for(&mut e.read, &new.key)?);
            }
            if how == How::Client {
                e.read.sign_in = agreed_sign_in(&line, &e.name, &e.read.address, &new.sign_in, &new.sign_in_at)?;
            }
            match &typed {
                Some(key) => self.seal(&e.name, &mut e.read, key)?,
                None => e.read.key = self.named_key(&new.given)?,
            }
            (e.read.key_at, e.read.key_by) = (now, actor.to_string());
        }
        self.not_the_same_key(&e, &there, typed.as_ref(), new.different_key)?;
        let (list, era) = self.with_client(&line, &e.name, &e.read, |c| c.list()).map_err(|w| for_owner(&e.name, how, &w))?;
        hold_to(&mut e, &list, now);
        e.read.era = era;
        self.done(actor, &format!("added {} ({}), at {}", e.name, mark(production), e.read.address), || match self.lists.save(self.ws, &e.name, Some(&e.text()), None).map_err(store)? {
            true => Ok(()),
            false => Err((409, format!("{} is here already. Give this one another name.", e.name))),
        })?;
        Ok(e)
    }

    /// An address that another entry with the other mark has already: the owner is asked whether this is a different key, and
    /// one that plainly is the same is refused, as production would then be open under the other name.
    fn not_the_same_key(&self, e: &Entry, there: &[Entry], typed: Option<&Secret>, said: bool) -> Result<(), Why> {
        let bare = |g: &Gate| g.address.trim_end_matches('/').to_string();
        for other in there.iter().filter(|o| o.name != e.name && o.broken.is_none() && o.production != e.production && bare(&o.read) == bare(&e.read)) {
            let marks = format!("{} ({}) has this address already, and this one is {}.", other.name, other.mark(), e.mark());
            let same = match (&e.read.key, &other.read.key) {
                (Kept::Nowhere, Kept::Nowhere) => return Err((409, format!("{} Neither has a key, so both are the same place: they can't have different marks.", marks))),
                (Kept::Given(a), Kept::Given(b)) => a == b,
                _ => {
                    let mine = typed.cloned().or_else(|| self.key(&e.name, &e.read).ok().map(|(_, k)| k));
                    mine.is_some() && mine == self.key(&other.name, &other.read).ok().map(|(_, k)| k) && e.read.client_id == other.read.client_id
                }
            };
            if same {
                return Err((409, format!("{} It is the very same key, so both would be the same place. Make another key there first.", marks)));
            }
            if !said {
                return Err((ASKS, format!("{} Is this a different key?", marks)));
            }
        }
        Ok(())
    }

    /// Lock a typed key for a door.
    fn seal(&self, name: &str, g: &mut Gate, key: &Secret) -> Result<(), Why> {
        let place = self.place(name, g).map_err(store)?;
        let locked = self.lock.lock(self.ws, &place.tie(), key.open()).map_err(|e| (503, format!("The key can't be locked, so it wasn't saved: {}.", e.trim_end_matches('.'))))?;
        g.key = Kept::Sealed(locked);
        Ok(())
    }

    /// Put another key in an entry's place, once its server takes it: typed, or given from outside.
    pub fn replace_key(&self, actor: &str, name: &str, new: &New) -> Result<(), Why> {
        let mut e = self.there(name)?;
        let how = e.read.how;
        if how == How::Nothing {
            return Err((400, format!("{} has no key. Remove it, and add it again with one.", name)));
        }
        if how == How::Client && !new.client_id.trim().is_empty() {
            e.read.client_id = typed_id(&new.client_id)?;
        }
        let mut typed = None;
        if new.given.trim().is_empty() {
            let key = typed_for(&mut e.read, &new.key)?;
            self.seal(name, &mut e.read, &key)?;
            typed = Some(key);
        } else {
            e.read.key = self.named_key(&new.given)?;
        }
        (e.read.key_at, e.read.key_by) = (now_secs(), actor.to_string());
        let there = self.all().map_err(store)?;
        self.not_the_same_key(&e, &there, typed.as_ref(), new.different_key)?;
        let (list, era) = self.with_client(&self.line(&e.read), name, &e.read, |c| c.list()).map_err(|w| for_owner(name, how, &w)).map_err(|(status, why)| (status, format!("{} The one from before is still in use.", why)))?;
        self.done(actor, &format!("put another key in {}{}", name, if let Kept::Given(n) = &e.read.key { format!(" ({}{})", GIVEN, n) } else { String::new() }), || self.change(name, |now| {
            // the same entry still: one of this name added again since has an address, and a key, of its own
            if now.read.address != e.read.address || now.read.how != how || now.read.sign_in.at != e.read.sign_in.at || now.production != e.production {
                return Err((409, "It changed at the same moment. Look again.".into()));
            }
            let (g, n) = (&e.read, &mut now.read);
            (n.key, n.key_at, n.key_by, n.client_id, n.header) = (g.key.clone(), g.key_at, g.key_by.clone(), g.client_id.clone(), g.header.clone());
            hold_to(now, &list, now_secs());
            now.read.era = era.clone();
            Ok(())
        }))?;
        self.memory.forget(name);
        Ok(())
    }

    /// The owner says yes to the address an entry signs in at now. Only to one the server itself states: for any other the
    /// secret has to be typed again, by adding the entry anew. The secret is locked for the new address, as it was for the old.
    pub fn agree_sign_in(&self, actor: &str, name: &str, agreed: &str) -> Result<(), Why> {
        let mut e = self.there(name)?;
        if e.read.how != How::Client {
            return Err((404, REMOVED.into()));
        }
        let line = self.line(&e.read);
        let found = agreed_sign_in(&line, name, &e.read.address, "", agreed).map_err(|(status, why)| (status, if status == 400 { format!("{} doesn't say where it signs in just now. Try again later, or remove it and add it again.", name) } else { why }))?;
        let was = e.read.key.clone();
        if let Kept::Sealed(_) = was {
            let (_, secret) = self.key(name, &e.read).map_err(|why| (502, format!("{}.", why)))?;
            e.read.sign_in = found;
            self.seal(name, &mut e.read, &secret)?;
        } else {
            // one given from outside names its sign-in there: it is checked with the call below, and with every one after
            e.read.sign_in = found;
        }
        self.done(actor, &format!("said yes to where {} signs in now: {}", name, e.read.sign_in.at), || self.change(name, |now| {
            if now.read.address != e.read.address || now.read.key != was {
                return Err((409, "It changed at the same moment. Look again.".into()));
            }
            (now.read.sign_in, now.read.key, now.read.trouble) = (e.read.sign_in.clone(), e.read.key.clone(), None);
            Ok(())
        }))?;
        self.memory.forget(name);
        self.full(&line, name).map(|_| ())
    }

    /// Look at an entry's tools again, as the owner asks.
    pub fn look_now(&self, name: &str) -> Result<(), Why> {
        let e = self.there(name)?;
        self.full(&self.line(&e.read), name).map(|_| ())
    }

    /// An entry looked at this moment, and its tools in full.
    fn full(&self, line: &Line, name: &str) -> Result<(Entry, Listed), Why> {
        let e = self.there(name)?;
        self.look(line, &e).map_err(|no| match no {
            NotLooked::Server(w) => {
                self.note(&e, trouble_of(&w).or_else(|| e.read.trouble.clone().map(|(t, _)| t)), None);
                for_owner(name, e.read.how, &w)
            }
            NotLooked::Record(why) => why,
        })
    }

    /// A tool as the server gives it this moment, in full, for the owner to read before they switch it on.
    pub fn show(&self, name: &str, tool: &str) -> Result<(Entry, Value), Why> {
        let e = self.there(name)?;
        let (e, now) = self.full(&self.line(&e.read), name)?;
        let Some(t) = now.tools.iter().find(|t| t.name == tool) else { return Err((404, format!("{} doesn't have {} any more.", name, tool))) };
        if t.long {
            return Err(too_long(tool));
        }
        let shown = json!({ "name": visible(&t.name), "words": visible(&t.words), "args": visible(&serde_json::to_string_pretty(&t.args).unwrap_or_default()), "says": t.says.word(), "print": t.print, "address": taken(&t.args).map(visible) });
        Ok((e, shown))
    }

    /// Switch a tool on: the very tool the owner read (`print`), which the server must still have as it was. `checked`: they
    /// ticked that it only reads, for one whose server doesn't say. One that changes things can't be switched on at all.
    pub fn switch_on(&self, actor: &str, name: &str, tool: &str, print: &str, checked: bool) -> Result<(), Why> {
        let e = self.there(name)?;
        let (_, now) = self.full(&self.line(&e.read), name)?;
        let Some(seen) = now.tools.iter().find(|t| t.name == tool) else { return Err((404, format!("{} doesn't have {} any more.", name, tool))) };
        if seen.print != print {
            return Err((409, format!("{} changed since you read it. Look again.", tool)));
        }
        match seen.says {
            Says::Changes => return Err((403, format!("{} changes things. This version only reads.", tool))),
            Says::Nothing if !checked => return Err((400, format!("{} doesn't say whether it only reads. Tick that you checked.", name))),
            _ => {}
        }
        if seen.long {
            return Err(too_long(tool));
        }
        self.done(actor, &format!("switched on {} at {}{}{}", visible(tool), name, if seen.address { ", which takes an address" } else { "" }, if seen.says == Says::Nothing { ", and says it only reads" } else { "" }), || self.change(name, |e| {
            let Some(t) = e.tool(tool) else { return Err((409, format!("{} changed since you read it. Look again.", tool))) };
            *t = Tool { name: seen.name.clone(), door: t.door, on: true, print: seen.print.clone(), says: seen.says, words: seen.words.clone(), args: seen.args.clone(), address: seen.address, owner_checked: seen.says == Says::Nothing, by: actor.to_string(), at: now_secs(), changed: None };
            if e.tools.iter().map(Tool::kept).sum::<usize>() > KEPT_MAX {
                return Err((400, "The tools that are on take too much room together. Switch one off first.".into()));
            }
            Ok(())
        }))
        .map(|_| ())
    }

    /// Switch a tool off, or leave one off that changed.
    pub fn switch_off(&self, actor: &str, name: &str, tool: &str) -> Result<(), Why> {
        if !self.there(name)?.tools.iter().any(|t| t.name == tool) {
            return Ok(());
        }
        self.done(actor, &format!("switched off {} at {}", visible(tool), name), || self.change(name, |e| {
            let Some(i) = e.tools.iter().position(|t| t.name == tool) else { return Ok(()) };
            let t = &mut e.tools[i];
            let (print, says, words, address) = match t.changed.take() {
                Some(c) if c.gone => {
                    e.tools.remove(i);
                    return Ok(());
                }
                Some(c) => (c.print, c.says, c.words, taken(&c.args).is_some()),
                None => (t.print.clone(), t.says, t.words.clone(), t.address),
            };
            *t = Tool { name: t.name.clone(), door: t.door, print, says, words: short(&words), address, by: actor.to_string(), at: now_secs(), ..Default::default() };
            Ok(())
        }))
        .map(|_| ())
    }

    /// Remove an entry, its locked key with it. The lines of its calls stay until their time.
    pub fn remove(&self, actor: &str, name: &str) -> Result<(), Why> {
        if !valid_name(name) {
            return Ok(());
        }
        if self.one(name).map_err(store)?.is_none() {
            return Ok(());
        }
        self.done(actor, &format!("removed {}, and its key", name), || {
            for n in 0..TRIES {
                wait_a_little(n);
                let Some(r) = self.lists.one(self.ws, name).map_err(store)? else { return Ok(()) };
                if self.lists.save(self.ws, name, None, Some(&r.version)).map_err(store)? {
                    return Ok(());
                }
            }
            Err(busy())
        })?;
        self.memory.forget(name);
        Ok(())
    }

    /// Stop an entry, or start it again.
    pub fn stop(&self, actor: &str, name: &str, stopped: bool) -> Result<(), Why> {
        self.there(name)?;
        self.done(actor, &format!("{} {}", if stopped { "stopped" } else { "started" }, name), || self.change(name, |e| {
            e.stopped = stopped;
            Ok(())
        }))
        .map(|_| ())
    }

    /// Stop every entry at once, or start them again.
    pub fn stop_all(&self, actor: &str, stopped: bool) -> Result<(), Why> {
        self.done(actor, if stopped { "stopped every tool" } else { "started the tools again" }, || self.lists.stop(self.ws, stopped).map_err(store))
    }

    /// Say that an entry is production, or isn't. Every app key loses it, as a key is for one of the two; and when it isn't
    /// production any more, everybody loses the tools that change things. The owner then gives access again, so nobody gets
    /// more because of one click. How many lines went.
    pub fn set_mark(&self, actor: &str, name: &str, production: bool, different_key: bool) -> Result<usize, Why> {
        let e = self.there(name)?;
        if e.production == production {
            return Ok(0);
        }
        let marked = Entry { production, ..e };
        self.not_the_same_key(&marked, &self.all().map_err(store)?, None, different_key)?;
        let (_, gone) = self.done(actor, &format!("marked {} as {}; no app key reaches it until it is given again", name, mark(production)), || self.change(name, |e| {
            let before = e.may.len();
            e.production = production;
            e.may.retain(|m| !matches!(m.to, To::Key(_)));
            let reads: Vec<String> = e.tools.iter().filter(|t| t.reads()).map(|t| t.name.clone()).collect();
            for m in e.may.iter_mut().filter(|_| !production) {
                m.gives = match std::mem::replace(&mut m.gives, Gives::Read) {
                    Gives::All | Gives::Read => Gives::Read,
                    Gives::Write => Gives::Only(Vec::new()),
                    Gives::Only(names) => Gives::Only(names.into_iter().filter(|n| reads.contains(n)).collect()),
                };
            }
            Ok(before - e.may.len())
        }))?;
        Ok(gone)
    }

    /// Whether somebody may be given these tools of an entry: refused with why not. `key`: for an app key, whether it is for
    /// production, which has to be the entry's own mark.
    pub fn may_be_given(&self, name: &str, to: &To, named: &str, key: Option<Option<bool>>, gives: &Gives) -> Result<(), Why> {
        fits(&self.there(name)?, to, named, key, gives)
    }

    /// Give somebody tools of an entry, in the place of what they had there. `named`: who it is, for the log. `key`: see
    /// `may_be_given`.
    pub fn give(&self, actor: &str, name: &str, to: To, named: &str, key: Option<Option<bool>>, gives: Gives) -> Result<(), Why> {
        // (not in `may_be_given`: a key that is about to be made has no id yet)
        to.check().map_err(|w| (400, w))?;
        let fits = |e: &Entry| fits(e, &to, named, key, &gives);
        fits(&self.there(name)?)?;
        let what = match &gives {
            Gives::Only(names) if names.is_empty() => "nothing".into(),
            Gives::Only(names) => and(&names.iter().map(String::as_str).collect::<Vec<_>>()),
            _ => "Read".into(),
        };
        self.done(actor, &format!("gave {}: {} on {}", named, visible(&what), name), || self.change(name, |e| {
            fits(e)?;
            let line = May { to: to.clone(), gives: gives.clone(), by: actor.to_string(), at: now_secs() };
            match e.may.iter().position(|m| m.to == to) {
                Some(i) => {
                    e.may[i] = line;
                    let mut first = true;
                    e.may.retain(|m| m.to != to || std::mem::take(&mut first));
                }
                None if e.may.len() >= LINES_MAX => return Err((403, format!("{} lines is the most. Take one away first, or use a group.", LINES_MAX))),
                None => e.may.push(line),
            }
            Ok(())
        }))
        .map(|_| ())
    }

    /// Take somebody's line away from an entry.
    pub fn take_away(&self, actor: &str, name: &str, to: &To, named: &str) -> Result<(), Why> {
        to.check().map_err(|w| (400, w))?;
        if !self.there(name)?.may.iter().any(|m| &m.to == to) {
            return Ok(());
        }
        self.done(actor, &format!("took {} off {}", named, name), || self.change(name, |e| {
            e.may.retain(|m| &m.to != to);
            Ok(())
        }))
        .map(|_| ())
    }

    /// Take every line `gone` picks out of every entry: a key that was revoked, a person who left, a space whose id another
    /// takes. How many went.
    pub fn clear(&self, actor: &str, gone: impl Fn(&To) -> bool, why: &str) -> Result<usize, Why> {
        let mut n = 0;
        for e in self.all().map_err(store)?.iter().filter(|e| e.broken.is_none() && e.may.iter().any(|m| gone(&m.to))) {
            n += self.done(actor, &format!("took {} off {}", why, e.name), || self.change(&e.name, |e| {
                let before = e.may.len();
                e.may.retain(|m| !gone(&m.to));
                Ok(before - e.may.len())
            }))?.1;
        }
        Ok(n)
    }
}

/// What `may_be_given` and every save of `give` check.
fn fits(e: &Entry, to: &To, named: &str, key: Option<Option<bool>>, gives: &Gives) -> Result<(), Why> {
    let name = &e.name;
    match (to, key) {
        (To::Key(_), Some(Some(p))) if p == e.production => {}
        (To::Key(_), Some(Some(_))) => return Err((403, format!("{} is {}, and {} is for {}: an app key reaches only what it was made for.", name, e.mark(), named, if e.production { "use outside production" } else { "production" }))),
        (To::Key(_), _) => return Err((403, format!("Say first whether {} is for production, or not.", named))),
        _ => {}
    }
    match gives {
        Gives::Read => Ok(()),
        Gives::Write | Gives::All => Err((403, format!("{} can only be read: this version changes nothing anywhere. Give Read, or pick the tools by hand.", name))),
        Gives::Only(names) => {
            for n in names {
                match e.tools.iter().find(|t| &t.name == n && (t.on || t.changed.is_some())) {
                    None => return Err((400, format!("{} isn't switched on at {}. Switch it on first.", visible(n), name))),
                    Some(t) if !t.reads() => return Err((403, format!("{} changes things. This version only reads.", visible(n)))),
                    Some(_) => {}
                }
            }
            Ok(())
        }
    }
}

/// The most lines of access in one entry.
pub const LINES_MAX: usize = 200;

/// The sign-in an owner typed.
fn typed_here(line: &Line, name: &str, mcp: &str, sign_in: &str) -> Result<SignIn, Why> {
    typed_sign_in(line, sign_in, mcp).map_err(|w| match w {
        Wrong::Address(why) => (400, format!("The sign-in address isn't right. {}", why)),
        w => for_owner(name, How::Client, &w),
    })
}

/// The sign-in at the address the owner said yes to: what the server itself states there, or, for one that says
/// nothing, what they typed (`sign_in`) leads to. Anywhere else: nothing is sent.
fn agreed_sign_in(line: &Line, name: &str, mcp: &str, sign_in: &str, agreed: &str) -> Result<SignIn, Why> {
    let found = match find_sign_in(line, mcp).map_err(|w| for_owner(name, How::Client, &w))? {
        Some(stated) => stated,
        None if sign_in.trim().is_empty() => return Err((400, format!("{} doesn't say where it signs in. Type the address.", name))),
        None => typed_here(line, name, mcp, sign_in)?,
    };
    if found.at != agreed {
        return Err((409, format!("{} signs in at {}. Say yes to that address first.", name, found.at)));
    }
    Ok(found)
}
