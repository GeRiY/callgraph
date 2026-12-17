> An AI agent changes, inserts or deletes lines by line number or method name, without old/new text blocks. Indentation, version and syntax checks, undo.

Source: https://callgraph.eu/modify/

# modify: change lines of code without old/new blocks

`modify` lets an AI agent change one or more lines of a file by address — a line number, a line range or a method name — instead of repeating the old text to find it. Line numbers refer to the file as the agent read it, indentation is filled in, a new syntax error is refused, and one command undoes the change.

## Example

Two edits in one call: replace text on line 9, and add a line at the start of the `charge` method's body.

```
bash ~/.claude/skills/callgraph/callgraph.sh modify app/Pay.php '@@ 9 s/EUR/USD/' '@@ charge{} < $this->guard();'
```

Output

```
modified app/Pay.php@d4af · 2 edits · syntax ok
L9 Pay::charge() +1
  9|        $this->guard();
L10 s EUR→USD
  10|        $this->send($amount, 'USD');
undo: callgraph undo
```

The answer shows the changed lines with their new line numbers, so the agent does not need to read the file again. `@d4af` is the file's new version (see below).

## How an edit looks

Each edit starts with a command line `@@ <where> <op>`. Short content can follow on the same line; longer content follows on the next lines, up to the next `@@`:

```
@@ 42 = $total = $order->total;
@@ 50-53 -
@@ refund{} =
$this->gateway->refund($order->id);
$this->log('refund', $order->id);
@@ Pay$ >
public function void(Order $order): void
{
    $this->gateway->void($order->id);
}
```

Edits can be given as arguments (one per argument) or on standard input. A content line that itself starts with `@@` is written as `\@@`.

## Where: addresses

 - `42`, `42-45` — a line or a line range. - `charge`, `Pay::charge` — a whole method (signature to closing brace). If the name is ambiguous, the answer lists the classes; if it does not exist, it suggests close names. - `charge{}` — the method's body, between the braces (in Python: the indented block). - `charge:3`, `charge:3-5` — lines counted from the method's first line. - `Pay$` — the end of the class, before its closing brace: the place for a new method. - `0` and `$` — the start and the end of the file. 

Method and class addresses work in every language callgraph reads (PHP, JS / TS, Vue, Python, Rust, Go, Swift, Kotlin). In other text files, use line numbers.

## What: operations

 - `= text` — replace the addressed lines (empty content deletes them). - `> text` and `< text` — insert after or before. - `-` — delete. Deleting a method also removes its docblock and one blank line. - `s/old/new/` — replace a piece of text in the addressed lines. The text is matched literally (no regular expressions). If it occurs more than once, add `g` to replace every occurrence, or address a single line. Any delimiter works (`s|a/b|c|`), and several can follow each other: `s/a/b/ s/c/d/`. 

## Line numbers and indentation

Every address refers to the file as the agent last read it. Several edits in one call are applied together, from the bottom up, so the agent never has to recount lines after an insert or a delete. Two edits that touch the same lines are refused — they should be one edit.

Content is written without its leading indentation: `modify` adds the indentation of the place it goes to (spaces or tabs, as in the file) and keeps the relative indentation inside the content. After a line that opens a block (`{`, `(`, `[`, `:`), an insert goes one level deeper. A new method after another one, or at the end of a class, gets a blank line before it.

## Safe by default

 - Version check. The answer ends each file name with a short version: `app/Pay.php@d4af`. Give it back on the next call (`modify app/Pay.php@d4af …`): if the file changed in the meantime, nothing is written and the answer says so, with the current version. - Syntax check. If the result has a syntax error that the file did not have before, nothing is written; the answer shows the line and the parser's message. `--force` writes anyway. - All or nothing. Several files can be changed in one call (each under a `@@ file <path>` line). If any edit fails, no file is written. - File format kept. Line endings (LF or CRLF), a byte-order mark and the presence or absence of the final newline stay as they were. Only UTF-8 text files are edited. - Preview. `--dry` shows the result without writing; `--diff` shows the old and the new lines. 

## Undo

Before writing, callgraph saves each file under <code>.callgraph/backups/</code>. One <code>undo</code> reverts one <code>modify</code> call — all of its files together. Calling it again goes one more step back.

```
bash ~/.claude/skills/callgraph/callgraph.sh undo
```

## Several files in one call

```
bash ~/.claude/skills/callgraph/callgraph.sh modify <<'EOF'
@@ file app/Models/Contact.php
@@ scopeOrderByName s/scopeOrderByName/scopeOrderByLastName/
@@ file app/Http/Controllers/ContactsController.php
@@ 22 s/orderByName/orderByLastName/
EOF
```

## Over MCP: opt-in

Over MCP, `modify` is a tool with two main fields: `file` and `edits` (the same text as above). As it writes files, it is off by default, like `generate` and `rename`: it appears in the tool list only when the server runs with `--generate` (or `CALLGRAPH_GENERATE=1`). Through MCP, code with braces and quotes goes in as a plain parameter, with no shell quoting at all.

```
claude mcp add -s user callgraph -- ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update --generate
```

```
{"file": "app/Pay.php", "edits": "@@ Pay$ >\npublic function label(): string\n{\n    return 'pay';\n}"}
```

Setup for the other clients: [MCP server](https://callgraph.eu/mcp/).

## When to use what

 - modify — change, add or delete lines in an existing file. - <a href="/gen/">gen</a> — write a new class, component or Laravel feature from a short expression. - <a href="/gen/#rename">rename</a> — rename a route, class or method everywhere it is used. 

## Related

- [Generator & rename](https://callgraph.eu/gen/): New code from a short expression; project-wide rename.
- [locate](https://callgraph.eu/locate/): Find the file and method to change first.
- [MCP server](https://callgraph.eu/mcp/): The opt-in modify, generate and rename tools.
- [Save tokens](https://callgraph.eu/tokens/): Why addressed edits cost fewer tokens.
