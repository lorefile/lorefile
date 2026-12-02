//! A summary that fits a word budget and a task (#12, specs/2026-12-02-format-4-agent-features.md,
//! Step A). From a compiled space and three options (an area, a task, a number of words) to text:
//! the task's words matched word by word against names, also-called words, tags and descriptions,
//! one hop out from each hit, then filled tier by tier until the budget is spent. Nothing here
//! reads or writes a file, and no option adds file content: it is format 4 throughout.
