#!/usr/bin/env python3
"""Writes classic.jmx: a small classic JMeter plan that uses every element the importer
converts, plus a few it does not. Run from this folder after changing it:

    python3 make_classic.py
"""


def sp(name, value):
    return f'<stringProp name="{name}">{value}</stringProp>'


def bp(name, value):
    return f'<boolProp name="{name}">{str(value).lower()}</boolProp>'


def el(cls, name, props="", children="", enabled=True):
    return f'<{cls} guiclass="x" testclass="{cls}" testname="{name}" enabled="{str(enabled).lower()}">{props}</{cls}><hashTree>{children}</hashTree>'


def args(items, raw=False):
    out = "".join(
        f'<elementProp name="{n}" elementType="HTTPArgument">{bp("HTTPArgument.always_encode", enc)}{sp("Argument.name", n)}{sp("Argument.value", v)}</elementProp>' for n, v, enc in items
    )
    body = f'<elementProp name="HTTPsampler.Arguments" elementType="Arguments"><collectionProp name="Arguments.arguments">{out}</collectionProp></elementProp>'
    return body + (bp("HTTPSampler.postBodyRaw", True) if raw else "")


def http(name, method, path, items=(), raw=False, domain="", children="", enabled=True):
    props = sp("HTTPSampler.domain", domain) + sp("HTTPSampler.protocol", "https" if domain else "") + sp("HTTPSampler.path", path) + sp("HTTPSampler.method", method)
    return el("HTTPSamplerProxy", name, props + bp("HTTPSampler.follow_redirects", True) + args(items, raw), children, enabled)


def headers(name, items):
    rows = "".join(f'<elementProp name="" elementType="Header">{sp("Header.name", n)}{sp("Header.value", v)}</elementProp>' for n, v in items)
    return el("HeaderManager", name, f'<collectionProp name="HeaderManager.headers">{rows}</collectionProp>')


def variables(items):
    rows = "".join(f'<elementProp name="{n}" elementType="Argument">{sp("Argument.name", n)}{sp("Argument.value", v)}</elementProp>' for n, v in items)
    return f'<collectionProp name="Arguments.arguments">{rows}</collectionProp>'


def response_assertion(name, strings, field, kind):
    rows = "".join(sp(str(i), s) for i, s in enumerate(strings))
    return el("ResponseAssertion", name, f'<collectionProp name="Asserion.test_strings">{rows}</collectionProp>' + sp("Assertion.test_field", field) + f'<intProp name="Assertion.test_type">{kind}</intProp>')


regex = el(
    "RegexExtractor",
    "Token",
    sp("RegexExtractor.useHeaders", "true") + sp("RegexExtractor.refname", "token") + sp("RegexExtractor.regex", "x-token: (\\w+)") + sp("RegexExtractor.template", "$1$") + sp("RegexExtractor.default", "none") + sp("RegexExtractor.match_number", "1"),
)
json_extractor = el(
    "JSONPostProcessor",
    "Ids",
    sp("JSONPostProcessor.referenceNames", "first;any") + sp("JSONPostProcessor.jsonPathExprs", "$.items[0].id;$.items[*].id") + sp("JSONPostProcessor.match_numbers", "1;0") + bp("JSONPostProcessor.fail_on_no_match", True),
)
boundary = el(
    "BoundaryExtractor",
    "Csrf",
    sp("BoundaryExtractor.refname", "csrf") + sp("BoundaryExtractor.lboundary", "name=&quot;csrf&quot; value=&quot;") + sp("BoundaryExtractor.rboundary", "&quot;") + sp("BoundaryExtractor.match_number", "-1"),
)
script = el("JSR223PostProcessor", "Remember order", sp("scriptLanguage", "groovy") + sp("script", "vars.put(&quot;order&quot;, prev.getResponseDataAsString())\nlog.info(&quot;saved&quot;)"))

group = el(
    "ThreadGroup",
    "Shop users",
    sp("ThreadGroup.num_threads", "5")
    + sp("ThreadGroup.ramp_time", "10")
    + sp("ThreadGroup.on_sample_error", "startnextloop")
    + bp("ThreadGroup.same_user_on_next_iteration", False)
    + '<elementProp name="ThreadGroup.main_controller" elementType="LoopController">'
    + sp("LoopController.loops", "3")
    + bp("LoopController.continue_forever", False)
    + "</elementProp>",
    el("CSVDataSet", "Customers", sp("filename", "customers.csv") + sp("variableNames", "email,plan") + sp("delimiter", ",") + bp("recycle", True) + bp("stopThread", False) + sp("shareMode", "shareMode.thread") + bp("ignoreFirstLine", False))
    + el("ConstantTimer", "Think", sp("ConstantTimer.delay", "250"))
    + el(
        "TransactionController",
        "Open shop",
        bp("TransactionController.parent", True),
        http("Home", "GET", "/", children=regex + response_assertion("Welcome", ["Welcome"], "Assertion.response_data", 16) + response_assertion("No error", ["Error"], "Assertion.response_data", 20))
        + http("Search", "GET", "/search", [("q", "red shoes", True), ("page", "1", False)], children=json_extractor)
        + http("Raw query", "GET", "/search", [("q", "a%20b", False)])
        + http("Old page", "GET", "/old", enabled=False),
    )
    + el(
        "GenericController",
        "Group",
        children=http("Login", "POST", "/login", [("user", "${email}", True), ("pass", "${password}", True)], children=boundary + response_assertion("Created", ["200", "201"], "Assertion.response_code", 40) + script)
        + http("Order", "POST", "/api/orders", [("", '{"item": 7, "price": "$$5"}', False)], raw=True, children=headers("Json", [("Content-Type", "application/json")]) + el("DurationAssertion", "Fast", sp("DurationAssertion.duration", "2000")))
        + http("Cdn", "GET", "/app.js", domain="cdn.example.net", children=el("UniformRandomTimer", "Extra", sp("ConstantTimer.delay", "100") + sp("RandomTimer.range", "400"))),
    )
    + el("LoopController", "Twice", sp("LoopController.loops", "2"), http("Poll", "GET", "/status"))
    + el("IfController", "Gold only", sp("IfController.condition", "&quot;${plan}&quot; == &quot;gold&quot;") + bp("IfController.useExpression", False), http("Gold", "GET", "/gold"))
    + el("WhileController", "Until done", sp("WhileController.condition", "${__jexl3(&quot;${state}&quot; != &quot;done&quot;)}"), http("State", "GET", "/state"))
    + el("TestAction", "Pause", sp("ActionProcessor.action", "1") + sp("ActionProcessor.duration", "1500"))
    + el("ConstantThroughputTimer", "Limit", sp("throughput", "60"))
    + el("ModuleController", "Call login")
    + el("UDPSampler", "Udp")
    + el("SomethingNew", "Mystery")
    + el("ResultCollector", "View Results Tree"),
)
plan = el(
    "TestPlan",
    "Shop test",
    '<elementProp name="TestPlan.user_defined_variables" elementType="Arguments">' + variables([("password", "secret"), ("state", "open")]) + "</elementProp>",
    el("ConfigTestElement", "HTTP Request Defaults", sp("HTTPSampler.domain", "shop.example.com") + sp("HTTPSampler.protocol", "https") + sp("HTTPSampler.connect_timeout", "5000") + sp("HTTPSampler.response_timeout", "30000"))
    + headers("Browser", [("User-Agent", "Fixture/1.0"), ("Accept", "*/*")])
    + el("CookieManager", "Cookies", bp("CookieManager.clearEachIteration", True))
    + group,
)
with open("classic.jmx", "w") as out:
    out.write('<?xml version="1.0" encoding="UTF-8"?>\n<jmeterTestPlan version="1.2" properties="5.0" jmeter="5.6.3"><hashTree>' + plan + "</hashTree></jmeterTestPlan>\n")
