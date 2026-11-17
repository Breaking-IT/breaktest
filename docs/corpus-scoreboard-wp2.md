> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Import scoreboard

`tools/corpus.py` on 2026-11-11: 440 JMX files, 135772 requests written.

| Files | Count | Share |
|---|---:|---:|
| Read and converted | 440 | 100% |
| Result passes `bt check` | 274 | 62% |
| Nothing left to review, convert or translate | 91 | 21% |
| Could not be read | 0 | 0% |

Scripts to translate: 6211 uses of 626 different scripts.

## Elements

Converted: written to the plan. Review: written, with a note. Pending: waits for the work package named. Unsupported: outside the engine. Ignored: has no meaning in a plan.

| Element | Files | Converted | Review | Pending | Unsupported | Ignored | Disabled | Package |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| ThreadGroup | 432 | 686 | 474 | 0 | 0 | 0 | 852 |  |
| HTTPSamplerProxy | 394 | 119769 | 34 | 0 | 51 | 0 | 16354 |  |
| ResultCollector | 372 | 0 | 0 | 0 | 0 | 496 | 123 |  |
| TransactionController | 367 | 6854 | 27 | 0 | 11 | 0 | 372 |  |
| CookieManager | 347 | 441 | 10 | 0 | 0 | 0 | 29 |  |
| HeaderManager | 339 | 80796 | 0 | 0 | 0 | 0 | 2 |  |
| ConfigTestElement | 327 | 331 | 0 | 0 | 0 | 0 | 5 |  |
| ResponseAssertion | 264 | 2875 | 1335 | 0 | 0 | 0 | 125 |  |
| RegexExtractor | 263 | 9871 | 2795 | 0 | 0 | 0 | 2369 |  |
| JSR223Sampler | 211 | 0 | 2684 | 0 | 0 | 0 | 1332 |  |
| TestAction | 196 | 2680 | 0 | 0 | 0 | 0 | 638 |  |
| IfController | 177 | 1992 | 694 | 0 | 0 | 0 | 450 |  |
| LoopController | 174 | 2064 | 28 | 0 | 0 | 0 | 249 |  |
| UniformRandomTimer | 171 | 2079 | 127 | 0 | 0 | 0 | 68 |  |
| ParallelController | 167 | 5178 | 0 | 0 | 0 | 0 | 167 |  |
| CSVDataSet | 166 | 218 | 145 | 0 | 0 | 0 | 82 |  |
| JSR223PostProcessor | 166 | 0 | 1428 | 0 | 0 | 0 | 998 |  |
| TestFragmentController | 163 | 170 | 0 | 0 | 0 | 0 | 7 |  |
| JSR223PreProcessor | 162 | 0 | 640 | 0 | 0 | 0 | 192 |  |
| ModuleController | 158 | 964 | 739 | 0 | 0 | 0 | 237 |  |
| JSONPostProcessor | 154 | 725 | 317 | 0 | 0 | 0 | 196 |  |
| CounterConfig | 119 | 23 | 426 | 0 | 0 | 0 | 1 |  |
| WhileController | 114 | 311 | 53 | 0 | 0 | 0 | 36 |  |
| DNSCacheManager | 97 | 0 | 0 | 35 | 0 | 0 | 63 | WP1 |
| GenericController | 90 | 543 | 0 | 0 | 3 | 0 | 29 |  |
| Arguments | 88 | 97 | 0 | 0 | 0 | 0 | 78 |  |
| ProxyControl | 86 | 0 | 0 | 0 | 0 | 21 | 66 |  |
| BackendListener | 85 | 0 | 0 | 0 | 0 | 58 | 37 |  |
| ConstantThroughputTimer | 70 | 0 | 0 | 75 | 0 | 0 | 74 | WP3 |
| SwitchController | 59 | 117 | 0 | 0 | 0 | 0 | 28 |  |
| ListenersSection | 55 | 0 | 0 | 0 | 0 | 55 | 0 |  |
| Scenario | 55 | 21 | 40 | 0 | 0 | 0 | 0 |  |
| DebugSampler | 49 | 0 | 0 | 0 | 0 | 40 | 28 |  |
| AuthManager | 38 | 0 | 0 | 107 | 0 | 0 | 2 | WP1 |
| BreakTestAiKnowledge | 34 | 0 | 0 | 0 | 0 | 29 | 5 |  |
| GaussianRandomTimer | 25 | 184 | 129 | 0 | 0 | 0 | 0 |  |
| XPath2Extractor | 21 | 0 | 57 | 0 | 0 | 0 | 92 |  |
| ForkController | 20 | 0 | 0 | 71 | 0 | 0 | 0 | WP2 |
| RandomCSVDataSetConfig | 19 | 0 | 15 | 0 | 0 | 0 | 10 |  |
| ConstantTimer | 18 | 324 | 0 | 0 | 0 | 0 | 0 |  |
| RandomController | 18 | 15 | 0 | 0 | 0 | 0 | 6 |  |
| OpenWebSocketSampler | 17 | 0 | 0 | 0 | 33 | 0 | 0 |  |
| DummySampler | 17 | 0 | 181 | 0 | 0 | 0 | 2 |  |
| RequestResponseWebSocketSampler | 14 | 0 | 0 | 0 | 109 | 0 | 9 |  |
| ParallelSampler | 14 | 0 | 0 | 25 | 0 | 0 | 4 | WP2 |
| UDPSampler | 13 | 0 | 0 | 0 | 220 | 0 | 24 |  |
| SingleReadWebSocketSampler | 12 | 0 | 0 | 0 | 30 | 0 | 10 |  |
| Profile | 11 | 11 | 9 | 0 | 0 | 0 | 0 |  |
| UDPReceiverSampler | 11 | 0 | 0 | 0 | 81 | 0 | 1 |  |
| SingleWriteWebSocketSampler | 10 | 0 | 0 | 0 | 25 | 0 | 8 |  |
| CacheManager | 10 | 0 | 0 | 10 | 0 | 0 | 0 | WP1 |
| SetupThreadGroup | 8 | 0 | 7 | 0 | 0 | 0 | 1 |  |
| NonTestElementsSection | 7 | 0 | 0 | 0 | 0 | 7 | 0 |  |
| SseSampler | 6 | 0 | 0 | 0 | 6 | 0 | 0 |  |
| CloseWebSocketSampler | 6 | 0 | 0 | 0 | 12 | 0 | 0 |  |
| PingPongSampler | 4 | 0 | 0 | 0 | 6 | 0 | 0 |  |
| ForeachController | 3 | 0 | 0 | 3 | 0 | 0 | 1 | WP2 |
| WebSocketConnectSampler | 3 | 0 | 0 | 0 | 13 | 0 | 0 |  |
| CustomThreadGroup | 2 | 0 | 0 | 1 | 0 | 0 | 1 | WP3 |
| PingFrameFilter | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JSR223Assertion | 2 | 0 | 0 | 2 | 0 | 0 | 0 | WP4 |
| WebSocketSendWaitSampler | 2 | 0 | 0 | 0 | 20 | 0 | 0 |  |
| JDBCDataSource | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JDBCSampler | 2 | 0 | 0 | 0 | 3 | 0 | 3 |  |
| BoundaryExtractor | 2 | 2 | 0 | 0 | 0 | 0 | 0 |  |
| HTTP2Sampler | 1 | 0 | 0 | 0 | 0 | 0 | 2 |  |
| OpenModelThreadGroup | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP3 |
| MailReaderSampler | 1 | 0 | 0 | 0 | 0 | 0 | 1 |  |
| SmtpSampler | 1 | 0 | 0 | 0 | 1 | 0 | 2 |  |
| JMSSampler | 1 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| SubscriberSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| WebSocketCloseSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| WeightedSwitchController | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP2 |
| JSONPathAssertion | 1 | 4 | 0 | 0 | 0 | 0 | 2 |  |
| MissingTestElement | 1 | 0 | 0 | 0 | 0 | 0 | 1 |  |
| SizeAssertion | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP4 |

## JMeter functions left in plan text

| Function | Files | Uses |
|---|---:|---:|
| `__jm__<loop>__idx` | 95 | 5180 |
| `__groovy` | 7 | 12 |
| `__timeShift` | 1 | 3 |
| `__isVarDefined` | 1 | 2 |
| `__Random` | 1 | 1 |

## `bt check` errors in converted plans

| Code | Files | Errors |
|---|---:|---:|
| `regex` | 135 | 2221 |
| `missing-file` | 19 | 90 |
| `template` | 12 | 32 |
| `variable-name` | 13 | 26 |
| `unknown-fragment` | 7 | 12 |
| `no-flows` | 8 | 8 |
| `no-base-url` | 3 | 6 |
| `function` | 2 | 4 |
| `duplicate-workload-name` | 1 | 1 |
