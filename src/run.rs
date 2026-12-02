//! `learn_run` (#11, specs/2026-12-02-format-4-agent-features.md, Step C): an agent's short step
//! log and its claims in, a list of `propose_patch` ops (each with its `decided:` pointing at the
//! step that showed it) and a list of refusals out. It checks the steps and claims and writes
//! nothing; the MCP tool queues the ops as one proposal a person accepts.
