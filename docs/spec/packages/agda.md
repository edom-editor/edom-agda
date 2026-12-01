# The agda package

The package `agda` (`packages/agda`) is Agda's front end: what agda2-mode does, over one
`agda --interaction-json` process: loading, goals, give/refine/case split, type and context
queries, highlighting, go to definition, the information window, and the Agda input method
(`docs/design/decisions/agda.md`, AGDA-0001 to AGDA-0024; decisions 0128, 0152).

## 1. Scope

In scope: which buffers are Agda's; the commands and keys; the process and the protocol
lines sent and replies handled; goals; highlighting and its faces; the information buffer and
its window; the input method's table.

Not in scope: the input method's typing, trie and cache (the core's input methods,
decision 0152); the TeX method it inherits (the core's); `M-,` (the core's `xref-go-back`).

## 2. Terms

- **Agda file**: a path whose name ends (ASCII case-insensitively) in `.agda` or `.lagda`
  with any further extension (`.lagda.md`, `.lagda.tex`, `.lagda.typ`, `.lagda.org`,
  `.lagda.forester`, `.lagda.tree`), not `.agdai`.
- **Agda buffer**: a buffer visiting an Agda file, attached by this package.
- **Code region** of a file, by kind: plain (all); LaTeX (`.lagda`, `.lagda.tex`: between
  `\begin{code}` and `\end{code}`); fenced (`.lagda.md`, `.lagda.typ`: between lines starting
  with three backquotes); Org (`#+begin_src agda2` … `#+end_src`); Forester (`\agda{...}`).
- **Hole**: `{! ... !}`, or a `?` standing alone, in a code region and not in a comment or
  string, in text order. The `n`th hole is the `n`th interaction point of Agda's reply.
- **Goal**: a hole after a load: a range of owner `agda-goal`, face `agda-goal`, its number
  after it.
- **Pn**: Agda's position: character offset from the start of the file **from 1**, line
  from 1, column from 1. Buffer positions are 0-based characters.
- **Session**: the one running Agda process, its reply inbox, and the command running and
  those queued.

## 3. Interface

Manifest: `agda`, **off by default** (decision 0128), programs `agda`; no paths or
dependencies. Two settings: `agda-program-name` (kind `Program`, default `"agda"`): the
program Agda is run with, as agda2-mode's `agda2-program-name` (AGDA-0020); and
`agda-information-window-fit` (kind `Bool`, default `t`, set as
`spec/packages/api.md#R44` says): whether the information window is fitted to what it shows (R59, AGDA-0024), as
agda2-mode fits it with `fit-window-to-buffer`; `(setopt agda-information-window-fit nil)`
leaves it the size it was made, or the owner's.

Layers: `agda` (precedence 150: above `global` and per-buffer layers, below evil's states,
so its keys work in every state; alias `agda2-mode-map`) and `agda/normal` (evil's normal
state + 10, for `g d`), each on only in Agda buffers.

| Command | Effect | Keys (`agda`) |
|---|---|---|
| `agda2-load` | `external` | `C-c C-l`, `C-c C-x C-l` |
| `agda2-next-goal` / `agda2-previous-goal` | `local` | `C-c C-f` / `C-c C-b` |
| `agda2-give` | `external` | `C-c C-SPC` |
| `agda2-elaborate-give` | `external` | `C-c C-m`, `C-c RET` |
| `agda2-refine` | `external` | `C-c C-r` |
| `agda2-mimer-maybe-all` | `external` | `C-c C-a` |
| `agda2-make-case` | `external` | `C-c C-c` |
| `agda2-goal-type` | `external` | `C-c C-t` |
| `agda2-show-context` | `external` | `C-c C-e` |
| `agda2-goal-and-context` | `external` | `C-c C-,` |
| `agda2-goal-and-context-and-inferred` | `external` | `C-c C-.` |
| `agda2-goal-and-context-and-checked` | `external` | `C-c C-;` |
| `agda2-helper-function-type` | `external` | `C-c C-h` |
| `agda2-infer-type-maybe-toplevel` | `external` | `C-c C-d` |
| `agda2-compute-normalised-maybe-toplevel` | `external` | `C-c C-n` |
| `agda2-why-in-scope-maybe-toplevel` | `external` | `C-c C-w` |
| `agda2-module-contents-maybe-toplevel` | `external` | `C-c C-o` |
| `agda2-search-about-toplevel` | `external` | `C-c C-z` |
| `agda2-solve-maybe-all` | `external` | `C-c C-s` |
| `agda2-show-constraints` | `external` | `C-c C-=` |
| `agda2-show-goals` | `external` | `C-c C-?` |
| `agda2-display-implicit-arguments` | `external` | `C-c C-x C-h` |
| `agda2-display-irrelevant-arguments` | `external` | `C-c C-x C-i` |
| `agda2-display-program-version` | `external` | none |
| `agda2-abort` | `external` | `C-c C-x C-a` |
| `agda2-quit` | `external` | `C-c C-x C-q` |
| `agda2-restart` | `external` | `C-c C-x C-r` |
| `agda2-remove-annotations` | `local` | `C-c C-x C-d` |
| `agda2-goto-definition-keyboard` | `external` | `M-.` (`agda`); `g d` (`agda/normal`) |
| `agda2-display-information-buffer` | `local` | none |

Major mode `agda2-info-mode` (parent `special-mode`, name `AgdaInfo`) for
`*Agda information*`.

Faces: `agda-goal`; one `agda-ASPECT` per text aspect (`keyword`, `comment`, `markup`,
`string`, `number`, `symbol`, `primitivetype`, `bound`, `generalizable`,
`inductiveconstructor`, `coinductiveconstructor`, `datatype`, `field`, `function`, `module`,
`postulate`, `pragma`, `primitive`, `macro`, `record`, `dotted`, `operator`), inheriting a
syntax face (e.g. `keyword`→`keyword`, `datatype`→`type`, `function`→`function`); and one per
background aspect (`error`, `errorwarning`, `unsolvedmeta`, `unsolvedconstraint`,
`terminationproblem`, `deadcode`, `shadowingintelescope`, `coverageproblem`,
`positivityproblem`, `incompletepattern`, `catchallclause`, `confluenceproblem`, ...), a
background tint.

Input method `Agda` (indicator `∏`), inheriting `TeX`.

Events used: `AutoMode` (attach Agda buffers), `BackgroundPoll`, `KillBuffer`. Service
provided: `BufferJob` (the checking progress).

Rust: trait `Agda` (`agda_running`, `agda_busy`, `agda_progress`,
`agda_checked`, `agda_info_buffer`, `agda_goals`, `agda_goal_at`, `is_agda_buffer`,
`agda_load`, ...), `AGDA_ERROR = "agda-error"`, `AGDA_INFO_BUFFER`, `PACKAGE`.

Functions of the registry (edom decision 0184), the package's own as agda2-mode has none
for this: `edom-agda-goals`, `edom-agda-goal-at-point` (R63, R64).

### agda2-mode's options and hooks

The audit of step 11 of edom's package model (2026-11-30): each user option and hook of
Agda's Emacs mode (`agda2-mode`, with `agda2-highlight` and `agda-input`, as their
docstrings describe them), and what this package does about it. **Provided** names edom's
equivalent (an upstream name the manifest maps is an alias of it, edom design §8.7);
**hard-coded** says what the package does instead, on purpose; **out** says why there is
nothing.

| Option or hook | Status | What edom does, or why not |
|---|---|---|
| `agda2-program-name` | provided | `edom-agda-program-name` (R24), mapped in the manifest |
| `agda2-program-args` | hard-coded | Agda is run with `--interaction-json` only; other arguments belong in a program `edom-agda-program-name` names (R61, R62) |
| `agda2-backend` | out | there is no compile command (`agda2-compile`) |
| `agda2-information-window-max-height` | hard-coded | at most 35% of the frame (R59); `edom-agda-information-window-fit` turns the fitting off, which agda2-mode has no option for |
| `agda2-fontset-name` | out | fonts are the frame's; no fontset per mode |
| `agda2-highlight-level` | hard-coded | `NonInteractive` for commands that highlight, else `None` (R6): highlighting comes when a command is done |
| `agda2-highlight-face-groups` | hard-coded | each aspect's face inherits one of edom's syntax faces (section 3), as the `default-faces` group would |
| `agda2-highlight-*-face` | provided | faces, not options: `agda-ASPECT` (section 3), set as any face is; the upstream face names are not aliases |
| `agda-input-tweak-all`, `agda-input-inherit`, `agda-input-translations` | hard-coded | read from the installed Agda's `agda-input.el` (R21), inheriting the TeX method |
| `agda-input-user-translations` | out | no translations of the owner's own for the method yet |
| `agda2-mode-abbrevs-use-defaults` | out | no abbreviations |
| `agda2-mode-hook` | out | there is no `agda2-mode` major mode: an Agda file keeps its own mode and gets the package's layers and input method by its name (R1, R2) |

Totals: 2 provided, 5 hard-coded, 5 out (rows; the functions of R63 and R64 besides).

## 4. Behaviour

### Buffers

- **R1.** A buffer MUST be attached when its file is an Agda file (on `AutoMode`, and on
  enabling for buffers already open): both layers on in it, and it is an Agda buffer.
  The layers MUST NOT apply in any other buffer, so `C-c` stays free there.
- **R2.** A literate file MUST keep its own major mode's highlighting (Markdown for
  `.lagda.md`) under Agda's, with the Agda keys.

### The process

- **R3.** The first command that needs Agda MUST start the program with
  `--interaction-json` appended, in the file's directory, marked as running code from it,
  through the choke point as principal `agda`, with a reader thread (`edom-agda`). Not
  found: `agda-error` `Cannot run Agda: PROGRAM is not on PATH`; other failures:
  `Cannot run Agda: MESSAGE`; no thread: `Cannot start a thread to read Agda's replies`.
- **R4.** Before sending, the file's directory MUST be trusted: if not, the owner is asked
  once (reason `Agda would check its files, which runs their macros`) and the command fails
  with the core's untrusted error for `Agda`.
- **R5.** A command that saves (load, case split, ...) MUST save a modified buffer first.
- **R6.** Each command MUST be one line `IOTCM "FILE" LEVEL Direct (COMMAND)\n`, FILE quoted
  as agda2-mode quotes strings, LEVEL `NonInteractive` when highlighting is wanted, else
  `None`.
- **R7.** One command MUST run at a time. While one runs, another MUST fail with
  `agda-error` `Agda has not finished the last command (agda2-abort stops it, agda2-restart starts Agda again)`;
  a command the package queues itself (the load after a case split) waits. Agda's prompt in
  its output ends the running command.
- **R8.** Output MUST be split into prompts and JSON lines wherever it is cut; each line is a
  reply. Replies handled: `HighlightingInfo`, `ClearHighlighting`, `Status` (checked or not),
  `RunningInfo`, `ClearRunningInfo`, `DisplayInfo`, `InteractionPoints`, `GiveAction`,
  `MakeCase`, `SolveAll`, `JumpToError`, `DoneAborting`, `DoneExiting`; others ignored.
- **R9.** The prefix argument MUST choose the normalisation: none `Simplified`, `C-u`
  `Instantiated`, `C-u C-u` `Normalised`, more `HeadNormal`; for commands that default to
  `AsIs`, none is `AsIs`. `compute` with `C-u` is `IgnoreAbstract`.
- **R10.** `agda2-abort` MUST send `Cmd_abort`; `DoneAborting` clears the queue and says
  `Aborted`. `agda2-quit` stops the process and removes the annotations; `agda2-restart`
  stops it and leaves the annotations, and the next command starts it again (R48). A
  process that exits ends the session.

### Goals

- **R11.** After a load, the holes MUST be found in the text (R-terms), each `?` replaced by
  `{!!}`, and each becomes a goal range numbered by `InteractionPoints`; ranges move with
  edits. After a case split, the goals are numbered by the load that follows it.
- **R12.** `agda2-next-goal` / `-previous-goal` MUST move to the next / previous goal's
  inside.
- **R13.** A goal command (`agda2-give`, `-refine`, `-make-case`, the goal queries) MUST run on
  the goal at point, sending its number, its range (`Pn`) and its content; with an empty goal
  where an expression is wanted, the expression is read in the minibuffer (`Expression for
  the goal`, `Variables to split on (empty: split the result)`, ...). `GiveAction` replaces
  the goal with the given text (or keeps the braces' content); `MakeCase` replaces the
  clause's lines (or the extended lambda's) with the new clauses and loads again;
  `SolveAll` fills each solved goal.
- **R14.** A `...-maybe-toplevel` command outside a goal MUST read its input and run the
  top-level form of the command in the top-level module's scope.

### Highlighting

- **R15.** A `HighlightingInfo` item's range `[from, to]` (1-based character offsets) MUST
  become the 0-based range `from-1 .. to-1`; empty items and items starting past the text are
  skipped. An item MUST get a range of owner `agda` with the face `agda-A` of the first text
  aspect A of the list order above that it has, and its definition site (file and position)
  as the range's value; and one range per background aspect it has. An item with neither a
  face nor a site gets no text range.
- **R16.** Highlighting MUST be dropped when the buffer changed after the command was sent.
  `ClearHighlighting` clears the owner's ranges.
- **R17.** `agda2-goto-definition-keyboard` MUST jump to the definition site of the name at
  point (1-based position, made 0-based), remembering the jump for `M-,`. With a prefix
  argument it loads the file first when no site is known at point, and jumps when the load
  is done, from where it was pressed (pressed again meanwhile: from there, saying `Still
  loading the file to find the definition…`). Without one it never loads (R27; AGDA-0018
  supersedes AGDA-0014's load-first for that case). It MUST work with the `lsp` package
  disabled. Since with a prefix argument it runs Agda, its effect class is `external`, as
  `lsp-find-definition`'s is; `agda2-display-information-buffer` makes a buffer and splits
  a window, so it is `local` (AGDA-0021).

- **R60.** Opening an Agda file (`find-file-hook`) MUST send `Cmd_load_highlighting_info
  FILE` (with highlighting, not saving), starting Agda if it is not running, as
  agda2-mode's `agda2-highlight-reload` does, when the buffer is unmodified, the file is
  local, its directory is trusted (never asked: an untrusted one starts nothing) and Agda
  has written an interface for it: `X.agdai` beside it, or `_build/VERSION/agda/PATH/X.agdai`
  under the nearest directory up with a `_build`, `PATH` the file's directory from there.
  A file never checked starts no Agda. Agda answers from a current interface with its
  highlighting and definition sites, which R15 and R27 then use.

### The information buffer

- **R18.** `DisplayInfo` and `RunningInfo` MUST write `*Agda information*` with a title
  (`*All Goals*`, `*Error*`, `*Current Goal*`, `*Inferred Type*`, `*Normal Form*`,
  `*Context*`, `*Constraints*`, `*Helper function*`, `*Type-checking*`, ...) and text as the
  Emacs mode writes them.
- **R19.** It MUST be shown in a window made 80 columns wide (at most half the window it
  splits) to the right of the file's window, reused while it shows, and then fitted (R59).
- **R20.** It MUST belong to the workspace the command was run in: the current workspace
  when its window showed the Agda file and ran the command, else the file's own workspace.
  The command is the one running, or, when none is, the one sent last (R58). It MUST be
  shown beside the window that ran the command while that window still shows the file,
  else beside a window of the file in that workspace, else in no window; a window of
  another workspace or frame MUST NOT be split, even one showing the file on screen (a
  guest of a frame made from the file's workspace). When a command is run in another
  workspace, the old buffer's windows MUST be deleted and the buffer removed, and a new
  one made in the new workspace; there is never more than one. A load in a hidden
  workspace MUST leave the visible one's windows alone.

### The input method

- **R21.** The `Agda` method's table MUST be read from the installed Agda's `agda-input.el`
  (found with `agda --emacs-mode locate`, or `agda`'s as R61 says, at most 4 MiB, the program stopped after 30 s as
  every program an input method's table is read from is), as data only:
  `agda-input-translations` and `agda-input-user-translations` (backquoted pairs, values as
  strings, lists, vectors or `(agda-input-to-string-list "...")`), and `agda-input-tweak-all`
  and `agda-input-inherit` built from the `agda-input-compose`, `-or`, `-prepend`,
  `-nonempty`, `-prefix`, `-suffix`, `-drop`, `-drop-beginning`, `-drop-end`, `-drop-prefix`,
  `-drop-suffix` combinators; entries not understood are skipped. The TeX method's
  translations are inherited.
- **R22.** In Agda buffers the method MUST be on in insert state, and a translation is one
  undo step; elsewhere it is opt-in (`set-input-method`).

### Lifecycle

- **R23.** Disabling MUST quit Agda, remove every Agda buffer's annotations and turn its layers
  off; the faces and the input method go with the package.

### Settled cases

- **R24.** Agda MUST be started as the setting `agda-program-name` (blank: `agda`), with
  `--interaction-json` after it; the
  input method's table is read from the same program, or `agda` (R61). The package's principal MAY run what
  the owner names there (`spec/packages/api.md#R27`). A changed setting applies when Agda
  next starts (`agda2-restart`).
- **R25.** A `ClearHighlighting` that comes after the buffer changed since its command was
  sent MUST be dropped as highlighting is (R16): the ranges already there move with the
  edits, so they stay over the text they were for.
- **R26.** The information buffer MUST follow AGDA-0017 (R20), not AGDA-0016, which it
  supersedes, and AGDA-0023 (R58): switching workspace while Agda works never takes it
  along.

### Before a load (AGDA-0018, AGDA-0019)

- **R27.** `g d` / `M-.` without a prefix argument MUST use Agda's definition site at point
  only when it can be believed: Agda's highlighting is of the buffer's content as it is now
  (its `content_state` when the highlighting came, kept across the front end's own `?` to
  `{!!}`), or the site's file is not this buffer's file (paths normalised). Otherwise it MUST
  answer from the scan (R28 to R37) and MUST NOT send anything to Agda or start it. From the
  scan: one definition, jump to it (line and UTF-16 column made a character position) and
  remember the jump for `M-,`; several, `pick_places` with the prompt `Definitions of NAME: `
  rooted at the project of the file's directory (else the directory); none, fail with
  `agda-error` `No definition of NAME found without loading; C-c C-l loads the file, and
  then g d asks Agda`; no name at point, `agda-error` `No name at point`.
- **R28.** The words looked up MUST be, best first: the name token holding point, else the
  one ending at point (leading `.`s dropped); with point on the qualifier of `A.B.x`, the
  qualifier up to the part holding point first, then the whole word. The first word with any
  definition is the one reported.
- **R29.** When the buffer's scope (R30) is of its content as it is, `g d` MUST answer within
  the command. Otherwise it MUST start a scan of its own with a progress reporter `Finding
  WORD` (`C-g` cancels it), cancelling and ending any earlier `g d` still waiting; when that
  scan ends it MUST jump only if the buffer is still the main buffer, point has not moved
  and the reporter was not cancelled, else do nothing. The scope is kept for the buffer only
  if its content did not change meanwhile.
- **R30.** Colour scans: at most one MUST run at a time; on each `BackgroundPoll` the buffer
  due is one whose content differs from the content last scanned for, the main buffer
  first. A buffer's first scan starts at once; later ones wait 150 ms and give up, reading
  nothing, if the content changed meanwhile (asked again after the next 150 ms of quiet). A
  result MUST be applied only when the buffer's content is still the one scanned; then only
  the `agda-syntax` ranges that differ are removed and added, or, when more than 64 would be
  removed, all are removed and the new ones added. The faces are AGDA-0019's
  (`agda-datatype`, `agda-record`, `agda-inductiveconstructor`, `agda-field`,
  `agda-function`, `agda-postulate`, `agda-primitive`, `agda-module`,
  `agda-generalizable`, `agda-macro`; `agda-goal` for holes); names bound in brackets, and a
  generalisable variable's name on a line with `=`, get none.
- **R31.** The first `HighlightingInfo` with any text aspect MUST remove the `agda-syntax`
  ranges, and none MUST be added while Agda's highlighting is in the buffer (stale too).
  Agda's highlighting cleared (an applied `ClearHighlighting`, `agda2-remove-annotations`,
  `agda2-quit`) MUST bring them back with the next scan. Scans go on for `g d`.
- **R32.** The roots modules are looked for under MUST be, in order: the file's own root (the
  directory its module name says), the `include` directories of the nearest `.agda-lib`
  upwards (the first by name in a directory) and, transitively, of the libraries its
  `depend` names (each library file read once; `name-1.2` answers `depend: name`) among
  those listed in `$AGDA_DIR/libraries` and `libraries-*` (`$AGDA_DIR` blank or unset:
  `~/.agda`), then Agda's own library: `lib/prim` of the data directory that
  `agda-program-name --print-agda-data-dir` prints, or `agda` (R61) (asked once, off the editor's thread, 10
  s at most; a nix Agda's is in the store), then `$AGDA_DIR/share/VERSION/lib/prim`, newest
  version first; with none, the
  file's directory. Module `A.B` is `A/B` with the first ending (`.agda`, `.lagda`,
  `.lagda.md`, ...) that exists, under the first root that has one. A file's scan is reused
  while its modification time and length are unchanged; roots and module locations for 20
  seconds.
- **R33.** An opened import's `public` re-exports MUST be followed at most 3 modules down,
  each file at most once on a chain; a qualified name through module aliases at most 4
  aliases deep. Past these nothing more is found.
- **R34.** Every file the scan reads MUST be read through the broker's file access, at most
  8 MiB (a larger one is as if absent), decoded as UTF-8 lossily with `\r\n` read as `\n`.
  A directory is listed to at most 10,000 entries when looking for `.agda-lib`, 1,000 in
  `$AGDA_DIR` and 100 in its `share`; entries past these are not seen.
- **R35.** A buffer whose text is over 8 MiB MUST NOT be scanned: it gets no `agda-syntax`
  ranges, and its `g d` without a believable site from Agda fails with R27's message for
  none.
- **R36.** A scan that cannot start its thread, or whose thread ends without a result, MUST
  NOT stop later scans: a later poll may start another (at most one attempt a poll), and a
  `g d` waiting for it MUST end its reporter and say `Cannot find NAME without loading: the
  scan failed`.
- **R37.** The scan MUST run no program (not Agda, nothing of the project's) and MAY run in
  an untrusted directory; it reads only the buffer's text, the `.agda-lib` files of its
  ancestors, `$AGDA_DIR`'s library lists and the library files they name, and files with an
  Agda ending under the roots. A module name MUST resolve only to a path relative to a root:
  a name with a part that is empty, `.` or `..`, or that contains `/` or NUL, is not found.

### The session, settled

- **R38.** Every command MUST check the trust of its own file's directory (R4) before it
  saves or sends anything, also when Agda already runs for a file elsewhere; declined,
  nothing is saved or sent and the session is unchanged.
- **R39.** When Agda's process ends, the session MUST be dropped with the command running
  and those queued, saying `Agda ended with status N` or `Agda ended by a signal`, then
  `: TAIL` when it wrote to standard error, TAIL its last 3 lines joined by spaces, of the
  last 16 KiB kept (cut at a character boundary). Goals and highlighting stay. A command
  that cannot be written to Agda drops the session and fails with the write's message. The
  next command starts a new process.
- **R40.** `agda2-quit`, `agda2-restart`, `DoneAborting` and the process's end MUST drop a
  pending `C-u g d` (R17), so no later load jumps for it.
- **R41.** A line of Agda's output MUST be at most 256 MiB: past that, the line is dropped up
  to its next line break, it ends no command, and the message is `Agda printed a line over
  256 MiB; it was dropped`. A line that is not JSON, or of an unknown `kind`, is ignored
  (R8). A missing or mistyped field takes its default (0, empty, false); no reply stops the
  reader.
- **R42.** `HighlightingInfo`, `ClearHighlighting`, `InteractionPoints`, `GiveAction`,
  `MakeCase` and `SolveAll` MUST apply only to the buffer of the command running, and MUST
  be dropped when none runs or its buffer is gone; `InteractionPoints` while a case split's
  command runs is dropped (R11). `JumpToError` MUST only move point (to position − 1, at
  least 0) in a buffer already visiting the file it names; it opens nothing.
- **R43.** Highlighting MUST also be dropped once the running command's own reply has
  changed the text (a `GiveAction` or `MakeCase` applied). An item's range is clamped to the
  end of the text.
- **R44.** A reply that edits a goal (`GiveAction`, `SolveAll`, `MakeCase`) MUST apply only
  while the goal's range still holds `{!` ... `!}` (at least 4 characters, starting `{!` and
  ending `!}`); otherwise it is dropped. Each `GiveAction` and each `MakeCase` is one
  transaction (source `native`); `MakeCase` keeps point, clamped to the new text; `SolveAll`
  fills each solved goal in a transaction of its own and queues one `Cmd_give WithoutForce`
  for it.
- **R45.** The normalisation of R9 MUST be exactly: for commands not `AsIs` by default, no
  prefix `Simplified`, 4 `Instantiated`, 16 `Normalised`, any other `HeadNormal`; for those
  `AsIs` by default, none `AsIs`, 4 `Simplified`, 16 `Normalised`, any other `HeadNormal`;
  for `compute`, none `DefaultCompute`, 4 `IgnoreAbstract`, 16 `UseShowInstance`, any other
  `HeadCompute`.
- **R46.** `RunningInfo` appended to `*Type-checking*` MUST keep at most its last 10,000
  lines, dropping the oldest; `ClearRunningInfo` leaves only the title.
- **R47.** `agda2-abort` MUST fail with `agda-error` `Agda is not running` without a session
  and `Agda is not busy` when no command runs; otherwise it drops the queue and sends
  `Cmd_abort` about the buffer's file.
- **R48.** `agda2-restart` MUST stop the process and say `Agda will be started again by the
  next command`; goals and highlighting stay, and the next command starts Agda (R24).
- **R49.** Killing an Agda buffer MUST forget it and drop its queued commands; if it was the
  information buffer, the next information goes to a new one (R20).

### Found in the third pass

- **R50.** `InteractionPoints` MUST number the holes only when the buffer's content is the
  one the command was sent about (its `content_state` when sent, as R16 has it for
  highlighting): Agda's interaction points are the holes of the file it read, so holes found
  in text edited since (a `?` typed during a long load, a hole deleted) would give a goal
  another hole's number, and a later give, refine or case split would edit the wrong hole.
  When the content changed, the goals MUST be cleared, no `?` replaced, and the echo area
  say `The file changed while Agda checked it; load it again for its goals`.
- **R51.** Every string a command line carries (the file, a goal's content, what was read
  in the minibuffer) MUST be quoted as R6 says, so a line break, a `"` or any control
  character in it stays inside the string: one command is exactly one line, and nothing
  typed into a goal or a prompt can add a command of its own.
- **R52.** When a directory stops being trusted (`trust-changed-hook`), Agda MUST be stopped,
  as `agda2-restart` stops it (R48), if it was started in that directory or was sent a
  command about a file under it since it started, saying `Agda stopped: DIR is no longer
  trusted`; its goals and highlighting stay. A running load ends with it, so no macro or
  tactic of that directory goes on running (`spec/security/grants-trust.md` leaves this to
  each feature).
- **R53.** A prompt the package opened (R13's and R14's) that is answered after the package
  was disabled MUST do nothing: it neither starts Agda nor sends a command.
- **R54.** `agda2-abort`'s write to Agda that fails MUST drop the session as R39's failed
  write does.

### Hardening, fourth pass (2026-11-22): the editor's thread and the locale

- **R55.** Replies MUST be applied on the editor's thread at most 64 per poll and for at
  most 8 ms of the editor's monotonic clock per poll, as the language-server client's are
  (`spec/packages/lsp.md` P1); the rest wait in the inbox for the next poll, which the
  package asks for at once. Loading a large module ends with thousands of
  `HighlightingInfo` and goal replies printed together; applied in one turn they hold keys
  and frames back for as long as they take, against the core's invariant that input never
  blocks. The order of replies MUST be kept, and a `Ready` prompt counted (R8) only when it
  is applied.
- **R56.** The inbox between the reader thread and the editor's thread MUST be bounded: at
  most 4096 replies and 64 MiB of parsed text. When it is full the reader thread MUST stop
  taking the process's output (so the process layer holds it back, `spec/platform/processes.md#R21`) until the editor's thread has taken some, rather than grow without bound.
- **R57.** Agda MUST run in a UTF-8 locale (`spec/platform/processes.md#R82`): its replies
  hold `→`, `∀`, `ℓ` and every name of the file, and a GHC program in the C locale may fail
  to print them. A failure Agda prints on standard error that names an encoding
  (`invalid argument (cannot encode character` or `invalid byte sequence`) MUST be said as
  `Agda could not print its answer: it runs without a UTF-8 locale (set LANG)`, not only
  as Agda's own text.

### Settled cases: the owner's workspace while Agda works (2026-11-23)

- **R58.** What Agda says MUST go to the workspace the command it answers was run in (R20),
  whichever workspace or frame is on screen when it arrives (AGDA-0023). Each command MUST
  carry where it was run (the workspace, and the window whose keys ran it) from when it is
  run or queued: a load after a case split and a give queued by a solve keep where the
  command that made them was run. What arrives while no
  command is running (after Agda's prompt, or as Agda ends) MUST go to the workspace of
  the command sent last, never to the selected window of the workspace on screen; only
  `agda2-display-information-buffer`, which the owner runs where he is, uses the selected
  window, and only before any command was sent. Agda ending with an error while the owner
  is in another workspace MUST change no window there. Regression: the owner's report of
  2026-11-23, "I loaded (C-c C-l) or ran a goal command in workspace A, switched to
  workspace B (Cmd+h/l) before Agda finished, and the info window appeared in B".

### The information window's size (2026-11-25, AGDA-0024)

- **R59.** Each time the information buffer's text is written (R18, R46) or the buffer is
  shown by `agda2-display-information-buffer`, and while `agda-information-window-fit` is
  non-nil, the window of the command's workspace (R20, R58) that shows it MUST be fitted
  with `fit_window_to_buffer` (`spec/core/windows.md#R86`) along the axis of the split it is
  in: beside the file (`Columns`), as wide as its widest line plus one column, between 20
  columns and the lesser of 80 and half the window area's columns; above or below
  (`Rows`), as high as its lines, between 2 lines and 35% of the window area's lines
  (agda2-mode's `agda2-information-window-max-height`). So `*All Done*` makes it 20 columns
  wide, and goals or an error widen it again. The package MUST remember the window it last
  fitted, the axis, and the window's share of the window area after; when that window's
  share along that axis differs (the owner resized it, or its splits changed), it MUST NOT
  be fitted again until the information is shown in another window. A window of another
  workspace or frame, and an only window, MUST NOT be resized. Regression: the owner's
  report of 2026-11-25, "when agda is all done, it should shrink the size of the buffer,
  bc it wastes visual space".

### Another program as Agda (2026-11-30)

- **R61.** When `agda-program-name` names a program other than `agda`, and it fails
  `--emacs-mode locate` (non-zero exit, or no absolute path printed, or no readable
  `agda-input.el` beside it) or `--print-agda-data-dir` (non-zero exit, or no absolute path
  printed), the same question MUST be asked of `agda`, the manifest's program, and its
  answer used: the input method's table (R21) and Agda's own library (R32) come from that
  Agda. The configured program MUST be asked first; Agda's process (R24) is still the
  configured program. With neither answering, the input method's error names both
  failures and R32 goes on without a data directory. Regression: the owner's ragda, a port
  of Agda that runs `--interaction-json` but answers both with `unimplemented`, left him
  with no Agda input method and no `lib/prim` before a load.
- **R62.** When `agda-program-name` names a program other than `agda`, `*Agda Version*`
  (`Cmd_show_version`, R18) MUST say which program runs Agda on a second line, `Run by
  NAME (PATH): LINE`: NAME as the setting gives it, PATH where it was found (the path the
  setting names, else the first executable file of that name in an absolute directory of
  the editor's `PATH`; a project's environment is not consulted) and LINE the first
  non-blank line of `NAME --version`, without control characters and at most 200
  characters. `NAME --version` MUST be run at most once per Agda process, when it starts,
  off the editor's thread, through the process choke point with a 10-second limit; the
  answer is kept with the session. The information MUST NOT wait for it: what is not
  known yet (or never, for a program not found or a `--version` that fails or times out)
  is left out (`Run by NAME (PATH)`, `Run by NAME`), and when it comes while `*Agda
  Version*` is shown, that text is written again with it. With plain `agda` the text is
  Agda's alone and `--version` is not run. Regression: the owner's ragda, a port of Agda,
  answers `Cmd_show_version` with Agda's 2.9.0, so `*Agda Version*` gave no sign that it
  was not Agda.

### Functions (audit, 2026-11-30)

- **R63.** `edom-agda-goals` MUST give the numbers of the current buffer's goals (R11) in
  the order of their places in the text, nil when it has none; `edom-agda-goal-at-point`
  the number of the goal point is in, or nil. Neither MUST change anything (`pure`).
- **R64.** Both MUST fail with `agda-error` `This buffer does not visit an Agda file`
  outside an Agda buffer, and with `bad-input` `NAME takes no arguments` when given any.

## 5. State and persistence

In memory: the session (process, inbox, prompts seen, commands sent, the running command,
the queue, the last 16 KiB of standard error), the Agda buffers, goals, the information
buffer and its title, the window it was last fitted in with the axis and share it was left
at (R59), the program, whether the file is checked, a pending `C-u g d`; per
Agda buffer the scan's scope and the content it is of, the content last scanned for,
whether Agda's highlighting colours it and of which content; a cache of scanned files (by
path, modification time and length, kept for the session) and of roots and module
locations (20 seconds).

The session's states: none → running (the first command starts the process) ⇄ idle; any
state → none on `agda2-quit`, `agda2-restart`, the process's end or a failed write. A
running command is done when Agda has printed one prompt more than the commands sent before
it; a queued command runs when none runs and its buffer still exists. Nothing is written by the package (the input method's
cache is the core's). Agda writes its own `.agdai` files.

## 6. Errors

| Kind | Message | When |
|---|---|---|
| `agda-error` | `Cannot run Agda: PROGRAM is not on PATH`, `Cannot run Agda: ...`, `Cannot start a thread to read Agda's replies`, `No program to run Agda with` | R3 |
| `agda-error` | `Agda has not finished the last command (agda2-abort stops it, agda2-restart starts Agda again)` | R7 |
| `agda-error` | `This buffer does not visit an Agda file` | a command outside an Agda buffer; R64 |
| `bad-input` | `NAME takes no arguments` | R64 |
| the core's untrusted kind | for `Agda` | R4 |
| `agda-error` | `Agda is not running`, `Agda is not busy` | R47 |
| `agda-error` | `This command needs point in a goal`; `The goal is gone` (the goal went while its prompt was open) | R13 |
| `agda-error` | `No definition site known here` | R17 with `C-u` outside an Agda buffer |
| `agda-error` | `No name at point`; `No definition of NAME found without loading; C-c C-l loads the file, and then g d asks Agda` | R27 |
| (echo area) | `This buffer has no goals` | R12 |
| (echo area) | `Aborted`; `Agda ended with status N[: TAIL]`, `Agda ended by a signal[: TAIL]` | R10, R39 |
| (echo area) | `Loading the file to find the definition…`, `Still loading the file to find the definition…` | R17 |
| (echo area) | `Agda will be started again by the next command` | R48 |
| (echo area) | `Agda printed a line over 256 MiB; it was dropped` | R41 |
| (echo area) | `Cannot find NAME without loading: the scan failed` | R36 |
| (echo area) | `The file changed while Agda checked it; load it again for its goals` | R50 |
| (echo area) | `Agda stopped: DIR is no longer trusted` | R52 |

## 7. Security

Checking a file runs its macros and tactics (and, with `--allow-exec`, programs), so nothing
is sent in a directory the owner has not trusted (R4; SEC-0005), and the process is marked as
running that directory's code. It runs as principal `agda`, which may run only `agda` and
the owner's `agda-program-name` (no package's code can set it, `spec/packages/api.md#R28`).
The input method reads Agda's Lisp as data, never evaluating it (R21).

Attackers that reach the package:

- **A malicious repository** (its Agda files, `.agda-lib`, `OPTIONS` pragmas). Until the
  owner trusts its directory nothing of it runs and Agda is not started for it (R4, R38);
  the scan only reads, through the broker, library files and files with an Agda ending,
  each at most 8 MiB, a bounded number of entries per directory (R34, R37), and its module
  names cannot leave a root (R37). Its `.agda-lib` may name include directories anywhere,
  as Agda allows; what is read there only colours and answers `g d`. A file made to break
  the scan costs at worst the colours (R35, R36).
- **Agda's output.** Agda runs the trusted project's macros and tactics, so it is as
  trusted as that code, but its replies are bounded all the same: lines at most 256 MiB
  (R41), ranges clamped (R15, R43), edits only of goals still intact (R44) and only in the
  running command's buffer (R42). A definition site may name any file; `g d` opens it as
  `find-file` would, reading it, never running it. `JumpToError` opens nothing (R42).
- **Edits during a check.** A load of a large project takes minutes; goals are numbered
  only against the text Agda read (R50), so Agda's later edits land in the hole it means.
- **A directory the owner stops trusting**: Agda started there, or checking a file there,
  is stopped (R52).
- **A guarded package or remote control** runs the `agda2-*` commands only as
  `spec/security/principals.md` allows (most are `external`), and cannot set the program.

## 8. Performance

- **P1.** Replies are read and parsed on the reader thread; the editor's thread only applies
  them (R8). Not measured.
- **P2.** Lexing, scanning, finding imports and colouring MUST run on the scan's threads
  (`edom-agda-scan`), never on the editor's; the editor's thread only applies the ranges
  that differ (R30). AGDA-0019 gives 46 ms on the thread for cubical's `HLevels.agda` (debug
  build; not a bench).
- **P3.** A `g d` with the scope ready (R29) answers within the command: under 2 ms on
  cubical's `HLevels.agda` in a debug build (AGDA-0018; not a bench).
- **P4.** Applying a `HighlightingInfo` of N items adds at most N × (1 + the background
  aspects) ranges on the editor's thread; not bounded further, not measured.

## 9. Conformance

Tests in `tests/agda.rs` (T), `tests/faces.rs` (F), unit tests in
`src/` (U). Tests marked real need Agda installed.

| Rule | Test |
|---|---|
| R1 | T `the_keys_are_agda2_modes_in_agda_buffers_only`; U `lib.rs::agda_files_are_known_by_name` |
| R2 | T `a_literate_agda_file_is_agda2_mode_with_its_keys_and_markdown_highlighting` |
| R3 | T `a_missing_agda_is_reported` |
| R4 | unchecked |
| R5 | T `load_goals_case_split_give_refine_and_the_information_window` |
| R6 | U `protocol.rs::strings_are_quoted_as_agda2_mode_quotes_them`, `commands_and_ranges_are_written_as_iotcm_lines` |
| R7 | T `a_busy_agda_refuses_another_command` |
| R8 | U `protocol.rs::prompts_and_lines_are_split_wherever_the_output_is_cut`, `replies_are_parsed` |
| R9 | U `lib.rs::prefix_arguments_choose_the_normalisation` |
| R10 | S `a_restart_stops_agda_keeps_the_goals_and_the_next_command_starts_it` (restart); abort and quit unchecked here (R40, R47) |
| R11 | T `load_goals_case_split_give_refine_and_the_information_window`; U `goals.rs::holes_outside_comments_and_strings_in_order`, `literate_files_have_holes_in_their_code_only` |
| R12 | T `load_goals_case_split_give_refine_and_the_information_window` |
| R13 | T `load_goals_case_split_give_refine_and_the_information_window` |
| R14 | unchecked |
| R15 | F `agdas_aspects_take_the_syntax_colours_and_problems_a_background`; T `agda_on_a_tiny_file` (real) |
| R16 | unchecked |
| R17 | S `the_effect_classes_say_what_the_commands_may_do`; T `goto_definition_before_a_load_reads_the_file` (`C-u M-.` loads first), `g_d_is_agdas_in_normal_state_and_typing_elsewhere`, `g_d_and_back_work_with_the_lsp_package_disabled`, `goto_definition_with_the_real_agda`, `goto_definition_past_an_error_with_the_real_agda` (real) |
| R18 | U `protocol.rs::the_information_texts_follow_the_emacs_mode` |
| R19 | T `load_goals_case_split_give_refine_and_the_information_window` |
| R20 | T `the_information_buffer_follows_the_load_to_another_workspace`, `a_load_in_a_hidden_workspace_leaves_the_visible_one_alone`; W `information_stays_in_the_files_workspace_while_the_owner_is_in_another`, `information_stays_in_the_files_workspace_with_the_real_agda` (real), `a_frame_showing_the_file_elsewhere_does_not_take_the_information`, `a_command_run_from_a_guest_window_answers_beside_it`; Fi `another_workspaces_windows_are_never_resized` |
| R21 | U `input.rs::the_translation_lists_and_tweaks_are_read`; T `the_installed_agdas_input_table` (real), `the_input_method_translates_as_quail_does`; `core/src/input_method/mod.rs::tests::a_program_that_hangs_is_stopped_at_the_limit` (the 30 s limit) |
| R22 | T `the_input_method_is_for_insert_state_and_one_undo_step`, `the_input_method_is_opt_in_elsewhere` |
| R23 | F `the_faces_come_and_go_with_the_package`; T `the_agda_input_method_comes_and_goes_with_the_package` |
| R24 | T `the_program_is_the_owners_setting` |
| R25 | unchecked |
| R26 | T `the_information_buffer_follows_the_load_to_another_workspace`; W `information_stays_in_the_files_workspace_while_the_owner_is_in_another` |
| R27 | T `goto_definition_before_a_load_reads_the_file`, `goto_definition_follows_agda_while_its_highlighting_is_current`; G `goto_definitions_in_the_file_without_agda`, `goto_definitions_in_imported_modules`, `several_definitions_are_offered_in_a_list`, `a_name_not_found_says_how_to_find_it`, `goto_comes_back_with_m_comma`, `goto_with_g_d_in_evils_normal_state`; `No name at point` unchecked |
| R28 | G `goto_definitions_in_imported_modules` (a module's name); the qualifier's order unchecked |
| R29 | G `goto_before_the_scan_waits_for_it`; cancelling and moving point unchecked |
| R30 | G `names_are_coloured_by_kind_before_a_load`, `colours_follow_edits`; the 150 ms wait and the 64-range switch unchecked |
| R31 | T `agdas_highlighting_replaces_the_colours_found_without_it` |
| R32 | G `goto_definitions_in_imported_modules`, `agdas_own_library_is_where_agda_says_its_data_is`; U `library.rs::library_files`, `a_files_root_is_where_its_module_name_says`; the 20-second cache unchecked |
| R33 | G `goto_definitions_in_imported_modules` (one level of `public`); the limits unchecked |
| R34 | unchecked |
| R35 | G `a_buffer_over_8_mib_is_not_scanned` |
| R36 | U `syntactic.rs::a_scan_that_panics_gives_a_failure_not_silence` (a panic gives a result); the editor's side of a failure and a thread that cannot start unchecked |
| R37 | G `library_files_are_read_in_an_untrusted_directory`, U `src/library.rs::a_module_name_names_a_path_only_below_a_root` (the module-name confinement) |
| R38 | unchecked |
| R39 | unchecked |
| R40 | S `quitting_drops_a_pending_goto`, `restarting_drops_a_pending_goto`, `the_end_of_agda_drops_a_pending_goto`, `an_abort_drops_a_pending_goto` |
| R41 | U `protocol.rs::replies_are_parsed` (unknown lines), `protocol.rs::a_line_over_the_limit_is_dropped_up_to_its_break` (the limit); the message unchecked |
| R42 | unchecked |
| R43 | unchecked |
| R44 | T `load_goals_case_split_give_refine_and_the_information_window` (intact goals); S `a_reply_about_a_goal_no_longer_intact_is_dropped` (a `SolveAll`; `GiveAction` and `MakeCase` unchecked) |
| R45 | U `lib.rs::prefix_arguments_choose_the_normalisation` (`AsIs` with 4, compute's 16 and others unchecked) |
| R46 | U `lib.rs::running_information_keeps_its_last_lines` |
| R47 | unchecked |
| R48 | S `a_restart_stops_agda_keeps_the_goals_and_the_next_command_starts_it` |
| R49 | unchecked |
| R50 | unchecked |
| R51 | U `protocol.rs::strings_are_quoted_as_agda2_mode_quotes_them` (a line break and a `"` stay in the string; tagged for R6 only) |
| R52 | unchecked |
| R53 | unchecked |
| R54 | unchecked |
| R55, R56, R57 | unchecked (fourth pass, 2026-11-22) |
| R58 | W `information_stays_in_the_files_workspace_while_the_owner_is_in_another`, `information_after_the_prompt_goes_to_the_last_commands_workspace`, `a_queued_command_answers_in_the_files_workspace`, `agda_ending_with_an_error_while_the_owner_is_elsewhere_leaves_that_workspace_alone`, `information_stays_in_the_files_workspace_with_the_real_agda` (real), `a_frame_showing_the_file_elsewhere_does_not_take_the_information`, `a_command_run_from_a_guest_window_answers_beside_it` |
| R60 | S `opening_a_checked_file_loads_its_highlighting`, `opening_an_unchecked_or_untrusted_file_starts_no_agda` |
| R59 | Fi `the_information_window_fits_goals_all_done_and_errors`, `the_information_window_is_at_most_80_columns`, `an_information_window_below_the_file_fits_its_lines`, `a_window_resized_by_hand_is_left_alone`, `the_fit_can_be_turned_off`, `another_workspaces_windows_are_never_resized` |
| R61 | T `the_input_method_falls_back_to_agda_when_the_owners_program_cannot_locate`; G `agdas_own_library_falls_back_to_agda_when_the_owners_program_cannot_say`; neither answering unchecked |
| R62 | T `the_version_says_which_program_runs_agda`, `a_version_not_answered_yet_names_the_program_only`, `plain_agdas_version_is_as_agda_says_it`; the limit, the cut and a program not found unchecked |
| R63, R64 | T `the_goals_and_the_goal_at_point_are_registry_functions` |
| P1 | unchecked |
| P2 | unchecked |
| P3 | unchecked |
| P4 | unchecked |

G is `tests/goto.rs`, S `tests/session.rs`, W
`tests/workspaces.rs`, Fi `tests/fit.rs`.

Unchecked: R4, R14, R16, R25, R34, R38, R39, R42, R43, R47, R49, R50, R52 to R57, P1, P2, P3,
P4; in part:
R10, R27, R28, R29, R30, R32, R33, R36, R37, R41, R44, R45.

### Tests to tag

- `src/protocol.rs::strings_are_quoted_as_agda2_mode_quotes_them`: add
  `packages/agda#R51` to its `spec:` comment.

## 10. Divergences

Past bugs and the rules that now hold them: the information buffer offered in every
workspace (AGDA-0016, fixed by AGDA-0017) is R20 and R26; the information window
appearing in the workspace the owner switched to while Agda worked (2026-11-23, AGDA-0023)
is R58; a stale `ClearHighlighting` that
removed the ranges after an edit (c4c26bae) is R25; `g d` that loaded a Cubical file for
minutes first (AGDA-0014, superseded by AGDA-0018) is R27.

- **D1** (resolved). R10 said `agda2-restart` "quits and starts again"; it now says what
  R48 and the code do (Agda starts with the next command), checked by
  `session.rs::a_restart_stops_agda_keeps_the_goals_and_the_next_command_starts_it`.
- **D2** (resolved). R35: a buffer over 8 MiB was scanned; it is not now, and its `g d` says
  R27's message at once (`goto.rs::a_buffer_over_8_mib_is_not_scanned`).
- **D3** (resolved). R36: a scan thread that panicked left `scanning` set for good. The
  thread's work is now run under `catch_unwind` and a panic gives a failure, which clears
  `scanning` (the text is not tried again until it changes) and ends a waiting `g d`'s
  reporter with `Cannot find NAME without loading: the scan failed`; a `g d` whose thread
  cannot start ends its reporter with that message as its error
  (`syntactic.rs::a_scan_that_panics_gives_a_failure_not_silence` checks the guard; the
  editor's side is checked by reading only). A colour scan that cannot start is tried again
  by the next poll, as R36 allows.
- **D4** (resolved, leftovers). R37: a module name with a part that is empty or `..`, or
  holds `/`, `\` or NUL, is not found (`module_path`, `library.rs`); U
  `library.rs::a_module_name_names_a_path_only_below_a_root`.
- **D5** (resolved). R40: `agda2-quit`, `agda2-restart`, `DoneAborting` and the process's
  end now drop the pending `C-u g d` (`session.rs::quitting_drops_a_pending_goto`,
  `restarting_drops_a_pending_goto`, `the_end_of_agda_drops_a_pending_goto`,
  `an_abort_drops_a_pending_goto`). A failed write to Agda drops it too, as the end of the
  process does.
- **D6** (resolved). R41: `Lines` drops a line over 256 MiB up to its next break and the
  front end says `Agda printed a line over 256 MiB; it was dropped`
  (`protocol.rs::a_line_over_the_limit_is_dropped_up_to_its_break`).
- **D7** (resolved). R44: `GiveAction`, `MakeCase` and `SolveAll` apply only to a goal whose
  range is at least 4 characters, starting `{!` and ending `!}`, so `goal.end - 2` can no
  longer underflow and a goal the owner broke is left alone
  (`session.rs::a_reply_about_a_goal_no_longer_intact_is_dropped`).
- **D8** (resolved). R46: `*Type-checking*` keeps its title and the last 10,000 lines of
  running information (`lib.rs::running_information_keeps_its_last_lines`).
- **D9** (resolved, AGDA-0021). `agda2-goto-definition-keyboard` is now `external` (with a
  prefix argument it runs Agda, as `lsp-find-definition`, also `external`, runs a server)
  and `agda2-display-information-buffer` `local` (it makes a buffer and splits a window);
  R17 says so (`session.rs::the_effect_classes_say_what_the_commands_may_do`).

Found in the third pass (2026-11-21); the rules stand, the code is to follow.

- **D4** (resolved; this note corrected in the third pass of 2026-11-22). The note here
  said D4 was still open; `module_path` (`src/library.rs:861-867`) now
  refuses a part that is empty or `..` or holds `/`, `\` or NUL, as the resolved D4 above
  says, checked by `library.rs::a_module_name_names_a_path_only_below_a_root`.
- **D10.** R50: `InteractionPoints` is applied to the running command's buffer whatever its
  content (`lib.rs:1013` to `:1016` look only at `target`'s buffer, not its second field),
  and `agda_goals_action` finds the holes in the text as it is now (`lib.rs:1118` to
  `:1121`, `goals::holes(&leaf.text(), kind).take(ids.len())`) and replaces the `?`s it
  finds there (`:1134` to `:1141`). A `?` typed during the load becomes `{!!}` and takes a
  number Agda gave another hole; R44's check (the range still reads `{!`…`!}`) does not
  catch it, so a `GiveAction` for that number fills the wrong hole.
- **D11: resolved on 2026-11-22 (branch `data-and-packages`), untested.** The session
  keeps the directories of the files it was sent commands about; a `TrustChanged` hook
  stops Agda (its goals and highlighting kept) when one is no longer trusted, saying
  `Agda stopped: DIR is no longer trusted`. The text as found:
- **D11 (security).** R52: the package subscribes to no `TrustChanged` (`lib.rs:1685` to
  `:1687` add `AutoMode`, `BackgroundPoll` and `KillBuffer` only), so after
  `untrust-directory` an Agda started there keeps running, a load in progress included;
  R38 stops only the next command. `lsp` and `helia` stop theirs
  (`packages/lsp/src/lib.rs:2930`, `packages/helia/src/lib.rs:2624`).
- **D12.** R53: `agda_toplevel_ask`'s action (`lib.rs:1524` to `:1527`) calls `agda_go`
  with no check that the package is enabled; answered after `package-disable agda` it runs
  `agda_send`, which starts Agda again (`lib.rs:793` to `:795`) into a state recorded
  against no package (`spec/packages/api.md#R35`), which no later disable stops. R13's goal
  prompts are saved by their goal being gone (`The goal is gone`), not by a check.
- **D13.** R54: `agda_abort` returns the write's error (`lib.rs:655` to `:656`) and keeps
  the session; R39's failed write drops it (`lib.rs:806` to `:809`).
- **D14.** R24: the input method's table is read by running only the first word of the
  command line (`lib.rs:1677` to `:1682`, `agda_program(ed).into_iter().next()`), so a
  command line set with `set_agda_program` (`nix`, `develop`, `-c`, `agda`) runs
  `nix --emacs-mode locate`, not the Agda that checks the files. Gone with
  `set_agda_program`, which had no caller (removed 2026-11-28): the program is one name.

Fourth pass (2026-11-22), found by reading:

- **D15.** R55, R56: `agda_poll_session` takes the whole inbox (`std::mem::take`,
  `src/lib.rs:920-921`) and applies every reply in one turn
  (`:925-951`), with no count or time bound; `read_replies` (`:297-330`) drains the
  process's events as they come into an unbounded `Vec`, so the process layer's
  holding back (processes R21) never applies to Agda. P4 already says the highlighting
  is not bounded; no bench measures a large module's load.
- **D16.** R57: Agda is started with the editor's environment (`lib.rs:751-758`) and no
  locale (processes D20); an encoding failure is shown only as Agda's standard error.

### Seventh pass (2026-11-24)

AGDA-0023 (R20, R58) holds: each command carries where it was run (`Running`'s and
`Queued`'s origin), what arrives with no command running goes to the command sent last
(`AgdaState::last`), and `agda_info_place` (`src/lib.rs:1444-1471`) splits
only a window of that workspace showing the file, and none when the workspace was closed
since (`:1458-1464`). Nothing new was found.

### Ninth pass (2026-11-24)

The code was read for a missing directory that falls back to running Agda: `agda_send`
checks the trust of the file's directory before anything is sent
(`src/lib.rs:848-857`), and `agda_start` marks the process as running that
directory's code (`:775-777`), which the process choke point checks again; a buffer that
visits no file fails before both (`agda_file`). The session is started once, in the first
file's directory, and later files are each checked before they are sent. Nothing new was
found that runs code.

- **D17 (R4, R38, R52; test does not cross the boundary).** No test checks that Agda is
  not started, or that nothing is sent, in an untrusted directory (R4, R38), or that a
  directory no longer trusted stops it (R52): all three rows are unchecked, so the
  process choke point's refusal for `agda` is not exercised at all; the one test of an
  untrusted directory (`tests/goto.rs::library_files_are_read_in_an_untrusted_directory`)
  checks only the reading scan. Found by reading.
