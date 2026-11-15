# BreakTest JMX conversion

`convert_breaktest_jmx.py SOURCE OUTPUT_DIRECTORY` reads either a plain JMX or
BreakTest ZIP containing `testplan.jmx`. It writes `plan.yaml`, JavaScript helpers,
and a source mapping/count report. The output directory must not already exist.
Requires Node and the Studio's installed `yaml` dependency. It does not edit the
source, embed the account CSV, or make network requests.

This is a reviewed subset converter for `stl_sample.jmx`, not a general JMeter
importer. It preserves the active and disabled flows, request methods/bodies and
parameter encoding flags, ordered header groups, parallel limits, regex extractors,
contains assertions, CSV input and transaction delays. Dynamic UUID functions use
JavaScript. Unknown executable elements and unreviewed Groovy scripts fail conversion.
The exact reviewed Groovy sources and equivalent JavaScript live in `jmx-translations`.
The purchased-ticket translation uses `response.select(selector, optionalHtml)`:
an HTML parser and CSS selectors return `{text, html}` entries, preserving nested
markup, decoded entities, multiple tickets and leading zeroes.

Transaction delays occur before transaction timing. `think: '${pause}ms'` resolves
at runtime; invalid durations fail execution. Validate evaluates but skips waits.
The plan is format version 3: one test per thread group (`bt run --test flow-1`; a
run always names its test), header groups under `shared.headers`, and requests named
after their path unless the source name differs. A test's flow uses one loop per user
when the source gives none and resets cookies between iterations; `duration: 1h` is
only the hard stop. A failed step ends the iteration (the flow default
`onError: stop`); the source stopped the whole test. A disabled thread group is kept
as a test that runs only when named. It does not translate JMeter listeners or
recreate a live recording session. Review the test settings before using this fixture
for a load run.

`replay_converted_jmx.py SOURCE OUTPUT_DIRECTORY --binary /path/to/bt` plays the
embedded responses through a loopback HTTP server and validates a temporary plan.
The normal plan remains unchanged. Replay continues after errors so every sampler
is exercised. Source status 0 becomes an explicit 502; no successful response is
invented. Evidence is written alongside the plan, including engine stderr with
script messages. This proves scripts, extractors and assertions execute against the
recording, not that authentication, cookie scope, outgoing payloads or checkout work
against the current server. Treat replay files as sensitive recorded test data.

Header grouping factors shared subsets instead of creating one group for each
complete header combination. Common browser/resource headers share small opt-in
header sets (`shared.headers`); request-specific values remain inline. Header names are compared without
case, and ordered overrides are resolved before factoring. Each request's effective
headers (including the default profile's) are checked for exact equivalence. Duplicate backup
flows do not inflate the number of groups. The current sample reduces from 79 to
15 groups. This is a deterministic greedy compaction, not a guarantee of the
mathematically smallest grouping.

To compact an existing plan, including one with inline JavaScript:

```bash
python3 tools/optimize_header_groups.py input.yaml compact.yaml
python3 -m unittest discover -s tools -p 'test_*.py'
```

The destination must not exist. JavaScript and other plan data are preserved;
YAML formatting is normalized and comments are not retained. Plans with external
step includes must be expanded first so their header references can be checked.
