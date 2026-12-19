"""Types of the Python package `lorefile`. Every name here is experimental in 0.4.x; answer fields follow
the Rust library's levels (STABILITY.md, rule 11). The answer dataclasses are in `lorefile._answers`."""

from os import PathLike
from pathlib import Path
from typing import Any, Callable, Dict, List, Mapping, Optional, Sequence, Union

from ._answers import (
    Accepted as Accepted,
    Actor as Actor,
    Approval as Approval,
    Approvers as Approvers,
    Caller as Caller,
    Check as Check,
    CheckedInput as CheckedInput,
    Diagnostic as Diagnostic,
    Exported as Exported,
    HistoryEntry as HistoryEntry,
    Learned as Learned,
    LearnedClaim as LearnedClaim,
    Level as Level,
    MarkdownNote as MarkdownNote,
    Plan as Plan,
    PlannedFile as PlannedFile,
    Queued as Queued,
    RefusedClaim as RefusedClaim,
    Report as Report,
    Role as Role,
    RuleResult as RuleResult,
    Severity as Severity,
    SkippedRule as SkippedRule,
    Subject as Subject,
    Suggestion as Suggestion,
    SyncConflict as SyncConflict,
    SyncKeep as SyncKeep,
    SyncSide as SyncSide,
    Synced as Synced,
    TeamRow as TeamRow,
    Template as Template,
    TokenLevel as TokenLevel,
    TokenRow as TokenRow,
    Verdict as Verdict,
    Waiting as Waiting,
    WaitingArea as WaitingArea,
    WhereIs as WhereIs,
)

__version__: str
VERSION: str
"""The Lorefile version this package is: `"0.4.25"`."""
FORMAT: int
"""The file format it reads and writes."""
FEATURES: List[str]
"""The crate features this build has (`"duckdb"`, `"git-builtin"`, …)."""

JSON = Any
"""A JSON-like value: a dict, a list, a str, an int or float, a bool, or None."""
Op = Mapping[str, JSON]
"""One change, as MCP `propose_patch` takes it: `{"op": "add_term", "term": …, "means": …}`."""

class LorefileError(Exception):
    """Something Lorefile refused or could not do."""

    message: str
    """The sentence the command line and MCP say."""
    code: Optional[str]
    """`"E019"` for a newer format, the first error's code for an `InvalidError`; else None."""
    diagnostics: List[Diagnostic]
    """What an `InvalidError` found; empty otherwise."""
    dir: Optional[str]
    """The folder asked for, on a `NotFoundError`."""

class NotFoundError(LorefileError):
    """No space at this folder: it holds no ontology.yaml."""

class IoError(LorefileError):
    """A file could not be read or written."""

class NewerFormatError(LorefileError):
    """The space needs a newer Lorefile (E019)."""

class RefusedError(LorefileError):
    """The ask was wrong or not allowed: an unknown action, entity or area, an op that doesn't plan, a
    private name asked without include_private()."""

class InvalidError(LorefileError):
    """The change would leave the space with errors, so nothing was queued."""

class ConflictError(LorefileError):
    """[experimental] The space's store moved since the change was compiled on it."""

class Space:
    """A space: one folder of YAML files, read and compiled once. Never changed by a call:
    `include_private()`, `function()` and `refresh()` return another space."""

    @staticmethod
    def load(dir: Union[str, PathLike[str]]) -> Space:
        """Read and compile the space in `dir` (the folder holding ontology.yaml)."""
    @staticmethod
    def from_files(files: Dict[str, str], *, rows: Optional[Union[str, PathLike[str]]] = None) -> Space:
        """[experimental] A space from files in memory: `{"ontology.yaml": "…", "types/order.yaml": "…"}`."""
    def check(
        self,
        action: str,
        inputs: Optional[Dict[str, JSON]] = None,
        /,
        *,
        caller: Optional[str] = None,
        kinds: Optional[Dict[str, str]] = None,
        metrics: Optional[Dict[str, JSON]] = None,
        **more: JSON,
    ) -> Check:
        """May this action run with these inputs? The verdict `lorefile check` gives for the same input
        values. Give the inputs dict by position; `inputs={…}` is refused (it would be one input)."""
    def summary(self, *, area: Optional[str] = None, task: Optional[str] = None, max_words: Optional[int] = None) -> str:
        """The Markdown an agent loads into its context, as MCP `summary` answers."""
    def where_is(self, entity: str) -> WhereIs:
        """Where an entity's rows live, as `lorefile where` answers."""
    def validate(self) -> Report:
        """Every E and W code, as `lorefile validate` gives them. `.ok` is True with no error."""
    def plan(self, ops: Union[Sequence[Op], Op]) -> Plan:
        """What a change would write, compiled and checked. Writes nothing."""
    def propose(self, ops: Union[Sequence[Op], Op], *, reason: str, agent: Optional[str] = None) -> Queued:
        """Queue the change for a person to accept. Never writes the space's YAML files."""
    def proposals(self) -> List[Proposal]:
        """[experimental] The proposals waiting for a person, oldest first."""
    def accept(self, proposal: Proposal, decider: Decider) -> Accepted:
        """[experimental] Accept a proposal for a named person, through the page's save gate. Refused when
        the files it writes changed since it was listed. This space keeps its files: `refresh()` after."""
    def function(self, name: str, f: Callable[..., JSON]) -> Space:
        """The same space, with `f` as the function a guardrail reads with `app(name, …)`. `f` only works a
        value out; one that raises makes that guardrail unknown, never a pass."""
    def include_private(self) -> Space:
        """The same space, answering with its private definitions shown and tagged."""
    @property
    def includes_private(self) -> bool:
        """Whether this space answers with private definitions shown."""
    def is_stale(self) -> bool:
        """Whether a file this space was read from looks different on disk now."""
    def refresh(self) -> Space:
        """This space as its files are now."""
    def tool(self, name: str, args: Optional[Dict[str, JSON]] = None, /, **more: JSON) -> JSON:
        """[experimental] One of MCP's tools that only read (`search`, `describe`, `list`, …), as a dict, or a
        str for an answer in words (`search` with no hit says "No matches for …"). A tool that writes,
        and an `include_private` argument on a space not asked with include_private(), are refused."""
    @property
    def dir(self) -> Path:
        """The folder it was read from."""

class Proposal:
    """[experimental] A proposal waiting for a person, as `space.proposals()` lists it: the fields of
    `Waiting`, and what the person was shown, which `space.accept` checks."""

    acceptable: bool
    areas: Optional[List[WaitingArea]]
    blocked: Optional[str]
    caller: Optional[str]
    created_at: str
    definitions: Optional[int]
    detail: Any
    files: List[PlannedFile]
    id: str
    reason: str
    summary: str
    via: str
    def to_dict(self) -> Dict[str, Any]:
        """The proposal's JSON, as `Waiting.to_dict()` gives it."""

class Decider:
    """[experimental] Who decides on a proposal: a person or a team, by name, never an agent.
    `Decider.person("Sam")`, optionally `.app("support desk")`."""

    @staticmethod
    def person(name: str) -> Decider:
        """The person (or team) who decides: `Decider.person("Sam")`."""
    def app(self, name: str) -> Decider:
        """Your app's name, shown in the record: `Sam via library (assistant)`."""
