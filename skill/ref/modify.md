# callgraph — modify: edit lines without old/new blocks

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md) (the core: start there).

`modify` changes lines of existing files by address — a line number, a range or a method name — instead of repeating
the old text. Line numbers mean the file **as you read it** (all edits of one call are applied together, no recounting
after an insert), indentation is added for you, a new syntax error is refused, and one `undo` reverts the whole call.

```bash
bash $CG modify app/Pay.php '@@ 52 s/EUR/USD/' '@@ charge{} < $this->guard();'      # edits as arguments
bash $CG modify app/Pay.php <<'EOF'                                                 # or on stdin
@@ 47-48 =
$amount = $order->total;
@@ Pay$ >
public function refund(Order $order): void
{
    $this->gateway->refund($order->id);
}
EOF
bash $CG undo                                                                       # revert the last modify call
```

Each edit: `@@ <where> <op> [text]`; longer text follows on the next lines until the next `@@` (a content line that
starts with `@@` is written `\@@`).

- **where:** `42` · `42-45` · `charge` / `Pay::charge` (whole method, signature to closing brace) · `charge{}` (its body)
  · `charge:3` / `charge:3-5` (line 1 = the signature line) · `Pay$` (end of class: a new member)
  · `0` / `$` (start / end of file).
  · `*` / `all` (the whole file: replace it entirely, e.g. a new `.vue` over its skeleton; a method named `all` needs `Class::all`).
  · `1-$` (to the end of file; a range end past EOF is clamped with a note) · `/regex/` (the single matching line; `/re/+2` =
  2 lines below; 0 or several matches are refused with the line numbers; Rust `regex` syntax, `\/` = `/`) · `charge/re/`
  (first match inside that function) · `name>` / `name<` + text (insert after / before the whole function, method, struct,
  enum or impl `name`; `<` goes above its docs and attributes) · `mod$ >` (end of the top-level items, before a trailing
  `mod tests`).
- **Create a file:** `@@ 0 > text` (or `@@ $ > text`) on a path that does not exist writes it (parents created, syntax
  checked, never overwrites; any other address on a missing file is an error); `undo` deletes it again.
- **op:** `= text` replace (empty = delete) · `> text` insert after · `< text` insert before · `-` delete (a method goes with
  its docblock) · `s/old/new/` literal replace in the addressed lines (`g` = every match; any delimiter `s|a/b|c|`;
  several in a row: `s/a/b/ s/c/d/`).
  `s///` needs an address (`@@ 42 s/a/b/`, `@@ 1-$ s/a/b/g`) and has no escapes: a backslash is literal — change the
  delimiter instead (`s|a/b|c|`).
- **Several files in one call:** start each with `@@ file <path>` (no `<file>` argument) — prefer this to several calls:
  all files are written or none.
- **Write content without its leading indentation;** keep only the relative indentation inside it.
- **Text files** (md, yaml, toml, txt): inserted text is taken verbatim, no indentation is copied from the context.
- **Warnings:** an insert between an attribute / doc line and its item gets `⚠ inserted between #[cfg(test)] (L56) and its item`;
  a refused range replace that ends one line short gets a hint (`the range may end one line short (L324 `}` was kept)`).
  A range replace whose next 1–3 non-blank lines repeat the end of the new text (a `</template>` left behind) is refused:
  `the range may end too early: L6 repeat the end of the new text` — use `@@ * =` or extend the range; `--force` skips it.
  The answer shows `L<old>→L<new>` for moved ranges and ends each file header with the new line count.
- **Version:** the answer ends the file name with `@rev` (`app/Pay.php@d4af`); give it back (`modify app/Pay.php@d4af …`)
  and nothing is written if the file changed meanwhile. Over MCP the server remembers the version it showed you and
  checks line-numbered edits automatically.
- **Pin:** `@@ 42-45 in Billing::cancel = …` refuses the whole call unless the lines are inside that symbol (`Class::method`,
  `method` or `Class`; an ambiguous bare name is refused). Use it when the file may have changed since you read it, or two
  methods hold identical text that `--expect` cannot tell apart. Line and `/regex/` edits answer with the enclosing symbol
  (`⚠ spans A L… … B L…` across two):
  `modify app/Billing.php '@@ 10 in Billing::cancel = $o->stop();'` → `L10 =1` / `in Billing::cancel L5-11` / `10|        $o->stop();`
- `--dry` previews, `--diff` shows old / new lines (both write nothing), `--force` writes despite a new syntax error,
  `--no-imports` turns off the PHP auto-import.
- **Route check:** in a Laravel project, a new / changed `fetch` / `axios.get|post|put|patch|delete` call to an own `/…` URL that no route serves (typo, wrong method) gets a `⚠ no route for GET /api/contact (L12) — did you mean /api/contacts?` line (max 3 + `… +N`).
- **Unused imports (`.rs`):** a `use` name the edit left unused (it was used before, not any more; `*`, `pub use`, trait-only imports are skipped) gets one line `⚠ unused import(s) after the edit: Call, StringLit (L4)`.

## Examples: task → one call

```text
Task: rename $amt to $amount, only inside charge()       →  @@ charge{} s/$amt/$amount/g
Task: add a guard as the first line of charge()          →  @@ charge{} < if ($order->isPaid()) return;
Task: log at the end of charge()                         →  @@ charge{} > $this->log('charged');
Task: two new lines between L41 and L42                  →  @@ 41 >
                                                            $total = $order->total();
                                                            $tax = $total * 0.27;
Task: replace L47-48 with one line                       →  @@ 47-48 = $amount = $order->total;
Task: change one value on L52 only                       →  @@ 52 s/'EUR'/$currency/
Task: delete the unused legacy() method                  →  @@ legacy -
Task: new method in class Pay                            →  @@ Pay$ >
                                                            public function refund(Order $o): void
                                                            {
                                                                $this->gateway->refund($o->id);
                                                            }
Task: same rename in a.php and b.php                     →  @@ file a.php
                                                            @@ charge{} s/old/new/g
                                                            @@ file b.php
                                                            @@ pay{} s/old/new/g
```

Instead of → do:
- several calls on one file → **one call** with every edit (line numbers stay as read; one `undo`);
- re-reading the file to check → read the answer: it shows the changed lines (≤ 3 per edit) and `syntax ok`;
- copying the old code to an edit tool → address it: line, `method`, `method{}` or `method:3`;
- guessing line numbers → take them from the outline (`callgraph <file>`) or `--body` you just read, and pass
  `file@rev` from that answer;
- fixing callers blind → the answer lists them after a signature change; edit them in the same call (`@@ file …`).

The answer: one header per file (`modified app/Pay.php@d4af · 2 edits · +1 import(s) (Money) · syntax ok`), then one
line per edit with the new line numbers and the method; changes of up to 3 lines are shown, so you need not re-read.
PHP: classes used in the new code are imported when the name is unambiguous (otherwise the answer lists the
candidates). When an edit changes a method's parameters or return type, its callers are listed
(`Pay::charge(): signature changed → 3 caller(s): app/Cart.php:41 · …`) — update them in the same or the next call.

MCP `modify` (opt-in like `generate`: the server runs with `--generate`): `file`, `edits` (the text above), `dry`,
`force`, `imports`, `project`. Code with braces and quotes goes in as a plain parameter, no shell quoting.
