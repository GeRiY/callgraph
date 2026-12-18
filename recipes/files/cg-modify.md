---
name: cg-modify
description: Edit existing code by line number or method name with callgraph modify, instead of copying old text into an edit tool. Use for every change to an existing source file: a new line in a method, a replaced body, a deleted method, a rename inside one method, edits in several files.
---

# Editing with callgraph modify

Use the callgraph MCP tool `modify` if it is listed (write tools exist only when the server runs with `--generate`);
otherwise the CLI: `bash <skill>/callgraph.sh modify <file> '@@ <where> <op> [text]' ...`
(`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`). Over MCP the parameters are `file` and `edits`.

## Steps

1. Read only what you change: the outline (`<file>`) for line numbers, `<file>::<method> --body` for the method.
   The line numbers you used there are the ones `modify` expects: they mean the file as you read it.
2. One call per set of edits, all edits of a file together (they are applied bottom-up, no recounting after an insert).
   Several files: `@@ file <path>` lines in one call; all written or none.
3. Address (`<where>`): `42`, `42-45`, `charge` or `Pay::charge` (the whole method), `charge{}` (its body),
   `charge:3` / `charge:3-5` (lines counted from the method's first line), `Pay$` (end of the class, for a new method),
   `0` / `$` (start / end of the file). From callgraph 1.8.0 `@@ 0 > text` on a path that does not exist creates
   the file; before that, create new files with `gen`.
4. Operation (`<op>`): `= text` replace (empty = delete), `> text` insert after, `< text` insert before, `-` delete
   (a method goes with its docblock), `s/old/new/` literal replace in the addressed lines (`g` = every match,
   any delimiter, e.g. `s|a/b|c|`).
5. Content without its leading indentation: modify adds the indentation of the place and keeps the relative indentation.
   A content line that starts with `@@` is written `\@@`.

```text
@@ charge{} < if ($order->isPaid()) return;     add a guard as the first line of charge()
@@ charge{} s/$amt/$amount/g                    rename a variable inside one method
@@ 47-48 = $amount = $order->total;             replace two lines with one
@@ legacy -                                     delete the legacy() method
@@ Pay$ >                                       new method at the end of the class
public function refund(Order $o): void
{
    $this->gateway->refund($o->id);
}
```

6. Give back the version the last answer showed (`modify app/Pay.php@d4af ...`): if the file changed meanwhile,
   nothing is written.
7. Read the answer instead of the file: `modified app/Pay.php@d4af · 2 edits · syntax ok` and the changed lines. If a
   signature changed, it lists the callers: edit them in the same or the next call.
8. A new syntax error is refused (the message shows the line); fix the edit. `--dry` previews, `--diff` shows old and
   new lines, `undo` reverts the last call, all its files together. After the edit: `impact`.
