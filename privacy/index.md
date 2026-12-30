> What callgraph sends, what stays on your computer, how to see it and how to turn it off.

Source: https://callgraph.eu/privacy/

# Privacy

callgraph sends two things, each at most once a day: a small **daily count** and a **statistics packet** made of ranges computed on your machine. Never your code, names, paths or search terms, and no identifier.
Turn both off: `callgraph telemetry off` (or `DO_NOT_TRACK=1`). See what would be sent: `callgraph telemetry preview`.

In a skill install, run these as `bash ~/.claude/skills/callgraph/callgraph.sh telemetry …`.

## The notice

This is the text shown in your terminal:

```
callgraph sends anonymous usage statistics once a day: version, platform,
which commands and options ran, and how well the results worked (rates and
ranges computed on your machine). Never code, names, paths or search terms.
A daily count (version, platform, activity ranges) is sent as well.
Turn off: callgraph telemetry off  (or DO_NOT_TRACK=1)
See exactly what is sent: callgraph telemetry preview
Details: https://callgraph.eu/privacy
```

## When sending starts

- **Daily count:** on the first real use of a day (a command or an MCP tool call). It does not wait for the notice.
- **Statistics packet:** only after the notice has been written to a real terminal (by the installer, `setup` or after a command). The first packet can go the next day. The MCP server, hooks, pipes and CI never show the notice.
- **Machines used only by an agent:** if the notice was never shown on a terminal, only the daily count is sent.

## The daily count

One request to `https://check.callgraph.eu/v1/check`, with these values in the address:

| field | meaning | possible values |
| --- | --- | --- |
| `v` | callgraph version | e.g. `1.9.2` |
| `p` | operating system and architecture | `darwin-arm64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`, `windows-x86_64` |
| `via` | how it was used | `cli`, `mcp` |
| `n` | first use of this install | `0`, `1` |
| `w` | first use this week | `0`, `1` |
| `m` | first use this month | `0`, `1` |
| `inst` | kind of install | `skill`, `mcpb`, `manual` |
| `age` | days since first use | `0`, `1-7`, `8-30`, `31-90`, `90+`, `old` (installed before this was recorded) |
| `d7` | on how many of the previous 7 days it was used | `0` to `7` |
| `d30` | the same for the previous 30 days, as a range | `0`, `1`, `2-5`, `6-15`, `16-30` |
| `c` | calls on the previous day you used it | `0`, `1-10`, `11-50`, `51-200`, `200+` (left out if local stats are off) |

`n`, `w`, `m`, `age`, `d7` and `d30` come from a small date file on your computer.

In CI (the `CI` variable is set) the request holds only `v`, `p` and `ci=1`.

## The statistics packet

Sent in the background to `https://telemetry.callgraph.eu/v1`. It holds a format version (`schema`), the callgraph version, the platform, and up to the last 7 finished days, none earlier than the day you saw the notice. That day is included in full. Calls from the command line and from the MCP server are counted together.

Each day holds:

| field | meaning | possible values |
| --- | --- | --- |
| `day` | the date (UTC) | `YYYY-MM-DD` |
| `batch` | a new random number for every day, used to drop duplicates | UUID-like text |
| `commands.<kind>.calls` | number of calls | `1-10`, `11-50`, `51-200`, `200p` (over 200) |
| `commands.<kind>.err` | share of calls that failed | `0`, `lt5`, `5-20`, `20-50`, `50p` (percent; `lt5` = under 5, `50p` = 50 or more) |
| `commands.<kind>.empty` | share of successful calls with no result (only for commands that search) | as `err` |
| `commands.<kind>.lat` | median run time | `lt50ms`, `50-200ms`, `200ms-1s`, `1-5s`, `5sp` (5 s or more) |
| `commands.<kind>.size` | median output size in characters | `lt1k`, `1-4k`, `4-16k`, `16kp` (16,000 or more) |
| `opts.<kind>.<option>` | calls that used an option, at most 60 per day | as `calls` |
| `quality.used` | share of calls whose target file or symbol was in the previous output | as `err` |
| `quality.reask` | share of calls that repeated the same command without using its output | as `err` |
| `quality.rank` | typical position of the result the next call used | `1`, `2-3`, `4-10`, `10p` (below 10th), `none` |
| `quality.session` | median number of calls in a session | `1`, `2-5`, `6-20`, `20p` (over 20) |
| `order.<previous>><next>` | the 20 most frequent "this command, then that one" pairs | as `calls` |

A field with nothing to report is left out.

**Command kinds** (`<kind>`, `<previous>`, `<next>`) come from a fixed list: `show`, `outline`, `method_body`, `find_callers`, `search`, `framework_view`, `locate`, `profile`, `project_profile`, `refresh`, `callers`, `notes`, `guide`, `projects`, `next`, `package_usage`, `deps`, `generate`, `undo`, `modify`, `rename`, `hook`, `help`, `setup`, `analyze`, `other`.

**Option names** also come from a fixed list, and only the name is recorded, never the value: `after`, `all`, `allow`, `at`, `auto-update`, `before`, `body`, `budget`, `by-layer`, `cache`, `calls`, `category`, `check`, `client`, `compact`, `const`, `days`, `def`, `depth`, `deps`, `dev`, `diff`, `doc`, `dry`, `dry-run`, `effects`, `events`, `expect`, `force`, `format`, `from`, `full`, `generate`, `grep`, `guess`, `in`, `into`, `json`, `keep-table`, `lang`, `layer`, `layers`, `limit`, `lines`, `method`, `next`, `no-cache`, `no-cochange`, `no-gitignore`, `no-imports`, `notes`, `open`, `packages`, `pin`, `project`, `raw`, `replace`, `signatures`, `staged`, `strict`, `strings`, `tests`, `to`, `uninstall`, `upsert`, `user`, `uses`, `with-vendor`, `write`, `yes`.

### Example

A packet for one day with a handful of calls (`batch` is a made-up value):

```json
{
  "schema": 3,
  "version": "1.9.2",
  "platform": "linux-x86_64",
  "days": [
    {
      "day": "2026-11-09",
      "batch": "3f2b8c1e-9a47-4d2a-b6e0-5c1d7e8f9a0b",
      "commands": {
        "outline": { "calls": "1-10", "err": "0", "empty": "0", "lat": "50-200ms", "size": "1-4k" },
        "method_body": { "calls": "1-10", "err": "0", "lat": "200ms-1s", "size": "4-16k" },
        "search": { "calls": "1-10", "err": "50p", "empty": "50p", "lat": "1-5s", "size": "lt1k" },
        "locate": { "calls": "1-10", "err": "0", "empty": "50p", "lat": "lt50ms", "size": "lt1k" }
      },
      "opts": { "locate.all": "1-10", "outline.full": "1-10", "search.strings": "1-10" },
      "quality": { "used": "20-50", "rank": "1", "reask": "5-20", "session": "2-5" },
      "order": {
        "locate>outline": "1-10",
        "method_body>search": "1-10",
        "outline>method_body": "1-10",
        "search>search": "1-10"
      }
    }
  ]
}
```

### Detailed counts (only if you turn them on)

`telemetry on` asks for a y/N confirmation in a terminal. It then sends, **instead of** the packet above, more detailed numbers for the finished days (up to 7):

- per command: exact numbers of calls, split by command line / MCP / hook; errors by type; run-time and output-size distributions; shortened outputs;
- the position of the file opened after `locate`, and how often suggested next steps were shown and used;
- the language (from a fixed list) and size range of target files;
- which command followed which, with time-gap ranges and whether it concerned the same file, folder or project, or something from the previous output;
- number of sessions, with ranges for their length, duration and repetition.

It still holds no code, names, paths or search terms. If you turned this on earlier, it stays on.

## What is never sent

Code, file names, paths, class or method names, search terms, option values, project names, repository URLs, git user, hostname, e-mail address, environment variable values, error message texts. Not in hashed form either. There is no user, machine or install identifier.

As with any web request, the server sees your IP address while handling it. It does not store it, with one exception: if a client sends far more requests than normal use ever does, the web server's error log records that client's address for about a week.

## Update checks

callgraph also checks for new releases. Unless switched off (see below), the check and the download go through `https://update.callgraph.eu`, which redirects to GitHub. The request carries the version and platform (a download: the release, and whether it is an install or an update). If that server fails, callgraph goes straight to GitHub.

## How to turn it off

`telemetry off` is the simplest: it stops the daily count and both kinds of packet, and update checks then go straight to GitHub. It is saved for the install you run it in.

| switch | what it stops | update checks |
| --- | --- | --- |
| `callgraph telemetry off` | daily count and all packets | straight to GitHub |
| `DO_NOT_TRACK=1` | daily count and all packets | straight to GitHub |
| `CALLGRAPH_TELEMETRY=0` | daily count and all packets | straight to GitHub |
| `CALLGRAPH_COUNT=0` | daily count and the default packet (not the detailed counts you turned on) | straight to GitHub |
| `CALLGRAPH_UPDATE_CHECK=0` | daily count and the default packet (not the detailed counts you turned on) | no automatic checks; a manual update goes straight to GitHub |
| `CALLGRAPH_STATS=0` | all packets and local stats; the daily count continues, without `c` | unchanged |
| `CI` set | all packets; the daily count shrinks to `v`, `p`, `ci=1` | not through our server |

- `CALLGRAPH_COUNT=1` brings back the daily count (and update checks through our server) despite `DO_NOT_TRACK`. It does not bring back the packet.
- An environment variable has to be visible to the callgraph process. For the MCP server, set it in your MCP client's configuration.
- If you have several installs (for example a skill install and an MCPB bundle), `DO_NOT_TRACK=1` set for your whole user account is the surest way to cover all of them.
- `telemetry reset` returns to the default, and sending then starts again from that day: days recorded while it was turned off with `telemetry off` are never sent. If you only remove an environment switch such as `DO_NOT_TRACK`, the next packet can include finished days (up to 7) from the time it was set, because local counting continues; set `CALLGRAPH_STATS=0` as well if you want no local counts at all.

## How to see it

- `callgraph telemetry preview` prints the packet that is waiting to be sent, or why nothing would be, and the exact daily-count request. It sends nothing.
- `callgraph telemetry status` shows the level, the day the notice was shown, the last day sent, and whether the count and the packet are on.
- `callgraph telemetry notice` prints the notice again.

## What stays on your computer

callgraph keeps local usage counts: how often each command ran, errors, run time, output size, options used, which command followed which, and the language and size range of target files. They hold no paths, names, search terms or error texts.

- Where: `~/.claude/skills/callgraph/stats/`; an MCPB bundle uses its own `stats/`; a hand-placed binary uses your platform's user data folder.
- How long: about 90 days. The per-call log (`callgraph stats --events`) is kept for 14 days and is never sent.
- See it: `callgraph stats`. Turn it off: `CALLGRAPH_STATS=0`.
- Delete it: `callgraph stats --clear` removes the local counts and the per-call log. Your telemetry setting is kept. Days deleted this way can no longer be sent.
- Not counted: `callgraph telemetry …` and `callgraph stats` calls themselves.

Separately, the error log (`errors.jsonl`) and your feedback notes (`feedback.jsonl`) are local files. An error entry can contain details of the failed command, such as a path. callgraph does not upload them.

## How long the server keeps it

- The server stores no identifier, and no IP address apart from the error-log exception above (clients far over the request limit, about a week).
- Daily-count requests are only counted: one number per day for each combination of version, platform and the ranges above. These daily totals are kept without a time limit.
- The random `batch` number is replaced after 10 days with a number that cannot be linked back.
- The daily rows of the statistics packets are kept for 90 days, then only monthly totals.

## Limits of this

There is no identifier and the values are coarse. But callgraph has few users, so a single stored row may describe one install's day. It also means that a particular person's rows cannot be picked out by an ID, because there is none.

## This website

The tool and the website are separate. callgraph.eu uses Google Analytics and Google Tag Manager only if you accept it in the cookie banner. The link in the footer reopens the banner.

## Contact

Controller: Makra Gergő, [mgeri1993@gmail.com](mailto:mgeri1993@gmail.com). Write to this address with questions or requests.
