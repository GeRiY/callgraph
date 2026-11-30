Navigate code with `bash .claude/skills/callgraph/callgraph.sh locate <names from the task>` (then `<file>` for the
outline, `<file>::<method> --body` for one method), not with Grep / Read. Name a function / method for every file you
report (open the file's outline if locate showed none) and check `callers <file>::<method>` of the found function when
the fix may be in its callers.
