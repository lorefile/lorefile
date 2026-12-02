//! Websites as a source kind (#10, specs/2026-12-02-format-4-agent-features.md, Step B). A source
//! with `kind: website` keeps four settings in its open `config` map (`url`, `account`, `pages`,
//! `notes`), so no key is new: a format-4 copy that doesn't know the kind keeps them with W138.
//! This module reads them into a site, matches an address against the pages' patterns (`*` is one
//! path segment, `**` any number), drops an address's query before anything else, and says what
//! is not shaped right (W158). Lorefile never opens, reads or signs in to a site.
