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
  · `charge:3` / `charge:3-5` (lines counted from the method's first line) · `Pay$` (end of class: a new member)
  · `0` / `$` (start / end of file).
- **op:** `= text` replace (empty = delete) · `> text` insert after · `< text` insert before · `-` delete (a method goes with
  its docblock) · `s/old/new/` literal replace in the addressed lines (`g` = every match; any delimiter `s|a/b|c|`;
  several in a row: `s/a/b/ s/c/d/`).
- **Several files in one call:** start each with `@@ file <path>` (no `<file>` argument) — prefer this to several calls:
  all files are written or none.
- **Write content without its leading indentation;** keep only the relative indentation inside it.
- **Version:** the answer ends the file name with `@rev` (`app/Pay.php@d4af`); give it back (`modify app/Pay.php@d4af …`)
  and nothing is written if the file changed meanwhile. Over MCP the server remembers the version it showed you and
  checks line-numbered edits automatically.
- `--dry` previews, `--diff` shows old / new lines (both write nothing), `--force` writes despite a new syntax error,
  `--no-imports` turns off the PHP auto-import.

The answer: one header per file (`modified app/Pay.php@d4af · 2 edits · +1 import(s) (Money) · syntax ok`), then one
line per edit with the new line numbers and the method; changes of up to 3 lines are shown, so you need not re-read.
PHP: classes used in the new code are imported when the name is unambiguous (otherwise the answer lists the
candidates). When an edit changes a method's parameters or return type, its callers are listed
(`Pay::charge(): signature changed → 3 caller(s): app/Cart.php:41 · …`) — update them in the same or the next call.

MCP `modify` (opt-in like `generate`: the server runs with `--generate`): `file`, `edits` (the text above), `dry`,
`force`, `imports`, `project`. Code with braces and quotes goes in as a plain parameter, no shell quoting.
