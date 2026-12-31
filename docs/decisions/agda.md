# Decisions: Agda

The decisions of the agda package since it left edom's repository. AGDA-0001 to AGDA-0024
are in edom's `docs/design/decisions/agda.md`, in the same format, and still hold except
where a decision here says otherwise.

## AGDA-0025 Agda's Emacs protocol, as agda2-mode speaks it

- **Date:** 2026-12-10
- **Context:** AGDA-0001 ran `agda --interaction-json` and rendered each `DisplayInfo` reply
  into text itself (`protocol.rs::display_info`), imitating what Agda's Emacs backend
  prints. The imitation drifted from Agda's own text (headings, separators, warnings,
  boundaries, the order of sections) and had to follow every Agda release and every port
  (the owner's ragda) by hand. agda2-mode never renders: Agda's `--interaction` backend
  (`Agda.Interaction.EmacsTop`) sends Lisp forms such as `(agda2-info-action "*All Goals*"
  "TEXT" nil ...)` whose TEXT is already Agda's, and agda2-mode only inserts it. With
  `Indirect` highlighting (agda2-mode's `agda2-go`) Agda writes most highlighting to a file
  in its temporary directory and names it, and agda2-mode reads and deletes that file
  (`agda2-highlight-load-and-delete-action`), so speaking the protocol as agda2-mode does
  means deleting files the package did not write, where the package wrote and deleted none
  before.
- **Decision:** run `agda --interaction` and send `IOTCM FILE LEVEL Indirect (CMD)` lines,
  as agda2-mode does. Each reply line is read as Lisp data with the core's reader, never
  evaluated, and dispatched on the agda2-mode function it names; a reply of an unknown
  function, or with arguments of the wrong shape, is ignored. `((last . N) . FORM)` waits
  for the prompt and runs in `agda2-run-last-commands`' order. `agda2-info-action` writes
  Agda's NAME and TEXT byte for byte (NAME as the buffer's first line, edom having no mode
  line per buffer for it; superseded by AGDA-0040: the mode line), and its annotations are kept with the session for a later change
  to draw and follow. The JSON re-renderer is deleted. Agda's `TMPDIR` is set to edom's
  temporary directory so the package knows the directory Agda writes to; the reader thread
  reads and deletes a highlighting file only when it is a regular file (not a link)
  directly in that directory with a name of Agda's (`agda2-`), as agda2-mode deletes the
  file Agda names (it checks nothing; this package checks so a reply cannot name another
  file). The package's manifest asks for write access to that directory for this alone.
  The tests replay sessions recorded from Agda 2.9.0 and ragda and compare the information
  buffer with what `agda2-info-action` makes of the same lines.
- **Alternatives:** keep `--interaction-json` and fix the renderer (it would still be a
  copy of Agda's printer, wrong for every version and port it was not checked against);
  `--interaction` with `Direct` highlighting (no files, but not what agda2-mode sends, and
  Agda then prints a large module's highlighting as one line, which R41's limit may
  drop); leave Agda's temporary directory as it is (`TMPDIR` of the project's environment
  or `/tmp`, so the package could only check a name, not that the file is in Agda's
  directory); delete any file Agda names, as agda2-mode does (a reply could then delete any
  file the package can write); evaluate the replies with the core's Lisp (they are
  agda2-mode's functions, which the package implements natively, and evaluating Agda's
  output would run whatever it printed).

## AGDA-0026 `TAB` indents in insert state only; `S-TAB` in every state

- **Date:** 2026-12-10
- **Context:** agda2-mode binds `TAB` to eri.el's `eri-indent` and `S-TAB` to
  `eri-indent-reverse` in `agda2-mode-map`. Under evil, `TAB` is `C-i` to Emacs, and evil's
  motion state binds `C-i` to `evil-jump-forward` (`evil-want-C-i-jump`, on by default),
  above the major mode's keymap: so in normal, visual and operator state `TAB` jumps, and
  only in insert state (and with evil off) does it indent. Evil binds nothing to `S-TAB`, so
  agda2-mode's binding holds in every state. edom tells `TAB` from `C-i` (evil's jump is on
  `C-i`), so a binding of `TAB` in the `agda` layer would indent in normal state, where
  agda2-mode under evil does not.
- **Decision:** `TAB` is bound in two layers of its own, `agda/insert` and `agda/emacs`
  (insert state, and evil off), at the `agda` layer's precedence; `S-TAB` in `agda`, every
  state. `eri-indent` with a prefix argument cycles in reverse, as `eri-indent`'s
  `(interactive "P")` does.
- **Alternatives:** `TAB` in `agda` for every state (simpler, but it takes normal state's
  `TAB`, which agda2-mode under evil leaves to evil); `S-TAB` in insert state only, for
  symmetry (agda2-mode has it in every state).

## AGDA-0027 eri's columns are characters

- **Date:** 2026-12-10
- **Context:** eri.el mixes `current-indentation` (a column, a tab counting to the next tab
  stop) with character offsets from the line's start (`eri-calculate-indentation-points-on-line`),
  which agree only without tabs. Agda refuses tab characters in code, and agda2-mode sets
  `indent-tabs-mode` to nil, so it indents with blanks.
- **Decision:** every column is a character offset, a tab counting one; the indentation is
  the leading blanks and tabs; white space, for where a word starts, is any Unicode white
  space (Emacs's standard syntax table makes its spaces white space); a line is blank when
  it has nothing but blanks and tabs (`eri-current-line-empty`). Indentation added is
  blanks. A point given twice (two lines starting at the same column) is kept twice, as
  eri.el keeps it; only the first of the cycle is used.
- **Alternatives:** expanding tabs to columns of 8 (Emacs's `tab-width`; meaningless for a
  file Agda would refuse).

## AGDA-0028 Commenting the rest of the buffer is the package's own

- **Date:** 2026-12-10
- **Context:** `agda2-comment-dwim-rest-of-buffer` sets the region from the line's start to
  the end of the buffer and calls `comment-dwim`, with agda2-mode's `comment-start` `"-- "`.
  edom's `comment-dwim` comments a region, but a package cannot set the mark, and its
  line commenting (`evil-commentary-line`, with a count) exists only once evil is installed,
  takes the comment from the file's name (`.lagda.md` would get `<!-- -->`) and acts on a
  visual selection instead when there is one.
- **Decision:** the command does what `comment-dwim` does to those lines itself, with `--`:
  `-- ` at the least indentation of the lines that are not blank (comment-style `indent`,
  `comment-empty-lines` nil), or, when they are all line comments, the comment taken off
  (`--`, further dashes, one blank, as `uncomment-region` takes the padding); one
  transaction; point kept as `save-excursion` keeps it.
- **Alternatives:** running the core's commands (above); recognising `{- -}` comments as
  comments, as Emacs's `comment-only-p` does through the syntax table, and taking their
  delimiters off (a lexer of Agda's nested comments for a case seldom met: a buffer whose
  rest is one block comment).

## AGDA-0029 Goals: deleted whole they go; their braces are not protected

- **Date:** 2026-12-10
- **Context:** agda2-mode's goal overlay has `agda2-protect-goal-markers` as its
  `modification-hooks`: an edit that would touch `{!` or `!}` without taking the whole goal
  signals `text-read-only`; a goal deleted whole loses its overlay (and an undo entry puts it
  back); its braces are shown as `{` and ` }` (`display` properties) and its number after it.
  edom's package API has ranges that move with edits and a text drawn after them (the
  number, already shown), but no hook before a change, no `display` property, and a
  `read-only` text property whose semantics are not agda2-mode's: a deletion over it deletes
  around it (so `dd` on a goal's line would leave `{!!}` behind), it is an undoable change of
  the text that marks the buffer modified, and the package's own edits of goals (give, a
  case split) would have to take it off first.
- **Decision:** what can be done faithfully is done: after each command a goal whose range
  is empty (its text deleted whole) is removed with its number. The braces are not
  protected and are shown as typed; an undo does not bring a goal back (load again). A goal
  whose braces were broken keeps its number until the next load; Agda's replies about it are
  dropped (R44).
- **Alternatives:** the `read-only` property (above); checking after each command that every
  goal is intact and undoing the command if not (an undo in insert state takes back the whole
  insertion, and edits not made by commands would escape it). What edom would need: a hook
  run before a change in a range, able to refuse it, or a range flag with agda2-mode's
  all-or-nothing rule.

## AGDA-0030 The owner's translations, read with the table

- **Date:** 2026-12-10
- **Context:** agda-input.el's `agda-input-user-translations` (by default nil) holds the
  user's pairs, added before `agda-input-translations` and the inherited TeX ones, each
  through `agda-input-tweak-all`; its `:set` rebuilds the method at once. The package reads
  agda-input.el as data, and the core reads and caches a method's table once, by the stamp
  its source gives.
- **Decision:** a setting `edom-agda-input-user-translations` (alias
  `agda-input-user-translations`, feature `agda-input`) whose pairs replace the file's value
  of that variable; the source's stamp names them, so a cached table built without them is
  not used. A change applies when the table is next read: edom's next start, or the package
  disabled and enabled (which drops its methods' tables). The package API has no call to
  drop a table already read, so a change cannot apply at once as agda-input.el's `:set`
  makes it.
- **Alternatives:** keeping the file's `agda-input-user-translations` as well as the
  setting's (the file's is nil in every Agda; the owner's value replaces it in Emacs too).

## AGDA-0031 Agda's arguments are the owner's; the version is switched by the owner

- **Date:** 2026-12-10
- **Context:** the owner asked for `agda2-program-args` and `agda2-set-program-version`,
  superseding AGDA-0020's "not asked for". agda2-mode starts `agda2-program-name` with
  `--interaction` and then `agda2-program-args`. `agda2-set-program-version` lists the
  `agda-*` executables of `exec-path`, runs `agda-VERSION --emacs-mode locate` to check the
  choice, quits Agda, reloads its Emacs mode from that Agda and sets `agda2-program-name`.
  In edom a package's principal runs only its manifest's programs and the owner's value of
  its `Program` settings (`spec/packages/api.md#R27`), and a package's code may not set a
  `Program` setting (R28).
- **Decision:** `edom-agda-program-args` (alias `agda2-program-args`), a list of strings,
  owner only (a guarded package or remote control cannot add `--allow-exec`), goes after
  `--interaction` on the command line, as agda2-mode's `(cons "--interaction"
  agda2-program-args)` puts it, and in every `Cmd_load` as agda2-mode's
  `(agda2-list-quote agda2-program-args)` writes it, so that options Agda takes per load
  (`-j8`, `--safe`) apply as they do under agda2-mode; Agda 2.9.0 and ragda both accept
  them there. A load sends the value it finds, the command line the value at the start, as
  in agda2-mode. agda2-mode's trial run of the program with the arguments before it starts
  Agda is left out: it would run Agda twice for each start, and a refused argument shows as
  Agda's error on the first command anyway. `agda2-set-program-version` offers the versions as agda2-mode does,
  checks that the program is on `PATH` without running it (the choke point would refuse
  `agda-2.6.4 --emacs-mode locate`), and for the program already configured stops Agda and
  removes the information buffer, as agda2-mode's quit and restart of its mode do; for
  another it cannot set the program, so it fails saying how, with the `setopt` line in the
  kill ring. The trust check (R4) and the choke point are unchanged: Agda still starts only
  as the configured program, in a trusted directory.
- **Alternatives:** the arguments before `--interaction` (asked for at first, by mistake:
  agda2-mode puts them after); on the command line only, with `[]` in each load (what
  AGDA-0025 sent; per-load options would then not reach a load as they do in agda2-mode); a
  session-only program override set by the command (the choke point would refuse
  to run it, rightly: it would be a program no owner's setting names); running the owner's
  `customize-set-variable` for him (a package's code acting as the owner, which R28 is there
  to stop).

## AGDA-0032 `C-u` against the number 4

- **Date:** 2026-12-10
- **Context:** agda2-mode's `agda2-display-implicit-arguments` and
  `-irrelevant-arguments` read the raw prefix argument: nil toggles, a positive number shows,
  anything else hides, so `C-u` (the list `(4)`) hides and `C-u 4` (the number 4) shows. The
  core hands a command the numeric prefix only, `C-u` as 4.
- **Decision:** a power of 4 (4, 16, 64, ...) is taken for `C-u`s and hides; any other
  positive number shows; zero and negatives hide. The other commands' prefix arguments
  already matched agda2-mode (give with force for any prefix, refine's pattern-matching
  lambda for any, the normalisations of R9 and R45); `editing.rs::display_arguments` builds
  the two new lines, apart from the protocol module.
- **Alternatives:** taking 4 as a number (then `C-u`, the common case, would show where
  agda2-mode hides). What edom would need: the raw prefix argument in `Invocation`.

## AGDA-0033 No repeat map and no abbreviations

- **Date:** 2026-12-10
- **Context:** agda2-mode builds `agda2-movement-repeat-map` from
  `agda2-repeatable-commands` (next and previous goal, give, refine, case split, the goal
  and context queries) for Emacs's `repeat-mode`: after `C-c C-f`, `C-f` alone repeats until
  another command. It also installs agda2-abbrevs.el's table (`d` → `data  : Set where`,
  ...) when `agda2-mode-abbrevs-use-defaults` is on. edom has no `repeat-mode` (no keymap a
  command can make transient for the next key) and no abbreviations; the package API has
  neither, and edom's core is not to be changed here.
- **Decision:** neither is provided; the audit table lists both as out.
- **Alternatives:** a repeat layer of the package's own, turned on after a repeatable command
  and off by `pre-command-hook` (it would be on always, where agda2-mode's is on only under
  the global `repeat-mode`, off by default; and the package API does not say which command a
  hook runs before).

## AGDA-0040 The information buffer drawn and followed; its title in the mode line

- **Date:** 2026-12-10
- **Context:** AGDA-0001 kept Agda's annotations of `*Agda information*` with the session,
  not drawn, and put Agda's title as the buffer's first line because edom had no mode line
  per buffer for it. edom now has mode-line segments (`define_mode_line_segment`, a
  function of the buffer). agda2-mode applies the annotations with `annotation-load` (the
  faces of the file's highlighting, `RET` and `mouse-2` to the definition) and sets
  `mode-line-buffer-identification` to the title.
- **Decision:** the annotations are drawn as ranges of owner `agda-info` with the faces
  the file's highlighting uses (R15, R80), the definition site as each range's value.
  `agda2-info-goto-definition-keyboard` (`RET`, `M-.`, `g d`) follows a site, else the place
  Agda names on the line, as agda2-mode's `compile-goto-error` would (R81). The title is
  the segment `agda-info-title`, left, bold; the buffer holds Agda's text only, so Agda's
  offsets need no shift. `*Agda debug*` and the goals panel are drawn by the same function.
- **Alternatives:** keeping the title line (then the buffer is not Agda's text and every
  offset is shifted by it). Replacing the buffer's name in the mode line, as agda2-mode
  does: a segment can only add, so the name stays and the title follows it. What edom would
  need: a segment that replaces the buffer identification.

## AGDA-0041 The menus are transients; no mouse

- **Date:** 2026-12-10
- **Context:** agda2-mode builds a goal menu (`agda2-popup-menu-3`, on `down-mouse-3` in a
  goal) and a menu-bar `Agda` menu from `agda2-command-table`, and binds `mouse-2` to go to
  a definition. edom's package API has no menu bar, no popup menu and no mouse events but
  the left click (which sets point) and the back and forward buttons; packages bind no
  mouse event.
- **Decision:** both menus are transients (R89) opened by commands of agda2-mode's names,
  `agda2-popup-menu-3` and `agda2-menu`, with the table's entries and descriptions; an
  entry's key is the command's key without `C-c` and `C-`. A menu is registered again each
  time it opens, with the commands defined then. Go to definition by mouse is a left click
  then `RET` (or `M-.`).
- **Alternatives:** none without the core. What edom would need: `mouse-2` and `mouse-3`
  (and `down-mouse-3`) events a package can bind, with the buffer position clicked; a popup
  menu (`x-popup-menu`) and a menu bar a package can add to.

## AGDA-0042 Compiling and the backend

- **Date:** 2026-12-10
- **Context:** agda2-mode's `agda2-compile` sends `Cmd_compile BACKEND "FILE" ARGS`
  (ARGS `(agda2-list-quote agda2-program-args)`) and `agda2-backend-cmd` sends
  `Cmd_backend_hole` or `Cmd_backend_top`; the backend is `agda2-backend`, else read with
  completion over `agda2-backends`. BACKEND goes into the line unquoted.
- **Decision:** both commands, with agda2-mode's keys, prompts and names (R82). The
  settings `edom-agda-backend` and `edom-agda-backend-default-payload` are aliased to
  agda2-mode's. ARGS are the owner's `edom-agda-program-args` quoted by
  `editing::list_quote`, as a load sends them. Because BACKEND is unquoted, only a word of
  letters, digits, `_` and `-` is sent; anything else is refused, so a setting or an answer
  cannot add to the command line (R51). The backend commands carry no argument list in
  Agda's protocol, so none is sent with them.
- **Alternatives:** quoting BACKEND (Agda's parser reads it as a bare word, so a quoted one
  is not a backend).

## AGDA-0043 Progress: the module checked, in the mode line and the progress list

- **Date:** 2026-12-10
- **Context:** Agda's running information says `Checking M (PATH).` when it starts on a
  module, indented by import depth, and nothing when it is done with one. agda2-mode shows
  it in `*Agda information*` only. edom has a `BufferJob` service (the buffer's mode line)
  and progress reporters, which the owner can cancel.
- **Decision:** a module is done when Agda starts another at its depth or above; the mode
  line says `checking M (N done)` and a reporter says `Agda: checking M (N done)` (R87).
  The total is not known (Agda does not say how many modules a load imports), so the
  reporter has no fraction. Cancelling the reporter aborts the command, as `agda2-abort`.
- **Alternatives:** counting the imports before the load (Agda reads them; a second reading
  could disagree). The reporter is made outside a command (when Agda's line comes), so
  `C-g` does not cancel it; `progress-cancel` does.

## AGDA-0044 The goals panel, asked of Agda only when it is idle

- **Date:** 2026-12-10
- **Context:** the owner asked for a panel of the goals kept current. Agda answers one
  command at a time, and R7 refuses a command while one runs; a refresh sent through the
  session's queue would make the owner's next command wait or be refused.
- **Decision:** `edom-agda-goals-panel` shows `agda-goals` beside the file (R88). Listings
  Agda sends anyway (`*All Goals*` after a load or give) are taken as they pass. After a
  command that changed the goals without listing them, the package sends `Cmd_metas AsIs`
  when Agda is idle, counted among the commands sent but not as the running command: the
  owner's next command is sent at once and Agda answers it after. The replies before the
  request's prompt go to the panel only (R83).
- **Alternatives:** a side window of its own (edom's package API has no side window or
  dedicated panel; the panel is a split to the left of the file's window, which a later
  `delete-other-windows` removes). Reading the goals from the file (no types).

## AGDA-0045 The highlighting level, and highlighting taken away

- **Date:** 2026-12-10
- **Context:** AGDA-0001 sent `NonInteractive` for every command that highlights.
  agda2-mode's `agda2-highlight-level` chooses `None`, `NonInteractive` (its default) or
  `Interactive`, at which Agda highlights each expression as it checks it (`typechecks`)
  and then sends that range again with no aspects, which annotation.el reads as "remove".
- **Decision:** `edom-agda-highlight-level`, aliased, default `non-interactive` (R84); an
  item with no aspects removes the highlighting under it, cutting a range that crosses an
  end (R85). Highlighting was already applied as each line came.
- **Alternatives:** `interactive` as the default (agda2-mode's default is kept).

## AGDA-0046 Agda's status in the mode line

- **Date:** 2026-12-10
- **Context:** agda2-mode's `agda2-status-action` sets `agda2-buffer-external-status`,
  shown in `mode-line-process` (`Checked`, `ShowImplicit`, ...). The package kept it
  without showing it.
- **Decision:** the segment `agda-status`, right, in the Agda buffer of the command sent
  last (R86). A change of status (implicit arguments shown or not) also asks the goals
  panel to refresh, as the goals now show otherwise.
- **Alternatives:** after the mode's name, as agda2-mode puts it: segments are placed by
  side and order, not next to the mode name.

## AGDA-0047 ragda's `--rich-messages`: asked of ragda, drawn as the file, sections folded

- **Date:** 2026-12-16
- **Context:** ragda, the owner's port of Agda, has a switch `--rich-messages`
  (`ragda/docs/rich-messages.md`): with it, the annotations of its information texts give
  every name its real kind (`datatype`, `record`, `postulate`, `bound`, ...; agda calls
  every defined name a `function`), `?N` the aspect `hole`, named metas `unsolvedmeta`, and
  add two aspects of their own: `mismatch` on the first subterms that differ in a type
  mismatch (with `Expected:`/`Actual:` lines after agda's message), and `section` on section
  headings (`———— Context ——`, `Goal:`, `Have:`, `Expected:`, a `———— Goals ——` line it adds
  to `*All Goals*`), the note the section's name. It is a switch of the program, given with
  `--interaction`, not an Agda option; agda itself refuses it as an unknown argument. The
  package API has no invisible text and no outline mode for a buffer a package writes:
  edom's folding (`edom_api::section`, magit's sections; the tabulated list's groups)
  writes the buffer again without what is folded.
- **Decision:** a setting `edom-agda-rich-messages`, `t`, nil or `auto` (the default):
  `auto` gives `--rich-messages` when the program's file name starts with `ragda`, the way
  the package already tells another program from `agda` (R61, R62) by its name (R90). The
  kinds take the faces of the file's highlighting, `hole` the goal's face, and `mismatch` a
  face of its own drawn as a second range over the kind's: an underline and the error
  tint, bold, no text colour, so the kind still colours the name (R91). A `section`
  annotation is a heading in `agda-section`; `TAB` (`edom-agda-section-toggle`) folds the
  section as edom's section buffers fold, by writing the buffer without the section's
  lines after the heading's and drawing ` …` after the heading (a range's after-string, so
  not in the text); the text Agda sent is kept whole and the view made from it, so nothing
  of Agda's is lost and, nothing folded, the buffer is Agda's text byte for byte (R18). A
  fold is kept by the section's name, so a folded `Context` stays folded in the next goal's
  information, separately for the information buffer and the goals panel (R92).
- **Alternatives:** detecting ragda by its `--version` (R62 runs it, but after Agda has
  started, too late for the command line); always passing the switch (agda refuses it);
  `edom_api::section::SectionBuffer` itself (it writes a buffer from lines it owns, with its
  faces as text properties, not Agda's text with its annotations and definition sites);
  headings without folding (the task asked for folding where edom has a way, and writing
  the buffer again is edom's way); folds forgotten with each reply (a context folded to
  see the goal would open at every `C-c C-,`).
- **Gaps (for ragda):** a section has no end of its own, so the line after the last
  heading belongs to it: `Actual:` holds the `when checking …` line under it, and folding
  `Actual` hides that line. `Goal:`'s type is on its heading's line, so `Goal` and `Have`
  fold nothing. Two sections of one name fold together.
