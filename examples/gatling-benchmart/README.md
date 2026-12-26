# Import a Gatling project

In Studio choose **Import → Gatling project** and select the project folder. With a
project open, Studio adds the imported flows, profile, tests and referenced data
under a fresh namespace. From the start screen it creates a sibling project.

From the repository root, preview the report or write a new project with the CLI.
The output directory must be new. Omit `--out` to use a free sibling folder.

```sh
bt import-gatling examples/gatling-benchmart --dry-run --report
bt import-gatling examples/gatling-benchmart --out benchmart-plan
bt check benchmart-plan/breaktest.config.ts
```

Import reads source files without compiling the project, running its build, or
contacting the target. It follows common Scala, Java and Kotlin DSL calls and
named builders across files. Supported constructs include HTTP requests, literal
headers, query and form parameters, string bodies, CSV and TSV feeds, groups,
fixed repeats, pauses, status checks, and common `saveAs` extractors. Simple
`#{name}` and `${name}` references read BreakTest variables.

## Review before running

Each `scenario()` becomes a flow. Groups become transactions inside those flows.
Each resolved `setUp()` becomes one test named after its simulation file. A setup
with several injected populations runs them together. Supported injection steps include
`atOnceUsers`, `rampUsers`, `nothingFor`, `constantUsersPerSec`, `rampUsersPerSec`,
`constantConcurrentUsers` and `rampConcurrentUsers`. You can combine steps in a
population and use numeric literals or statically resolved numeric variables.
Durations accept seconds, Scala units such as `2.minutes` and Java calls such as
`Duration.ofSeconds(30)`. The test limit allows one extra minute after the last
step. Increase it for longer journeys.

If any step cannot be translated, the importer flags the population in the report
and substitutes one user running one iteration. Run `bt check . --migration-strict`
on the imported project to find unresolved items. A scenario without a setup
remains available as a flow. Unlinked requests appear only in the report.

If a Scala match selects a scenario at runtime, the first resolved alternative
is a placeholder. Review that selection and recreate unsupported injection schedules,
protocol settings and global assertions before running. The parser cannot
evaluate arbitrary JVM code and may miss actions in custom helpers.

Read `import-report.json` next to the manifest or under `imports/<namespace>/`
for a merged project. Use the source file and line numbers to bring specific
helpers into chat for translation. Check the base URL, placeholder URLs ending
in `.invalid`, variables, credentials and request order before validation.

## Verify the sample against BenchMart

The Java simulation reads a category from a CSV, lists products, saves the
first product ID and requests that product. Both requests should return 200
and the detail response should include a product name. These commands send real
requests to the BenchMart demo shop. Maven and JDK 21 are only needed for the
original simulation.

```sh
(cd examples/gatling-benchmart && mvn test-compile gatling:test -Dgatling.simulationClass=BenchMartSimulation)
bt validate benchmart-plan/breaktest.config.ts
```
